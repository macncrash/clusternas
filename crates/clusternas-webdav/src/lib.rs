pub mod auth;

pub use auth::{
    authenticate, hash_password, is_write_method, parse_basic_auth, verify_password,
};

use axum::{
    body::Body,
    extract::{Request, State},
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Router,
};
use clusternas_core::{
    config::{WebDavConfig, WebDavUser},
    WebDavShare,
};
use dav_server::{fakels::FakeLs, localfs::LocalFs, DavHandler};
use std::path::Path;
use std::sync::Arc;
use tokio::sync::RwLock;
use tracing::{debug, warn};

const WEBDAV_REALM_HEADER: &str = "Basic realm=\"ClusterNAS WebDAV\"";

/// Build an Axum `Router` serving all enabled WebDAV shares configured in `cfg`.
///
/// Features:
/// - HTTP Basic Authentication against `cfg.users` (Argon2id PHC or SHA-256 hex hashes).
/// - `PROPFIND /` root collection listing of all enabled shares accessible to the user.
/// - Longest-prefix routing `/<share_url_path>/*` backed by `dav-server` (`LocalFs` + `FakeLs`).
/// - Strict `read_only` enforcement on both share and user level (`403 Forbidden`).
pub fn build_webdav_router(cfg: Arc<RwLock<WebDavConfig>>) -> Router {
    Router::new()
        .fallback(handle_webdav)
        .with_state(cfg)
}

/// Normalize a share's `url_path` to a clean leading-slash path without trailing slash,
/// e.g. `"media/"` -> `"/media"`, `"/docs/team/"` -> `"/docs/team"`.
pub fn normalize_share_prefix(url_path: &str) -> String {
    let trimmed = url_path.trim().trim_matches('/');
    if trimmed.is_empty() {
        "/".to_string()
    } else {
        format!("/{trimmed}")
    }
}

fn user_allowed_on_share(user: &WebDavUser, share: &WebDavShare) -> bool {
    share.allowed_users.is_empty()
        || share.allowed_users.iter().any(|u| u == &user.username)
}

fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for c in input.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

fn unauthorized_response() -> Response {
    let mut resp = (StatusCode::UNAUTHORIZED, "Unauthorized").into_response();
    resp.headers_mut().insert(
        header::WWW_AUTHENTICATE,
        HeaderValue::from_static(WEBDAV_REALM_HEADER),
    );
    resp
}

fn render_root_propfind(depth: &str, shares: &[&WebDavShare]) -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
<D:multistatus xmlns:D=\"DAV:\">\n\
  <D:response>\n\
    <D:href>/</D:href>\n\
    <D:propstat>\n\
      <D:prop>\n\
        <D:displayname>ClusterNAS WebDAV</D:displayname>\n\
        <D:resourcetype><D:collection/></D:resourcetype>\n\
      </D:prop>\n\
      <D:status>HTTP/1.1 200 OK</D:status>\n\
    </D:propstat>\n\
  </D:response>\n",
    );

    if depth.trim() != "0" {
        for share in shares {
            let prefix = normalize_share_prefix(&share.url_path);
            let href = if prefix == "/" {
                "/".to_string()
            } else {
                format!("{prefix}/")
            };
            let display = xml_escape(&share.name);
            let href_escaped = xml_escape(&href);
            xml.push_str(&format!(
                "  <D:response>\n\
    <D:href>{href_escaped}</D:href>\n\
    <D:propstat>\n\
      <D:prop>\n\
        <D:displayname>{display}</D:displayname>\n\
        <D:resourcetype><D:collection/></D:resourcetype>\n\
      </D:prop>\n\
      <D:status>HTTP/1.1 200 OK</D:status>\n\
    </D:propstat>\n\
  </D:response>\n"
            ));
        }
    }

    xml.push_str("</D:multistatus>\n");
    xml
}

