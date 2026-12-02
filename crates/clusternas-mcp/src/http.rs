use crate::protocol::{
    JsonRpcResponse, McpInfo, McpServer, SseSubscriberGuard, JSONRPC_PARSE_ERROR,
    RESOURCE_ALERTS_ACTIVE, RESOURCE_SECURITY_TOKEN, RESOURCE_SHARING_PROTOCOLS,
    RESOURCE_STORAGE_DISKS, RESOURCE_STORAGE_POOLS,
};
use axum::{
    body::Bytes,
    extract::State,
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Response,
    },
    routing::{get, post},
    Json, Router,
};
use clusternas_core::Alert;
use futures::stream::{self, Stream};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast;
use uuid::Uuid;

const MCP_SESSION_HEADER: &str = "mcp-session-id";

pub fn mcp_router(server: Arc<McpServer>) -> Router {
    Router::new()
        .route("/mcp", post(handle_mcp_post))
        .route("/mcp/sse", get(handle_mcp_sse))
        .route("/mcp/info", get(handle_mcp_info))
        .with_state(server)
}

async fn handle_mcp_post(
    State(server): State<Arc<McpServer>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let payload: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(err) => {
            let rpc_err = JsonRpcResponse::err(
                None,
                JSONRPC_PARSE_ERROR,
                format!("Parse error: {err}"),
                None,
            );
            return (StatusCode::BAD_REQUEST, Json(rpc_err)).into_response();
        }
    };

    let is_initialize = payload
        .get("method")
        .and_then(Value::as_str)
        .map(|m| m == "initialize")
        .unwrap_or(false);

    let session_id = headers
        .get(MCP_SESSION_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(ToString::to_string)
        .or_else(|| {
            if is_initialize {
                Some(Uuid::new_v4().to_string())
            } else {
                None
            }
        });

    match server.handle_json(payload).await {
        None => {
            let mut resp = StatusCode::ACCEPTED.into_response();
            attach_session_header(&mut resp, session_id.as_deref());
            resp
        }
        Some(value) => {
            let mut resp = (StatusCode::OK, Json(value)).into_response();
            attach_session_header(&mut resp, session_id.as_deref());
            resp
        }
    }
}

fn attach_session_header(resp: &mut Response, session_id: Option<&str>) {
    if let Some(sid) = session_id {
        if let Ok(val) = HeaderValue::from_str(sid) {
            resp.headers_mut().insert(MCP_SESSION_HEADER, val);
        }
    }
}

struct SseState {
    _guard: SseSubscriberGuard,
    rx: broadcast::Receiver<Alert>,
    queue: VecDeque<Event>,
}

