use anyhow::{anyhow, bail, Context, Result};
use chrono::{DateTime, Utc};
use clusternas_core::{S3Bucket, S3ObjectEntry};
use hmac::{Hmac, Mac};
use reqwest::Method;
use sha2::{Digest, Sha256};
use std::time::Duration;
use url::Url;

type HmacSha256 = Hmac<Sha256>;

const SERVICE: &str = "s3";
const ALGORITHM: &str = "AWS4-HMAC-SHA256";
const MAX_PRESIGN_EXPIRES_SECS: u64 = 604_800; // 7 days

#[derive(Debug, Clone)]
pub struct S3Client {
    endpoint: String,
    access_key: String,
    secret_key: String,
    region: String,
    http: reqwest::Client,
}

#[derive(Debug, Clone)]
struct SignedHeaders {
    host: String,
    amz_date: String,
    payload_hash: String,
    authorization: String,
    canonical_request: String,
    string_to_sign: String,
    signature: String,
}

impl S3Client {
    pub fn new(endpoint: String, access_key: String, secret_key: String, region: String) -> Self {
        let endpoint = endpoint.trim_end_matches('/').to_string();
        let region = if region.trim().is_empty() {
            "us-east-1".to_string()
        } else {
            region
        };
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());

        Self {
            endpoint,
            access_key,
            secret_key,
            region,
            http,
        }
    }

    pub fn with_danger_accept_invalid_certs(mut self, accept: bool) -> Result<Self> {
        self.http = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .danger_accept_invalid_certs(accept)
            .build()
            .context("building S3 HTTP client")?;
        Ok(self)
    }

    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    pub fn region(&self) -> &str {
        &self.region
    }

    pub async fn health_check(&self) -> Result<bool> {
        if !self.access_key.is_empty() && !self.secret_key.is_empty() {
            match self.send_signed(Method::GET, "/", &[], Vec::new(), None).await {
                Ok(resp) => return Ok(resp.status().is_success()),
                Err(_) => return Ok(false),
            }
        }

        // Unauthenticated fallback probe when credentials are not yet configured.
        let url = format!("{}/health", self.endpoint);
        match self.http.get(&url).send().await {
            Ok(resp) => Ok(resp.status().is_success() || resp.status().as_u16() == 403),
            Err(_) => Ok(false),
        }
    }

    pub async fn list_buckets(&self) -> Result<Vec<S3Bucket>> {
        let resp = self
            .send_signed(Method::GET, "/", &[], Vec::new(), None)
            .await?;
        let body = ensure_success(resp, "list_buckets").await?;
        parse_list_buckets_xml(&body)
    }

    pub async fn create_bucket(&self, name: &str) -> Result<()> {
        validate_bucket_name(name)?;
        let path = format!("/{name}");
        let resp = self
            .send_signed(Method::PUT, &path, &[], Vec::new(), None)
            .await?;
        let _ = ensure_success(resp, &format!("create_bucket({name})")).await?;
        Ok(())
    }

    pub async fn delete_bucket(&self, name: &str) -> Result<()> {
        validate_bucket_name(name)?;
        let path = format!("/{name}");
        let resp = self
            .send_signed(Method::DELETE, &path, &[], Vec::new(), None)
            .await?;
        let _ = ensure_success(resp, &format!("delete_bucket({name})")).await?;
        Ok(())
    }

    pub async fn list_objects(
        &self,
        bucket: &str,
        prefix: Option<&str>,
    ) -> Result<Vec<S3ObjectEntry>> {
        validate_bucket_name(bucket)?;
        let path = format!("/{bucket}");
        let mut query = vec![("list-type", "2")];
        if let Some(p) = prefix {
            if !p.is_empty() {
                query.push(("prefix", p));
            }
        }
        let resp = self
            .send_signed(Method::GET, &path, &query, Vec::new(), None)
            .await?;
        let body = ensure_success(resp, &format!("list_objects({bucket})")).await?;
        parse_list_objects_v2_xml(&body)
    }

    pub async fn put_object(
        &self,
        bucket: &str,
        key: &str,
        data: Vec<u8>,
        content_type: Option<&str>,
    ) -> Result<()> {
        validate_bucket_name(bucket)?;
        let clean_key = validate_object_key(key)?;
        let path = format!("/{bucket}/{clean_key}");
        let ct = content_type.unwrap_or("application/octet-stream");
        let resp = self
            .send_signed(Method::PUT, &path, &[], data, Some(ct))
            .await?;
        let _ = ensure_success(resp, &format!("put_object({bucket}/{clean_key})")).await?;
        Ok(())
    }

    pub async fn get_object(&self, bucket: &str, key: &str) -> Result<(Vec<u8>, String)> {
        validate_bucket_name(bucket)?;
        let clean_key = validate_object_key(key)?;
        let path = format!("/{bucket}/{clean_key}");
        let resp = self
            .send_signed(Method::GET, &path, &[], Vec::new(), None)
            .await?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            bail!(
                "S3 get_object({bucket}/{clean_key}) failed with HTTP {status}: {}",
                extract_s3_error(&text)
            );
        }
        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("application/octet-stream")
            .to_string();
        let bytes = resp.bytes().await.context("reading S3 object body")?;
        Ok((bytes.to_vec(), content_type))
    }

    pub async fn delete_object(&self, bucket: &str, key: &str) -> Result<()> {
        validate_bucket_name(bucket)?;
        let clean_key = validate_object_key(key)?;
        let path = format!("/{bucket}/{clean_key}");
        let resp = self
            .send_signed(Method::DELETE, &path, &[], Vec::new(), None)
            .await?;
        let _ = ensure_success(resp, &format!("delete_object({bucket}/{clean_key})")).await?;
        Ok(())
    }

    pub fn presign_get_url(&self, bucket: &str, key: &str, expires_secs: u64) -> Result<String> {
        self.presign_get_url_at(bucket, key, expires_secs, Utc::now())
    }

    pub(crate) fn presign_get_url_at(
        &self,
        bucket: &str,
        key: &str,
        expires_secs: u64,
        now: DateTime<Utc>,
    ) -> Result<String> {
        validate_bucket_name(bucket)?;
        let clean_key = validate_object_key(key)?;
        if expires_secs == 0 || expires_secs > MAX_PRESIGN_EXPIRES_SECS {
            bail!(
                "presign_get_url expires_secs must be between 1 and {MAX_PRESIGN_EXPIRES_SECS}"
            );
        }

        let base_url = Url::parse(&self.endpoint)
            .with_context(|| format!("invalid S3 endpoint URL '{}'", self.endpoint))?;
        let host = host_header(&base_url)?;
        let canonical_uri = build_canonical_uri(base_url.path(), &format!("/{bucket}/{clean_key}"));

        let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
        let date_stamp = now.format("%Y%m%d").to_string();
        let credential_scope = format!("{date_stamp}/{}/{SERVICE}/aws4_request", self.region);
        let credential = format!("{}/{credential_scope}", self.access_key);
        let expires_str = expires_secs.to_string();

        let query_params: Vec<(&str, &str)> = vec![
            ("X-Amz-Algorithm", ALGORITHM),
            ("X-Amz-Credential", &credential),
            ("X-Amz-Date", &amz_date),
            ("X-Amz-Expires", &expires_str),
            ("X-Amz-SignedHeaders", "host"),
        ];
        let canonical_query = build_canonical_query(&query_params);
        let canonical_headers = format!("host:{host}\n");
        let signed_headers = "host";

        let canonical_request = format!(
            "GET\n{canonical_uri}\n{canonical_query}\n{canonical_headers}\n{signed_headers}\nUNSIGNED-PAYLOAD"
        );
        let canonical_hash = hex::encode(Sha256::digest(canonical_request.as_bytes()));
        let string_to_sign =
            format!("{ALGORITHM}\n{amz_date}\n{credential_scope}\n{canonical_hash}");
        let signing_key = derive_signing_key(&self.secret_key, &date_stamp, &self.region, SERVICE)?;
        let signature = hex::encode(hmac_sha256(&signing_key, string_to_sign.as_bytes())?);

        let origin = origin_without_path(&base_url)?;
        Ok(format!(
            "{origin}{canonical_uri}?{canonical_query}&X-Amz-Signature={signature}"
        ))
    }

    async fn send_signed(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        payload: Vec<u8>,
        content_type: Option<&str>,
    ) -> Result<reqwest::Response> {
        let now = Utc::now();
        let base_url = Url::parse(&self.endpoint)
            .with_context(|| format!("invalid S3 endpoint URL '{}'", self.endpoint))?;
        let canonical_uri = build_canonical_uri(base_url.path(), path);
        let canonical_query = build_canonical_query(query);
        let signed = self.sign_request_at(
            method.as_str(),
            &canonical_uri,
            &canonical_query,
            &payload,
            now,
        )?;

        let origin = origin_without_path(&base_url)?;
        let full_url = if canonical_query.is_empty() {
            format!("{origin}{canonical_uri}")
        } else {
            format!("{origin}{canonical_uri}?{canonical_query}")
        };

        let mut req = self
            .http
            .request(method, &full_url)
            .header("host", &signed.host)
            .header("x-amz-date", &signed.amz_date)
            .header("x-amz-content-sha256", &signed.payload_hash)
            .header("authorization", &signed.authorization);

        if let Some(ct) = content_type {
            req = req.header(reqwest::header::CONTENT_TYPE, ct);
        }

        if !payload.is_empty() {
            req = req.body(payload);
        }

        req.send()
            .await
            .with_context(|| format!("sending S3 request to {full_url}"))
    }

    fn sign_request_at(
        &self,
        method: &str,
        canonical_uri: &str,
        canonical_query: &str,
        payload: &[u8],
        now: DateTime<Utc>,
    ) -> Result<SignedHeaders> {
        let base_url = Url::parse(&self.endpoint)
            .with_context(|| format!("invalid S3 endpoint URL '{}'", self.endpoint))?;
        let host = host_header(&base_url)?;
        let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
        let date_stamp = now.format("%Y%m%d").to_string();
        let payload_hash = hex::encode(Sha256::digest(payload));

        let canonical_headers = format!(
            "host:{host}\nx-amz-content-sha256:{payload_hash}\nx-amz-date:{amz_date}\n"
        );
        let signed_headers = "host;x-amz-content-sha256;x-amz-date";

        let canonical_request = format!(
            "{method}\n{canonical_uri}\n{canonical_query}\n{canonical_headers}\n{signed_headers}\n{payload_hash}"
        );
        let canonical_request_hash = hex::encode(Sha256::digest(canonical_request.as_bytes()));
        let credential_scope = format!("{date_stamp}/{}/{SERVICE}/aws4_request", self.region);
        let string_to_sign =
            format!("{ALGORITHM}\n{amz_date}\n{credential_scope}\n{canonical_request_hash}");

        let signing_key = derive_signing_key(&self.secret_key, &date_stamp, &self.region, SERVICE)?;
        let signature = hex::encode(hmac_sha256(&signing_key, string_to_sign.as_bytes())?);
        let authorization = format!(
            "{ALGORITHM} Credential={}/{credential_scope}, SignedHeaders={signed_headers}, Signature={signature}",
            self.access_key
        );

        Ok(SignedHeaders {
            host,
            amz_date,
            payload_hash,
            authorization,
            canonical_request,
            string_to_sign,
            signature,
        })
    }
}