fn handle_root_request(req: &Request, user: &WebDavUser, config: &WebDavConfig) -> Response {
    let method = req.method().as_str().to_ascii_uppercase();
    let visible_shares: Vec<&WebDavShare> = config
        .shares
        .iter()
        .filter(|s| s.enabled && user_allowed_on_share(user, s))
        .collect();

    match method.as_str() {
        "OPTIONS" => {
            let mut resp = StatusCode::OK.into_response();
            let h = resp.headers_mut();
            h.insert("DAV", HeaderValue::from_static("1, 2"));
            h.insert(
                header::ALLOW,
                HeaderValue::from_static("OPTIONS, PROPFIND, GET, HEAD"),
            );
            h.insert("MS-Author-Via", HeaderValue::from_static("DAV"));
            resp
        }
        "PROPFIND" => {
            let depth = req
                .headers()
                .get("Depth")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("1");
            let xml = render_root_propfind(depth, &visible_shares);
            let mut resp = (StatusCode::MULTI_STATUS, xml).into_response();
            resp.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/xml; charset=utf-8"),
            );
            resp
        }
        "GET" | "HEAD" => {
            let mut body = String::from("ClusterNAS WebDAV Shares:\n");
            for s in &visible_shares {
                let prefix = normalize_share_prefix(&s.url_path);
                let mode = if s.read_only || user.read_only {
                    "ro"
                } else {
                    "rw"
                };
                body.push_str(&format!("- {} ({}) [{}]\n", s.name, prefix, mode));
            }
            if method == "HEAD" {
                let mut resp = StatusCode::OK.into_response();
                resp.headers_mut().insert(
                    header::CONTENT_TYPE,
                    HeaderValue::from_static("text/plain; charset=utf-8"),
                );
                resp
            } else {
                (
                    [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
                    body,
                )
                    .into_response()
            }
        }
        _ if is_write_method(req.method()) => {
            (StatusCode::FORBIDDEN, "Root WebDAV directory is read-only").into_response()
        }
        _ => (StatusCode::METHOD_NOT_ALLOWED, "Method not allowed on root").into_response(),
    }
}

fn match_share<'a>(req_path: &str, shares: &'a [WebDavShare]) -> Option<(&'a WebDavShare, String)> {
    let mut best: Option<(&WebDavShare, String)> = None;

    for share in shares.iter().filter(|s| s.enabled) {
        let prefix = normalize_share_prefix(&share.url_path);
        let matched = if prefix == "/" {
            true
        } else {
            req_path == prefix
                || req_path
                    .strip_prefix(&prefix)
                    .map(|rest| rest.starts_with('/'))
                    .unwrap_or(false)
        };

        if matched {
            let replace = match &best {
                None => true,
                Some((_, best_prefix)) => prefix.len() > best_prefix.len(),
            };
            if replace {
                best = Some((share, prefix));
            }
        }
    }

    best
}