async fn handle_mcp_sse(
    State(server): State<Arc<McpServer>>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let guard = server.register_sse_subscriber();
    let rx = server.alert_engine().subscribe();

    let state = SseState {
        _guard: guard,
        rx,
        queue: VecDeque::new(),
    };

    let event_stream = stream::unfold(state, |mut st| async move {
        if let Some(evt) = st.queue.pop_front() {
            return Some((Ok(evt), st));
        }

        loop {
            match st.rx.recv().await {
                Ok(alert) => {
                    for evt in alert_to_sse_events(&alert) {
                        st.queue.push_back(evt);
                    }
                    if let Some(evt) = st.queue.pop_front() {
                        return Some((Ok(evt), st));
                    }
                }
                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                    tracing::warn!(skipped, "MCP SSE subscriber lagged behind alert stream");
                    let evt = Event::default().event("message").data(
                        json!({
                            "jsonrpc": "2.0",
                            "method": "notifications/resources/updated",
                            "params": { "uri": RESOURCE_ALERTS_ACTIVE }
                        })
                        .to_string(),
                    );
                    return Some((Ok(evt), st));
                }
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    });

    Sse::new(event_stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("ping"),
    )
}

fn alert_to_sse_events(alert: &Alert) -> Vec<Event> {
    let mut events = Vec::new();

    let alert_notif = json!({
        "jsonrpc": "2.0",
        "method": "notifications/clusternas/alert",
        "params": {
            "alert": alert
        }
    });
    events.push(
        Event::default()
            .event("message")
            .data(alert_notif.to_string()),
    );

    let mut updated_uris = vec![RESOURCE_ALERTS_ACTIVE];
    if alert.source.starts_with("zpool:") {
        updated_uris.push(RESOURCE_STORAGE_POOLS);
    } else if alert.source.starts_with("disk:") {
        updated_uris.push(RESOURCE_STORAGE_DISKS);
    } else if alert.source == "keyvault" {
        updated_uris.push(RESOURCE_SECURITY_TOKEN);
    } else if alert.source == "protocols" {
        updated_uris.push(RESOURCE_SHARING_PROTOCOLS);
    }

    for uri in updated_uris {
        let res_notif = json!({
            "jsonrpc": "2.0",
            "method": "notifications/resources/updated",
            "params": {
                "uri": uri
            }
        });
        events.push(Event::default().event("message").data(res_notif.to_string()));
    }

    events
}

async fn handle_mcp_info(State(server): State<Arc<McpServer>>) -> Json<McpInfo> {
    Json(server.info().await)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::test_support::MockDataProvider;
    use axum::body::Body;
    use clusternas_core::AlertSeverity;
    use http::{Method, Request};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    #[tokio::test]
    async fn http_mcp_post_and_info_work() {
        let provider = Arc::new(MockDataProvider::new());
        let server = Arc::new(McpServer::new(provider));
        let app = mcp_router(server);

        // Initialize over POST /mcp
        let init_req = Request::builder()
            .method(Method::POST)
            .uri("/mcp")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "initialize",
                    "params": { "protocolVersion": "2025-03-26" }
                })
                .to_string(),
            ))
            .unwrap();
        let resp = app.clone().oneshot(init_req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert!(resp.headers().get(MCP_SESSION_HEADER).is_some());
        let body = resp.into_body().collect().await.unwrap().to_bytes();
        let parsed: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(parsed["result"]["protocolVersion"], "2025-03-26");

        // Notification returns 202 Accepted with empty body
        let notif_req = Request::builder()
            .method(Method::POST)
            .uri("/mcp")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({
                    "jsonrpc": "2.0",
                    "method": "notifications/initialized"
                })
                .to_string(),
            ))
            .unwrap();
        let notif_resp = app.clone().oneshot(notif_req).await.unwrap();
        assert_eq!(notif_resp.status(), StatusCode::ACCEPTED);

        // GET /mcp/info returns tools, resources, and subscriber count
        let info_req = Request::builder()
            .method(Method::GET)
            .uri("/mcp/info")
            .body(Body::empty())
            .unwrap();
        let info_resp = app.oneshot(info_req).await.unwrap();
        assert_eq!(info_resp.status(), StatusCode::OK);
        let info_bytes = info_resp.into_body().collect().await.unwrap().to_bytes();
        let info: McpInfo = serde_json::from_slice(&info_bytes).unwrap();
        assert_eq!(info.tools.len(), 14);
        assert_eq!(info.resources.len(), 6);
        assert_eq!(info.active_subscribers, 0);
    }

    #[tokio::test]
    async fn http_mcp_sse_pushes_alert_and_resource_updated_notifications() {
        let provider = Arc::new(MockDataProvider::new());
        let alerts = provider.alerts.clone();
        let server = Arc::new(McpServer::new(provider));
        let app = mcp_router(Arc::clone(&server));

        let sse_req = Request::builder()
            .method(Method::GET)
            .uri("/mcp/sse")
            .body(Body::empty())
            .unwrap();
        let resp = app.oneshot(sse_req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(server.sse_subscriber_count(), 1);

        // Emit an alert and verify SSE frames arrive
        alerts
            .emit(
                "DISK_TEMP_WARNING",
                AlertSeverity::Warning,
                "disk:nvd0",
                "Drive nvd0 warm",
                "Drive nvd0 at 52C",
            )
            .await;

        let mut body = resp.into_body();
        let mut collected = String::new();
        for _ in 0..3 {
            let frame = tokio::time::timeout(Duration::from_secs(2), body.frame())
                .await
                .expect("SSE frame timeout")
                .expect("SSE stream ended unexpectedly")
                .expect("SSE frame error");
            if let Ok(data) = frame.into_data() {
                collected.push_str(&String::from_utf8_lossy(&data));
            }
            if collected.contains("notifications/clusternas/alert")
                && collected.contains("notifications/resources/updated")
                && collected.contains(RESOURCE_STORAGE_DISKS)
            {
                break;
            }
        }

        assert!(collected.contains("notifications/clusternas/alert"));
        assert!(collected.contains("DISK_TEMP_WARNING"));
        assert!(collected.contains(RESOURCE_ALERTS_ACTIVE));
        assert!(collected.contains(RESOURCE_STORAGE_DISKS));

        // Dropping the SSE body decrements the active subscriber counter
        drop(body);
        assert_eq!(server.sse_subscriber_count(), 0);
    }
}