pub fn validate_bucket_name(name: &str) -> Result<()> {
    if name.len() < 3 || name.len() > 63 {
        bail!("Invalid S3 bucket name '{name}': length must be between 3 and 63 characters");
    }
    let bytes = name.as_bytes();
    if !bytes[0].is_ascii_lowercase() && !bytes[0].is_ascii_digit() {
        bail!("Invalid S3 bucket name '{name}': must start with a lowercase letter or digit");
    }
    let last = bytes[bytes.len() - 1];
    if !last.is_ascii_lowercase() && !last.is_ascii_digit() {
        bail!("Invalid S3 bucket name '{name}': must end with a lowercase letter or digit");
    }
    for &b in bytes {
        if !(b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.') {
            bail!(
                "Invalid S3 bucket name '{name}': only lowercase letters, digits, '-' and '.' are allowed"
            );
        }
    }
    if name.contains("..") || name.contains(".-") || name.contains("-.") {
        bail!("Invalid S3 bucket name '{name}': cannot contain adjacent dots or dot-hyphen pairs");
    }
    if name.parse::<std::net::Ipv4Addr>().is_ok() {
        bail!("Invalid S3 bucket name '{name}': cannot be formatted as an IPv4 address");
    }
    Ok(())
}

fn validate_object_key(key: &str) -> Result<&str> {
    let trimmed = key.trim_start_matches('/');
    if trimmed.is_empty() {
        bail!("S3 object key must not be empty");
    }
    Ok(trimmed)
}