async fn handle_webdav(State(cfg): State<Arc<RwLock<WebDavConfig>>>, req: Request) -> Response {
    let config = cfg.read().await.clone();
    if !config.enabled {
        return (StatusCode::SERVICE_UNAVAILABLE, "WebDAV service is disabled").into_response();
    }

    let Some(user) = authenticate(req.headers(), &config.users).cloned() else {
        return unauthorized_response();
    };

    let req_path = req.uri().path().to_string();
    debug!(user = %user.username, method = %req.method(), path = %req_path, "handling WebDAV request");

    if req_path.is_empty() || req_path == "/" {
        return handle_root_request(&req, &user, &config);
    }

    let Some((share, prefix)) = match_share(&req_path, &config.shares) else {
        return (StatusCode::NOT_FOUND, "WebDAV share not found").into_response();
    };

    if !user_allowed_on_share(&user, share) {
        return (
            StatusCode::FORBIDDEN,
            "User is not authorized for this WebDAV share",
        )
            .into_response();
    }

    let effective_read_only = share.read_only || user.read_only;
    if effective_read_only && is_write_method(req.method()) {
        return (
            StatusCode::FORBIDDEN,
            "Write operation forbidden: share or user is read-only",
        )
            .into_response();
    }

    if !Path::new(&share.fs_path).exists() {
        warn!(share = %share.name, fs_path = %share.fs_path, "WebDAV share backing directory missing");
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "WebDAV share backing path is not available",
        )
            .into_response();
    }

    let mut builder = DavHandler::builder()
        .filesystem(LocalFs::new(&share.fs_path, false, false, false))
        .locksystem(FakeLs::new());

    if prefix != "/" {
        builder = builder.strip_prefix(&prefix);
    }

    let dav_handler = builder.build_handler();
    let dav_resp = dav_handler.handle(req).await;
    let (parts, body) = dav_resp.into_parts();
    Response::from_parts(parts, Body::new(body))
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{engine::general_purpose::STANDARD as B64, Engine};
    use http::{Method, Request as HttpRequest};
    use http_body_util::BodyExt;
    use sha2::{Digest, Sha256};
    use std::path::PathBuf;
    use tower::ServiceExt;
    use uuid::Uuid;

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new(prefix: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("{prefix}-{}", Uuid::new_v4().simple()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn basic_header(user: &str, pass: &str) -> String {
        format!("Basic {}", B64.encode(format!("{user}:{pass}")))
    }

    #[test]
    fn password_hashing_and_verification_argon2_and_sha256() {
        let argon_hash = hash_password("s3cret-pass!").unwrap();
        assert!(argon_hash.starts_with("$argon2"));
        assert!(verify_password("s3cret-pass!", &argon_hash));
        assert!(!verify_password("wrong-pass", &argon_hash));

        let sha_hex = hex::encode(Sha256::digest(b"legacy-pass"));
        assert!(verify_password("legacy-pass", &sha_hex));
        assert!(verify_password("legacy-pass", &format!("sha256:{sha_hex}")));
        assert!(!verify_password("other-pass", &sha_hex));

        // Empty or malformed hashes must never verify
        assert!(!verify_password("anything", ""));
        assert!(!verify_password("plain", "plain"));
    }

    #[test]
    fn read_only_write_method_detection() {
        for m in [
            "PUT",
            "DELETE",
            "MKCOL",
            "MOVE",
            "COPY",
            "PROPPATCH",
            "LOCK",
            "UNLOCK",
            "POST",
            "PATCH",
        ] {
            let method = Method::from_bytes(m.as_bytes()).unwrap();
            assert!(is_write_method(&method), "{m} must be treated as write");
        }

        for m in ["GET", "HEAD", "OPTIONS", "PROPFIND"] {
            let method = Method::from_bytes(m.as_bytes()).unwrap();
            assert!(!is_write_method(&method), "{m} must be treated as read");
        }
    }

    #[tokio::test]
    async fn webdav_router_auth_root_propfind_and_read_only_enforcement() {
        let tmp = TempDirGuard::new("clusternas-webdav-test");
        let rw_dir = tmp.0.join("rw");
        let ro_dir = tmp.0.join("ro");
        std::fs::create_dir_all(&rw_dir).unwrap();
        std::fs::create_dir_all(&ro_dir).unwrap();
        std::fs::write(ro_dir.join("readme.txt"), "hello webdav").unwrap();

        let admin_hash = hash_password("admin-secret").unwrap();
        let reader_hash = hex::encode(Sha256::digest(b"reader-secret"));

        let cfg = Arc::new(RwLock::new(WebDavConfig {
            enabled: true,
            bind_addr: "127.0.0.1".to_string(),
            port: 8444,
            shares: vec![
                WebDavShare {
                    id: "1".into(),
                    name: "Media".into(),
                    url_path: "/media".into(),
                    fs_path: rw_dir.to_string_lossy().to_string(),
                    dataset: None,
                    read_only: false,
                    enabled: true,
                    allowed_users: vec![],
                },
                WebDavShare {
                    id: "2".into(),
                    name: "Archive".into(),
                    url_path: "archive".into(),
                    fs_path: ro_dir.to_string_lossy().to_string(),
                    dataset: None,
                    read_only: true,
                    enabled: true,
                    allowed_users: vec![],
                },
            ],
            users: vec![
                WebDavUser {
                    username: "admin".into(),
                    password_hash: admin_hash,
                    read_only: false,
                },
                WebDavUser {
                    username: "reader".into(),
                    password_hash: reader_hash,
                    read_only: true,
                },
            ],
        }));

        let app = build_webdav_router(cfg);

        // 1. Missing credentials -> 401 with WWW-Authenticate
        let resp = app
            .clone()
            .oneshot(HttpRequest::builder().uri("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            resp.headers()
                .get(header::WWW_AUTHENTICATE)
                .unwrap()
                .to_str()
                .unwrap(),
            WEBDAV_REALM_HEADER
        );

        // 2. PROPFIND / lists configured shares
        let propfind_method = Method::from_bytes(b"PROPFIND").unwrap();
        let resp = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .method(propfind_method)
                    .uri("/")
                    .header(header::AUTHORIZATION, basic_header("admin", "admin-secret"))
                    .header("Depth", "1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::MULTI_STATUS);
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let xml = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(xml.contains("<D:href>/media/</D:href>"));
        assert!(xml.contains("<D:href>/archive/</D:href>"));

        // 3. GET file on read-only share succeeds
        let resp = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .method(Method::GET)
                    .uri("/archive/readme.txt")
                    .header(header::AUTHORIZATION, basic_header("reader", "reader-secret"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(&bytes[..], b"hello webdav");

        // 4. PUT on read-only share is rejected with 403 even for rw user
        let resp = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .method(Method::PUT)
                    .uri("/archive/new.txt")
                    .header(header::AUTHORIZATION, basic_header("admin", "admin-secret"))
                    .body(Body::from("blocked"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);

        // 5. MKCOL on rw share by read-only user is rejected with 403
        let mkcol = Method::from_bytes(b"MKCOL").unwrap();
        let resp = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .method(mkcol)
                    .uri("/media/newdir")
                    .header(header::AUTHORIZATION, basic_header("reader", "reader-secret"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);

        // 6. PUT on rw share by rw user succeeds
        let resp = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .method(Method::PUT)
                    .uri("/media/hello.txt")
                    .header(header::AUTHORIZATION, basic_header("admin", "admin-secret"))
                    .body(Body::from("written via webdav"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert!(
            resp.status().is_success(),
            "expected 2xx for PUT on rw share, got {}",
            resp.status()
        );
        assert_eq!(
            std::fs::read_to_string(rw_dir.join("hello.txt")).unwrap(),
            "written via webdav"
        );
    }
}
