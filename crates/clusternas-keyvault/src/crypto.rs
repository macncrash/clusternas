use aes_gcm::{
    aead::{Aead, KeyInit, Payload},
    Aes256Gcm, Nonce,
};
use anyhow::{anyhow, Context, Result};
use argon2::Argon2;
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use chrono::{DateTime, Utc};
use clusternas_core::VaultBackend;
use rand::{rngs::OsRng, RngCore};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::time::Duration;
use zeroize::Zeroizing;

pub const VMK_LEN: usize = 32;
pub const VOLUME_KEY_LEN: usize = 32;
pub const NONCE_LEN: usize = 12;
pub const SALT_LEN: usize = 16;
pub const URANDOM_SOCKET_PATH: &str = "/var/run/urandom.ai.sock";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PassphraseWrappedKey {
    pub salt_b64: String,
    pub nonce_b64: String,
    pub ciphertext_b64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecoveryKitEnvelope {
    pub schema_version: u32,
    pub format: String,
    pub vault_id: String,
    pub exported_at: DateTime<Utc>,
    pub sha256: String,
    pub wrapped: PassphraseWrappedKey,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecoveryKitPayload {
    pub schema_version: u32,
    pub vault_id: String,
    pub backend: VaultBackend,
    pub exported_at: DateTime<Utc>,
    pub vmk_hex: String,
    pub vmk_fingerprint: String,
    pub volumes: Vec<RecoveryVolumeEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecoveryVolumeEntry {
    pub target: String,
    pub kind: String,
    pub key_id: String,
    pub raw_key_hex: String,
    pub enrolled_at: DateTime<Utc>,
}

/// Opportunistically read `len` conditioned bytes from the local `urandom-devd` Unix socket.
/// Returns `None` (fail-open) if the socket is unavailable or times out.
#[cfg(unix)]
pub fn read_urandom_socket_bytes(socket_path: &str, len: usize) -> Option<Zeroizing<Vec<u8>>> {
    use std::os::unix::net::UnixStream;
    if len == 0 {
        return Some(Zeroizing::new(Vec::new()));
    }
    let mut stream = UnixStream::connect(socket_path).ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(300)));
    let mut buf = vec![0u8; len];
    stream.read_exact(&mut buf).ok()?;
    Some(Zeroizing::new(buf))
}

#[cfg(not(unix))]
pub fn read_urandom_socket_bytes(_socket_path: &str, _len: usize) -> Option<Zeroizing<Vec<u8>>> {
    None
}

/// Mix OS CSPRNG bytes with supplementary `urandom-devd` wall-of-entropy bytes using a
/// domain-separated SHA-256 counter-mode combiner so the output is at least as strong
/// as the strongest contributing source.
pub fn mix_entropy_buffers(os_bytes: &[u8], wall_bytes: &[u8]) -> Zeroizing<Vec<u8>> {
    let target_len = os_bytes.len();
    let mut out = Vec::with_capacity(target_len);
    let mut counter: u32 = 1;
    while out.len() < target_len {
        let mut h = Sha256::new();
        h.update(b"clusternas-entropy-mix-v1:");
        h.update(counter.to_be_bytes());
        h.update((os_bytes.len() as u64).to_be_bytes());
        h.update(os_bytes);
        h.update((wall_bytes.len() as u64).to_be_bytes());
        h.update(wall_bytes);
        let block = h.finalize();
        let take = (target_len - out.len()).min(block.len());
        out.extend_from_slice(&block[..take]);
        counter = counter.wrapping_add(1);
    }
    Zeroizing::new(out)
}

/// Generate `len` cryptographically secure random bytes wrapped in `Zeroizing`.
/// Always draws from `OsRng` and opportunistically mixes conditioned bytes from the
/// local `urandom-devd` entropy wall socket (`/var/run/urandom.ai.sock` or `URANDOM_AI_SOCKET`).
pub fn generate_random_key(len: usize) -> Zeroizing<Vec<u8>> {
    let mut os_buf = Zeroizing::new(vec![0u8; len]);
    OsRng.fill_bytes(&mut os_buf);

    let sock_path = std::env::var("URANDOM_AI_SOCKET")
        .unwrap_or_else(|_| URANDOM_SOCKET_PATH.to_string());
    if let Some(wall_buf) = read_urandom_socket_bytes(&sock_path, len) {
        return mix_entropy_buffers(&os_buf, &wall_buf);
    }

    os_buf
}

/// Compute lowercase hex SHA-256 fingerprint of key material (safe for non-secret verification).
pub fn key_fingerprint(key: &[u8]) -> String {
    hex::encode(Sha256::digest(key))
}

/// Constant-time equality comparison for equal-length digests/keys.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Combine a 32-byte USB key share and a 32-byte TPM 2.0 key share into a 32-byte VMK
/// using XOR plus domain-separated SHA-256 key derivation (HKDF-style extract/expand).
pub fn combine_usb_and_tpm_shares(
    usb_share: &[u8],
    tpm_share: &[u8],
) -> Result<Zeroizing<Vec<u8>>> {
    if usb_share.len() != VMK_LEN || tpm_share.len() != VMK_LEN {
        return Err(anyhow!(
            "Both USB share ({}) and TPM share ({}) must be {} bytes",
            usb_share.len(),
            tpm_share.len(),
            VMK_LEN
        ));
    }

    let mut xored = Zeroizing::new([0u8; VMK_LEN]);
    for i in 0..VMK_LEN {
        xored[i] = usb_share[i] ^ tpm_share[i];
    }

    // Domain-separated HKDF-style extract & expand using SHA-256
    let mut extract = Sha256::new();
    extract.update(b"clusternas-keyvault-extract-v1:");
    extract.update(&*xored);
    extract.update(usb_share);
    extract.update(tpm_share);
    let prk = Zeroizing::new(extract.finalize().to_vec());

    let mut expand = Sha256::new();
    expand.update(b"clusternas-keyvault-vmk-expand-v1:");
    expand.update(prk.as_slice());
    expand.update([0x01u8]);
    let vmk = expand.finalize().to_vec();

    Ok(Zeroizing::new(vmk))
}

/// Wrap raw plaintext bytes with AES-256-GCM under a 32-byte key and AAD.
/// Returns `(nonce_b64, ciphertext_b64)`.
pub fn aes_gcm_wrap(key: &[u8], aad: &[u8], plaintext: &[u8]) -> Result<(String, String)> {
    if key.len() != VMK_LEN {
        return Err(anyhow!("AES-256-GCM key must be 32 bytes, got {}", key.len()));
    }
    let mut nonce_bytes = [0u8; NONCE_LEN];
    rand::thread_rng().fill_bytes(&mut nonce_bytes);

    let cipher = Aes256Gcm::new_from_slice(key)
        .map_err(|e| anyhow!("AES-256-GCM key initialization failed: {e}"))?;
    let ciphertext = cipher
        .encrypt(
            Nonce::from_slice(&nonce_bytes),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|e| anyhow!("AES-256-GCM encryption failed: {e}"))?;

    Ok((B64.encode(nonce_bytes), B64.encode(ciphertext)))
}

/// Unwrap AES-256-GCM ciphertext under a 32-byte key and AAD.
pub fn aes_gcm_unwrap(
    key: &[u8],
    aad: &[u8],
    nonce_b64: &str,
    ciphertext_b64: &str,
) -> Result<Zeroizing<Vec<u8>>> {
    if key.len() != VMK_LEN {
        return Err(anyhow!("AES-256-GCM key must be 32 bytes, got {}", key.len()));
    }
    let nonce_bytes = B64.decode(nonce_b64).context("invalid base64 nonce")?;
    if nonce_bytes.len() != NONCE_LEN {
        return Err(anyhow!(
            "Invalid AES-GCM nonce length: expected {}, got {}",
            NONCE_LEN,
            nonce_bytes.len()
        ));
    }
    let ciphertext = B64
        .decode(ciphertext_b64)
        .context("invalid base64 ciphertext")?;

    let cipher = Aes256Gcm::new_from_slice(key)
        .map_err(|e| anyhow!("AES-256-GCM key initialization failed: {e}"))?;
    let plaintext = cipher
        .decrypt(
            Nonce::from_slice(&nonce_bytes),
            Payload {
                msg: ciphertext.as_ref(),
                aad,
            },
        )
        .map_err(|_| anyhow!("AES-256-GCM decryption failed: invalid key, AAD, or corrupted data"))?;

    Ok(Zeroizing::new(plaintext))
}

/// Derive a 32-byte wrapping key from a passphrase and salt using Argon2id, then wrap `secret`.
pub fn wrap_with_passphrase(
    passphrase: &str,
    aad: &[u8],
    secret: &[u8],
) -> Result<PassphraseWrappedKey> {
    if passphrase.len() < 8 {
        return Err(anyhow!("Passphrase must be at least 8 characters long"));
    }
    let mut salt = [0u8; SALT_LEN];
    rand::thread_rng().fill_bytes(&mut salt);

    let mut derived = Zeroizing::new([0u8; VMK_LEN]);
    Argon2::default()
        .hash_password_into(passphrase.as_bytes(), &salt, derived.as_mut())
        .map_err(|e| anyhow!("Argon2 KDF failed: {e}"))?;

    let (nonce_b64, ciphertext_b64) = aes_gcm_wrap(derived.as_ref(), aad, secret)?;
    Ok(PassphraseWrappedKey {
        salt_b64: B64.encode(salt),
        nonce_b64,
        ciphertext_b64,
    })
}

/// Unwrap a `PassphraseWrappedKey` using Argon2id + AES-256-GCM.
pub fn unwrap_with_passphrase(
    passphrase: &str,
    aad: &[u8],
    wrapped: &PassphraseWrappedKey,
) -> Result<Zeroizing<Vec<u8>>> {
    let salt = B64
        .decode(&wrapped.salt_b64)
        .context("invalid base64 salt")?;
    if salt.len() < 8 {
        return Err(anyhow!("Invalid Argon2 salt length"));
    }

    let mut derived = Zeroizing::new([0u8; VMK_LEN]);
    Argon2::default()
        .hash_password_into(passphrase.as_bytes(), &salt, derived.as_mut())
        .map_err(|e| anyhow!("Argon2 KDF failed: {e}"))?;

    aes_gcm_unwrap(
        derived.as_ref(),
        aad,
        &wrapped.nonce_b64,
        &wrapped.ciphertext_b64,
    )
    .map_err(|_| anyhow!("Passphrase decryption failed: wrong passphrase or corrupted payload"))
}

/// Encrypt a `RecoveryKitPayload` into a pretty-printed JSON `RecoveryKitEnvelope`.
pub fn encrypt_recovery_kit(payload: &RecoveryKitPayload, passphrase: &str) -> Result<String> {
    let plaintext = Zeroizing::new(serde_json::to_vec(payload)?);
    let sha256 = key_fingerprint(&plaintext);
    let aad = format!("clusternas-recovery-kit-v1:{}", payload.vault_id);
    let wrapped = wrap_with_passphrase(passphrase, aad.as_bytes(), &plaintext)?;

    let envelope = RecoveryKitEnvelope {
        schema_version: 1,
        format: "clusternas-recovery-kit-v1".to_string(),
        vault_id: payload.vault_id.clone(),
        exported_at: payload.exported_at,
        sha256,
        wrapped,
    };

    serde_json::to_string_pretty(&envelope).context("serializing recovery kit envelope")
}

/// Decrypt a JSON `RecoveryKitEnvelope` using the recovery passphrase.
pub fn decrypt_recovery_kit(kit_json: &str, passphrase: &str) -> Result<RecoveryKitPayload> {
    let envelope: RecoveryKitEnvelope =
        serde_json::from_str(kit_json).context("parsing recovery kit JSON")?;
    if envelope.format != "clusternas-recovery-kit-v1" {
        return Err(anyhow!(
            "Unsupported recovery kit format: {}",
            envelope.format
        ));
    }

    let aad = format!("clusternas-recovery-kit-v1:{}", envelope.vault_id);
    let plaintext = unwrap_with_passphrase(passphrase, aad.as_bytes(), &envelope.wrapped)?;

    let actual_sha = key_fingerprint(&plaintext);
    if !constant_time_eq(actual_sha.as_bytes(), envelope.sha256.as_bytes()) {
        return Err(anyhow!("Recovery kit integrity check (SHA-256) failed"));
    }

    let payload: RecoveryKitPayload =
        serde_json::from_slice(&plaintext).context("parsing decrypted recovery kit payload")?;
    Ok(payload)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mix_entropy_buffers_matches_length_and_sensitivity() {
        let os_a = [0x11u8; 32];
        let os_b = [0x22u8; 32];
        let wall_a = [0xAAu8; 32];
        let wall_b = [0xBBu8; 32];

        let m1 = mix_entropy_buffers(&os_a, &wall_a);
        let m2 = mix_entropy_buffers(&os_a, &wall_a);
        let m3 = mix_entropy_buffers(&os_b, &wall_a);
        let m4 = mix_entropy_buffers(&os_a, &wall_b);

        assert_eq!(m1.len(), 32);
        assert_eq!(&*m1, &*m2);
        assert_ne!(&*m1, &*m3);
        assert_ne!(&*m1, &*m4);
        assert_ne!(&*m1, &os_a);
        assert_ne!(&*m1, &wall_a);

        // Multi-block length (64 bytes)
        let big = mix_entropy_buffers(&[0x42u8; 64], &[0x99u8; 64]);
        assert_eq!(big.len(), 64);
        assert_ne!(&big[..32], &big[32..]);
    }

    #[cfg(unix)]
    #[test]
    fn read_urandom_socket_streams_exact_bytes() {
        use std::io::Write;
        use std::os::unix::net::UnixListener;

        let path = format!("/tmp/clusternas-test-urandom-{}.sock", std::process::id());
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).expect("bind test unix socket");

        let server = std::thread::spawn(move || {
            if let Ok((mut conn, _)) = listener.accept() {
                let _ = conn.write_all(&[0x5Au8; 64]);
            }
        });

        let got = read_urandom_socket_bytes(&path, 32).expect("read 32 bytes from unix socket");
        assert_eq!(got.as_slice(), &[0x5Au8; 32]);

        let _ = server.join();
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn generate_random_key_fails_open_when_socket_absent() {
        let k1 = generate_random_key(32);
        let k2 = generate_random_key(32);
        assert_eq!(k1.len(), 32);
        assert_eq!(k2.len(), 32);
        assert_ne!(&*k1, &*k2);
    }
}