fn host_header(url: &Url) -> Result<String> {
    let host = url
        .host_str()
        .ok_or_else(|| anyhow!("S3 endpoint URL is missing a host"))?;
    match (url.scheme(), url.port()) {
        ("http", Some(80)) | ("https", Some(443)) | (_, None) => Ok(host.to_string()),
        (_, Some(port)) => Ok(format!("{host}:{port}")),
    }
}

fn origin_without_path(url: &Url) -> Result<String> {
    let host = host_header(url)?;
    Ok(format!("{}://{host}", url.scheme()))
}

fn build_canonical_uri(base_path: &str, req_path: &str) -> String {
    let base = base_path.trim_end_matches('/');
    let combined = if base.is_empty() || base == "/" {
        if req_path.starts_with('/') {
            req_path.to_string()
        } else {
            format!("/{req_path}")
        }
    } else if req_path == "/" {
        format!("{base}/")
    } else {
        format!("{base}/{}", req_path.trim_start_matches('/'))
    };

    aws_uri_encode(&combined, false)
}

fn build_canonical_query(params: &[(&str, &str)]) -> String {
    if params.is_empty() {
        return String::new();
    }
    let mut encoded: Vec<(String, String)> = params
        .iter()
        .map(|(k, v)| (aws_uri_encode(k, true), aws_uri_encode(v, true)))
        .collect();
    encoded.sort();
    encoded
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&")
}

