use anyhow::{anyhow, Result};
use argon2::{
    password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use clusternas_core::config::WebDavUser;
use http::{header, HeaderMap, Method};
use sha2::{Digest, Sha256};

/// Hash a plaintext password using Argon2id, returning a PHC string (`$argon2id$...`).
pub fn hash_password(plain: &str) -> Result<String> {
    if plain.is_empty() {
        return Err(anyhow!("Password cannot be empty"));
    }
    let salt = SaltString::generate(&mut OsRng);
    let hash = Argon2::default()
        .hash_password(plain.as_bytes(), &salt)
        .map_err(|e| anyhow!("Argon2 password hashing failed: {e}"))?;
    Ok(hash.to_string())
}

/// Constant-time comparison for equal-length byte slices.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Verify a plaintext password against either an Argon2 PHC hash (`$argon2...`)
/// or a SHA-256 hex digest (64 hex characters, optionally prefixed with `sha256:`).
pub fn verify_password(plain: &str, hash: &str) -> bool {
    let trimmed = hash.trim();
    if trimmed.is_empty() {
        return false;
    }

    if trimmed.starts_with("$argon2") {
        let Ok(parsed) = PasswordHash::new(trimmed) else {
            return false;
        };
        return Argon2::default()
            .verify_password(plain.as_bytes(), &parsed)
            .is_ok();
    }

    let hex_part = trimmed.strip_prefix("sha256:").unwrap_or(trimmed);
    if hex_part.len() == 64 {
        if let Ok(expected_bytes) = hex::decode(hex_part) {
            let actual = Sha256::digest(plain.as_bytes());
            return constant_time_eq(actual.as_slice(), &expected_bytes);
        }
    }

    false
}

/// Extract `(username, password)` from an `Authorization: Basic <base64>` HTTP header.
pub fn parse_basic_auth(headers: &HeaderMap) -> Option<(String, String)> {
    let raw = headers.get(header::AUTHORIZATION)?.to_str().ok()?.trim();
    let encoded = raw
        .strip_prefix("Basic ")
        .or_else(|| raw.strip_prefix("basic "))?
        .trim();
    let decoded = B64.decode(encoded).ok()?;
    let decoded_str = String::from_utf8(decoded).ok()?;
    let (user, pass) = decoded_str.split_once(':')?;
    Some((user.to_string(), pass.to_string()))
}

/// Authenticate HTTP Basic Auth credentials against configured `WebDavUser` accounts.
pub fn authenticate<'a>(headers: &HeaderMap, users: &'a [WebDavUser]) -> Option<&'a WebDavUser> {
    let (username, password) = parse_basic_auth(headers)?;
    let user = users.iter().find(|u| u.username == username)?;
    if verify_password(&password, &user.password_hash) {
        Some(user)
    } else {
        None
    }
}

/// Returns `true` if the HTTP / WebDAV method mutates filesystem state or locks
/// and therefore must be rejected with `403 Forbidden` on read-only shares or users.
pub fn is_write_method(method: &Method) -> bool {
    matches!(
        method.as_str().to_ascii_uppercase().as_str(),
        "PUT"
            | "DELETE"
            | "MKCOL"
            | "MOVE"
            | "COPY"
            | "PROPPATCH"
            | "LOCK"
            | "UNLOCK"
            | "POST"
            | "PATCH"
    )
}