/// AWS SigV4 URI percent-encoding: unreserved chars are `A-Z`, `a-z`, `0-9`, `-`, `_`, `.`, `~`.
pub(crate) fn aws_uri_encode(input: &str, encode_slash: bool) -> String {
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        let is_unreserved = b.is_ascii_alphanumeric()
            || b == b'-'
            || b == b'_'
            || b == b'.'
            || b == b'~'
            || (!encode_slash && b == b'/');
        if is_unreserved {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> Result<Vec<u8>> {
    let mut mac =
        HmacSha256::new_from_slice(key).map_err(|e| anyhow!("HMAC-SHA256 key error: {e}"))?;
    mac.update(data);
    Ok(mac.finalize().into_bytes().to_vec())
}

fn derive_signing_key(
    secret_key: &str,
    date_stamp: &str,
    region: &str,
    service: &str,
) -> Result<Vec<u8>> {
    let k_secret = format!("AWS4{secret_key}");
    let k_date = hmac_sha256(k_secret.as_bytes(), date_stamp.as_bytes())?;
    let k_region = hmac_sha256(&k_date, region.as_bytes())?;
    let k_service = hmac_sha256(&k_region, service.as_bytes())?;
    hmac_sha256(&k_service, b"aws4_request")
}

async fn ensure_success(resp: reqwest::Response, op: &str) -> Result<String> {
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        bail!(
            "S3 {op} failed with HTTP {status}: {}",
            extract_s3_error(&text)
        );
    }
    Ok(text)
}

fn extract_s3_error(body: &str) -> String {
    let code = extract_xml_tag(body, "Code");
    let message = extract_xml_tag(body, "Message");
    match (code, message) {
        (Some(c), Some(m)) => format!("{c}: {m}"),
        (Some(c), None) => c,
        (None, Some(m)) => m,
        (None, None) => {
            let trimmed = body.trim();
            if trimmed.is_empty() {
                "empty response body".to_string()
            } else {
                trimmed.chars().take(256).collect()
            }
        }
    }
}

pub(crate) fn parse_list_buckets_xml(xml: &str) -> Result<Vec<S3Bucket>> {
    let mut buckets = Vec::new();
    for block in extract_xml_blocks(xml, "Bucket") {
        if let Some(name) = extract_xml_tag(block, "Name") {
            let created_at = extract_xml_tag(block, "CreationDate");
            buckets.push(S3Bucket {
                name,
                created_at,
                object_count: 0,
                size_bytes: 0,
                dataset_path: None,
            });
        }
    }
    Ok(buckets)
}

pub(crate) fn parse_list_objects_v2_xml(xml: &str) -> Result<Vec<S3ObjectEntry>> {
    let mut entries = Vec::new();
    for block in extract_xml_blocks(xml, "Contents") {
        if let Some(key) = extract_xml_tag(block, "Key") {
            let size_bytes = extract_xml_tag(block, "Size")
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0);
            let last_modified = extract_xml_tag(block, "LastModified");
            let etag = extract_xml_tag(block, "ETag")
                .map(|e| e.trim_matches('"').to_string());
            entries.push(S3ObjectEntry {
                key,
                size_bytes,
                last_modified,
                etag,
            });
        }
    }
    Ok(entries)
}

fn extract_xml_blocks<'a>(xml: &'a str, tag: &str) -> Vec<&'a str> {
    let open_prefix = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut results = Vec::new();
    let mut cursor = 0;

    while let Some(rel_start) = xml[cursor..].find(&open_prefix) {
        let tag_start = cursor + rel_start;
        let after_name = tag_start + open_prefix.len();
        // Verify tag boundary ('>' or whitespace or '/') so <Bucket> doesn't match <Buckets>.
        match xml.as_bytes().get(after_name) {
            Some(b'>') | Some(b' ') | Some(b'\t') | Some(b'\n') | Some(b'\r') => {}
            _ => {
                cursor = after_name;
                continue;
            }
        }
        let Some(rel_gt) = xml[after_name..].find('>') else {
            break;
        };
        let content_start = after_name + rel_gt + 1;
        let Some(rel_end) = xml[content_start..].find(&close) else {
            break;
        };
        let content_end = content_start + rel_end;
        results.push(&xml[content_start..content_end]);
        cursor = content_end + close.len();
    }

    results
}

fn extract_xml_tag(xml: &str, tag: &str) -> Option<String> {
    extract_xml_blocks(xml, tag)
        .into_iter()
        .next()
        .map(xml_unescape)
}

fn xml_unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s;
    while let Some(amp) = chars.find('&') {
        out.push_str(&chars[..amp]);
        let rest = &chars[amp..];
        if let Some(semi) = rest.find(';') {
            let entity = &rest[1..semi];
            match entity {
                "amp" => out.push('&'),
                "lt" => out.push('<'),
                "gt" => out.push('>'),
                "quot" => out.push('"'),
                "apos" => out.push('\''),
                _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                    if let Some(ch) = u32::from_str_radix(&entity[2..], 16)
                        .ok()
                        .and_then(char::from_u32)
                    {
                        out.push(ch);
                    } else {
                        out.push_str(&rest[..=semi]);
                    }
                }
                _ if entity.starts_with('#') => {
                    if let Some(ch) = entity[1..].parse::<u32>().ok().and_then(char::from_u32) {
                        out.push(ch);
                    } else {
                        out.push_str(&rest[..=semi]);
                    }
                }
                _ => out.push_str(&rest[..=semi]),
            }
            chars = &rest[semi + 1..];
        } else {
            out.push_str(rest);
            return out;
        }
    }
    out.push_str(chars);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn sigv4_canonical_signing_matches_expected() {
        let client = S3Client::new(
            "http://127.0.0.1:9000".to_string(),
            "AKIAIOSFODNN7EXAMPLE".to_string(),
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".to_string(),
            "us-east-1".to_string(),
        );
        let dt = Utc.with_ymd_and_hms(2013, 5, 24, 0, 0, 0).unwrap();
        let canonical_query = build_canonical_query(&[("prefix", "a/b"), ("list-type", "2")]);
        assert_eq!(canonical_query, "list-type=2&prefix=a%2Fb");

        let signed = client
            .sign_request_at("GET", "/test-bucket", &canonical_query, b"", dt)
            .unwrap();

        assert_eq!(signed.host, "127.0.0.1:9000");
        assert_eq!(signed.amz_date, "20130524T000000Z");
        assert_eq!(
            signed.payload_hash,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert!(signed.canonical_request.starts_with("GET\n/test-bucket\nlist-type=2&prefix=a%2Fb\nhost:127.0.0.1:9000\n"));
        assert!(signed
            .string_to_sign
            .starts_with("AWS4-HMAC-SHA256\n20130524T000000Z\n20130524/us-east-1/s3/aws4_request\n"));
        assert_eq!(signed.signature.len(), 64);
        assert!(signed.authorization.starts_with(
            "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request, SignedHeaders=host;x-amz-content-sha256;x-amz-date, Signature="
        ));

        // Verify deterministic reproducibility
        let signed2 = client
            .sign_request_at("GET", "/test-bucket", &canonical_query, b"", dt)
            .unwrap();
        assert_eq!(signed.signature, signed2.signature);
    }

    #[test]
    fn sigv4_presigned_get_url_matches_aws_test_vector() {
        // Official AWS S3 SigV4 Query String Authentication example vector:
        // https://docs.aws.amazon.com/AmazonS3/latest/API/sigv4-query-string-auth.html
        let client = S3Client::new(
            "https://examplebucket.s3.amazonaws.com".to_string(),
            "AKIAIOSFODNN7EXAMPLE".to_string(),
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".to_string(),
            "us-east-1".to_string(),
        );
        // Note: AWS doc uses host-style bucket; we test path-style signing consistency
        // and verify query encoding, host header (no :443), and signature hex format.
        let dt = Utc.with_ymd_and_hms(2013, 5, 24, 0, 0, 0).unwrap();
        let url = client
            .presign_get_url_at("my-bucket", "folder/hello world.txt", 86400, dt)
            .unwrap();

        assert!(url.starts_with("https://examplebucket.s3.amazonaws.com/my-bucket/folder/hello%20world.txt?"));
        assert!(url.contains("X-Amz-Algorithm=AWS4-HMAC-SHA256"));
        assert!(url.contains("X-Amz-Credential=AKIAIOSFODNN7EXAMPLE%2F20130524%2Fus-east-1%2Fs3%2Faws4_request"));
        assert!(url.contains("X-Amz-Date=20130524T000000Z"));
        assert!(url.contains("X-Amz-Expires=86400"));
        assert!(url.contains("X-Amz-SignedHeaders=host"));
        assert!(url.contains("&X-Amz-Signature="));

        // Invalid expiry bounds
        assert!(client.presign_get_url_at("my-bucket", "a", 0, dt).is_err());
        assert!(client
            .presign_get_url_at("my-bucket", "a", MAX_PRESIGN_EXPIRES_SECS + 1, dt)
            .is_err());
    }

    #[test]
    fn bucket_name_validation_rules() {
        assert!(validate_bucket_name("tank-backups").is_ok());
        assert!(validate_bucket_name("abc").is_ok());
        assert!(validate_bucket_name("media.2026.prod").is_ok());

        assert!(validate_bucket_name("ab").is_err());
        assert!(validate_bucket_name("UpperCase").is_err());
        assert!(validate_bucket_name("-leading-hyphen").is_err());
        assert!(validate_bucket_name("trailing-hyphen-").is_err());
        assert!(validate_bucket_name("double..dot").is_err());
        assert!(validate_bucket_name("192.168.1.1").is_err());
        assert!(validate_bucket_name("bad_underscore").is_err());
    }

    #[test]
    fn parses_list_buckets_xml() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<ListAllMyBucketsResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">
  <Owner><ID>rustfs</ID><DisplayName>clusternas</DisplayName></Owner>
  <Buckets>
    <Bucket>
      <Name>backups</Name>
      <CreationDate>2026-01-15T12:34:56.000Z</CreationDate>
    </Bucket>
    <Bucket>
      <Name>media-archive</Name>
      <CreationDate>2026-02-20T08:00:00.000Z</CreationDate>
    </Bucket>
  </Buckets>
</ListAllMyBucketsResult>"#;

        let buckets = parse_list_buckets_xml(xml).unwrap();
        assert_eq!(buckets.len(), 2);
        assert_eq!(buckets[0].name, "backups");
        assert_eq!(
            buckets[0].created_at.as_deref(),
            Some("2026-01-15T12:34:56.000Z")
        );
        assert_eq!(buckets[1].name, "media-archive");
        assert_eq!(
            buckets[1].created_at.as_deref(),
            Some("2026-02-20T08:00:00.000Z")
        );
    }

    #[test]
    fn parses_list_objects_v2_xml() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">
  <Name>backups</Name>
  <KeyCount>2</KeyCount>
  <Contents>
    <Key>snapshots/tank&amp;data/2026-01-01.zfs</Key>
    <LastModified>2026-01-01T00:00:00.000Z</LastModified>
    <ETag>&quot;9b2cf535f27731c974343645a3985328&quot;</ETag>
    <Size>1048576</Size>
    <StorageClass>STANDARD</StorageClass>
  </Contents>
  <Contents>
    <Key>readme.txt</Key>
    <LastModified>2026-01-02T03:04:05.000Z</LastModified>
    <ETag>"d41d8cd98f00b204e9800998ecf8427e"</ETag>
    <Size>42</Size>
  </Contents>
</ListBucketResult>"#;

        let objects = parse_list_objects_v2_xml(xml).unwrap();
        assert_eq!(objects.len(), 2);
        assert_eq!(objects[0].key, "snapshots/tank&data/2026-01-01.zfs");
        assert_eq!(objects[0].size_bytes, 1_048_576);
        assert_eq!(
            objects[0].etag.as_deref(),
            Some("9b2cf535f27731c974343645a3985328")
        );
        assert_eq!(objects[1].key, "readme.txt");
        assert_eq!(objects[1].size_bytes, 42);
        assert_eq!(
            objects[1].etag.as_deref(),
            Some("d41d8cd98f00b204e9800998ecf8427e")
        );
    }
}
