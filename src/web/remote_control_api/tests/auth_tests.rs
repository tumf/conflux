//! Authentication, credential-transport, origin, and startup-safety tests.

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};

use crate::web::remote_control_api::auth::{normalize_origin, RemoteControlAuth};
use crate::web::WebConfig;

use super::{get, harness, send, status_and_json};

const TOKEN: &str = "s3cret-token";

// ── Bearer enforcement ───────────────────────────────────────────────────────

#[tokio::test]
async fn health_is_public_even_when_authentication_is_enforced() {
    let h = harness(Some(TOKEN), &[]);
    let (status, body) = status_and_json(send(&h.router, get("/api/v2/health", None)).await).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "ok");
    assert_eq!(body["api_version"], "v2");
}

#[tokio::test]
async fn every_other_v2_resource_requires_bearer_credentials() {
    let h = harness(Some(TOKEN), &[]);
    for path in [
        "/api/v2/capabilities",
        "/api/v2/instance",
        "/api/v2/state",
        "/api/v2/changes",
        "/api/v2/changes/c1",
        "/api/v2/logs",
        "/api/v2/commands/abc",
        "/api/v2/events",
        "/api/v2/ws",
    ] {
        let (status, body) = status_and_json(send(&h.router, get(path, None)).await).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{path} must be protected");
        assert_eq!(body["error_code"], "unauthorized", "{path}");
        assert!(
            !body["correlation_id"].as_str().unwrap_or("").is_empty(),
            "{path} error must carry a correlation ID"
        );
    }
}

#[tokio::test]
async fn a_wrong_token_is_refused() {
    let h = harness(Some(TOKEN), &[]);
    let (status, body) =
        status_and_json(send(&h.router, get("/api/v2/state", Some("wrong"))).await).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error_code"], "unauthorized");
}

#[tokio::test]
async fn loopback_deployments_may_run_without_a_token() {
    let h = harness(None, &[]);
    let (status, body) = status_and_json(send(&h.router, get("/api/v2/state", None)).await).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["state_revision"], 0);
}

// ── Credential transport ─────────────────────────────────────────────────────

#[tokio::test]
async fn websocket_query_token_is_rejected_and_creates_no_subscription() {
    let h = harness(Some(TOKEN), &[]);
    let (status, body) =
        status_and_json(send(&h.router, get(&format!("/api/v2/ws?token={TOKEN}"), None)).await)
            .await;

    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error_code"], "unauthorized");
    assert!(
        body["message"].as_str().unwrap().contains("query"),
        "the refusal must name the unsupported transport"
    );
}

#[tokio::test]
async fn websocket_subprotocol_token_is_rejected() {
    let h = harness(Some(TOKEN), &[]);
    let request = Request::builder()
        .method(Method::GET)
        .uri("/api/v2/ws")
        .header("host", "127.0.0.1:8080")
        .header("sec-websocket-protocol", format!("bearer.{TOKEN}"))
        .body(Body::empty())
        .unwrap();

    let (status, body) = status_and_json(send(&h.router, request).await).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(body["message"]
        .as_str()
        .unwrap()
        .contains("Sec-WebSocket-Protocol"));
}

#[tokio::test]
async fn query_credentials_are_refused_on_every_path_including_health() {
    let h = harness(Some(TOKEN), &[]);
    for path in ["/api/v2/health", "/api/v2/events", "/api/v2/state"] {
        let uri = format!("{path}?access_token={TOKEN}");
        let (status, _) = status_and_json(send(&h.router, get(&uri, Some(TOKEN))).await).await;
        assert_eq!(
            status,
            StatusCode::UNAUTHORIZED,
            "{path} must not teach clients to put tokens in URLs"
        );
    }
}

#[tokio::test]
async fn query_credentials_are_refused_on_the_contract_discovery_routes() {
    // These routes need no bearer token, which is exactly why they are the ones
    // most likely to be mounted outside the gate. The published contract says
    // credentials are rejected "on every path", so the token-free routes have to
    // refuse them too rather than serve the document with a token in the URL.
    let h = harness(Some(TOKEN), &[]);
    for path in [
        "/api/v2/openapi.yaml",
        "/api/v2/openapi.json",
        "/api/v2/docs",
        "/api/v2/docs/",
    ] {
        let uri = format!("{path}?access_token={TOKEN}");
        let (status, body) = status_and_json(send(&h.router, get(&uri, None)).await).await;
        assert_eq!(
            status,
            StatusCode::UNAUTHORIZED,
            "{path} must not teach clients to put tokens in URLs"
        );
        assert_eq!(body["error_code"], "unauthorized", "{path}");
        assert!(
            body["message"].as_str().unwrap_or("").contains("query"),
            "{path} must name the unsupported transport"
        );
    }
}

#[tokio::test]
async fn subprotocol_credentials_are_refused_on_the_contract_discovery_routes() {
    let h = harness(Some(TOKEN), &[]);
    for path in [
        "/api/v2/openapi.yaml",
        "/api/v2/openapi.json",
        "/api/v2/docs",
        "/api/v2/docs/",
    ] {
        let request = Request::builder()
            .method(Method::GET)
            .uri(path)
            .header("host", "127.0.0.1:8080")
            .header("sec-websocket-protocol", format!("bearer.{TOKEN}"))
            .body(Body::empty())
            .unwrap();
        let (status, body) = status_and_json(send(&h.router, request).await).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{path}");
        assert!(
            body["message"]
                .as_str()
                .unwrap_or("")
                .contains("Sec-WebSocket-Protocol"),
            "{path} must name the unsupported transport"
        );
    }
}

#[tokio::test]
async fn a_rejected_origin_cannot_read_the_contract_documents() {
    // Routing the contract routes through the gate means they inherit origin
    // policy as well, so a browser page on an unlisted origin cannot read them.
    let h = harness(Some(TOKEN), &[]);
    for path in [
        "/api/v2/openapi.yaml",
        "/api/v2/openapi.json",
        "/api/v2/docs",
    ] {
        let request = Request::builder()
            .method(Method::GET)
            .uri(path)
            .header("host", "127.0.0.1:8080")
            .header("origin", "https://evil.example")
            .body(Body::empty())
            .unwrap();
        let status = send(&h.router, request).await.status();
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}");
    }
}

#[tokio::test]
async fn the_contract_documents_stay_credential_free_behind_the_gate() {
    // The other half of the property: gating must not start demanding a token
    // for the routes that describe how to present one, nor for the Swagger UI's
    // own assets, which would leave the page unable to render.
    let h = harness(Some(TOKEN), &[]);
    for path in [
        "/api/v2/openapi.yaml",
        "/api/v2/openapi.json",
        "/api/v2/docs/",
        "/api/v2/docs/swagger-ui.css",
    ] {
        let status = send(&h.router, get(path, None)).await.status();
        assert_eq!(status, StatusCode::OK, "{path} must need no bearer token");
    }

    let status = send(&h.router, get("/api/v2/docs", None)).await.status();
    assert!(
        status.is_redirection(),
        "/api/v2/docs must still redirect to the UI, got {status}"
    );
}

#[tokio::test]
async fn ordinary_query_parameters_are_still_accepted() {
    let h = harness(Some(TOKEN), &[]);
    let response = send(
        &h.router,
        get("/api/v2/events?after_sequence=0", Some(TOKEN)),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
}

// ── Correlation IDs ──────────────────────────────────────────────────────────

#[tokio::test]
async fn a_valid_correlation_header_is_echoed_back() {
    let h = harness(None, &[]);
    let request = Request::builder()
        .method(Method::GET)
        .uri("/api/v2/state")
        .header("host", "127.0.0.1:8080")
        .header("x-correlation-id", "trace.A-1:b")
        .body(Body::empty())
        .unwrap();

    let response = send(&h.router, request).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers().get("x-correlation-id").unwrap(),
        "trace.A-1:b"
    );
}

#[tokio::test]
async fn an_invalid_correlation_header_fails_validation() {
    let h = harness(None, &[]);
    for bad in ["", &"x".repeat(65), "has space"] {
        let request = Request::builder()
            .method(Method::GET)
            .uri("/api/v2/state")
            .header("host", "127.0.0.1:8080")
            .header("x-correlation-id", bad)
            .body(Body::empty())
            .unwrap();
        let (status, body) = status_and_json(send(&h.router, request).await).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad:?}");
        assert_eq!(body["error_code"], "validation_failed");
    }
}

// ── Origin normalization ─────────────────────────────────────────────────────

#[test]
fn origins_normalize_scheme_host_and_default_port() {
    let http = normalize_origin("HTTP://Example.COM").unwrap();
    assert_eq!(http.scheme, "http");
    assert_eq!(http.host, "example.com");
    assert_eq!(http.port, 80);

    assert_eq!(normalize_origin("https://example.com").unwrap().port, 443);
    assert_eq!(
        normalize_origin("http://example.com:8080").unwrap().port,
        8080
    );
    assert_eq!(normalize_origin("http://[::1]:9000").unwrap().host, "::1");
    assert_eq!(normalize_origin("http://[::1]").unwrap().port, 80);
}

#[test]
fn wildcards_paths_and_unknown_schemes_are_not_origins() {
    for bad in [
        "*",
        "http://*.example.com",
        "https://*",
        "http://example.com/path",
        "http://example.com?q=1",
        "ftp://example.com",
        "example.com",
        "http://",
        "",
    ] {
        assert!(normalize_origin(bad).is_none(), "{bad:?} must be rejected");
    }
}

#[test]
fn an_invalid_configured_origin_is_a_policy_error_not_a_silent_drop() {
    let error = RemoteControlAuth::new(None, &["https://*.example.com".to_string()]).unwrap_err();
    assert!(error.contains("https://*.example.com"));
}

// ── CORS behavior ────────────────────────────────────────────────────────────

fn with_origin(uri: &str, origin: &str, token: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder()
        .method(Method::GET)
        .uri(uri)
        .header("host", "127.0.0.1:8080")
        .header("origin", origin);
    if let Some(token) = token {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    builder.body(Body::empty()).unwrap()
}

#[tokio::test]
async fn a_request_without_origin_is_allowed_and_gets_no_cors_grant() {
    let h = harness(None, &[]);
    let response = send(&h.router, get("/api/v2/state", None)).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(response
        .headers()
        .get("access-control-allow-origin")
        .is_none());
}

#[tokio::test]
async fn a_direct_same_origin_request_is_allowed() {
    let h = harness(None, &[]);
    let response = send(
        &h.router,
        with_origin("/api/v2/state", "http://127.0.0.1:8080", None),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response
            .headers()
            .get("access-control-allow-origin")
            .unwrap(),
        "http://127.0.0.1:8080"
    );
}

#[tokio::test]
async fn a_foreign_origin_is_denied() {
    let h = harness(None, &[]);
    let (status, body) = status_and_json(
        send(
            &h.router,
            with_origin("/api/v2/state", "https://evil.example", None),
        )
        .await,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error_code"], "forbidden");
}

#[tokio::test]
async fn an_exactly_configured_proxy_origin_is_allowed() {
    let h = harness(None, &["https://ops.example.com"]);
    let response = send(
        &h.router,
        with_origin("/api/v2/state", "https://ops.example.com", None),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response
            .headers()
            .get("access-control-allow-origin")
            .unwrap(),
        "https://ops.example.com"
    );
    assert_eq!(response.headers().get("vary").unwrap(), "Origin");
}

#[tokio::test]
async fn forwarded_headers_never_widen_the_allowed_origin_set() {
    let h = harness(None, &[]);
    let request = Request::builder()
        .method(Method::GET)
        .uri("/api/v2/state")
        .header("host", "127.0.0.1:8080")
        .header("origin", "https://ops.example.com")
        .header("x-forwarded-host", "ops.example.com")
        .header("x-forwarded-proto", "https")
        .header("forwarded", "host=ops.example.com;proto=https")
        .body(Body::empty())
        .unwrap();

    let (status, body) = status_and_json(send(&h.router, request).await).await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "an attacker-controllable header must not create a same-origin match"
    );
    assert_eq!(body["error_code"], "forbidden");
}

#[tokio::test]
async fn a_preflight_from_an_allowed_origin_is_answered_without_reaching_a_handler() {
    let h = harness(Some(TOKEN), &["https://ops.example.com"]);
    let request = Request::builder()
        .method(Method::OPTIONS)
        .uri("/api/v2/commands")
        .header("host", "127.0.0.1:8080")
        .header("origin", "https://ops.example.com")
        .body(Body::empty())
        .unwrap();

    let response = send(&h.router, request).await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert_eq!(
        response
            .headers()
            .get("access-control-allow-origin")
            .unwrap(),
        "https://ops.example.com"
    );
    assert!(response
        .headers()
        .get("access-control-allow-headers")
        .unwrap()
        .to_str()
        .unwrap()
        .contains("Authorization"));
    assert_eq!(h.executor.call_count(), 0);
}

// ── Startup safety ───────────────────────────────────────────────────────────

#[test]
fn non_loopback_binding_without_a_token_is_rejected_before_listening() {
    let config = WebConfig::enabled(9000, "0.0.0.0".to_string());
    let error = config.validate().unwrap_err();
    assert!(error.contains("0.0.0.0"));
    assert!(error.contains("--web-auth-token"));
}

#[test]
fn non_loopback_binding_with_a_token_is_accepted() {
    let config = WebConfig::enabled(9000, "0.0.0.0".to_string()).with_auth(
        Some(TOKEN.to_string()),
        None,
        Vec::new(),
    );
    assert!(config.validate().is_ok());
}

#[test]
fn loopback_binding_without_a_token_is_accepted() {
    for bind in ["127.0.0.1", "127.0.0.5", "::1", "[::1]", "localhost"] {
        let config = WebConfig::enabled(0, bind.to_string());
        assert!(config.is_loopback_bind(), "{bind} must count as loopback");
        assert!(config.validate().is_ok(), "{bind}");
    }
}

#[test]
fn non_loopback_addresses_are_recognized() {
    for bind in ["0.0.0.0", "192.168.1.10", "::", "10.0.0.1"] {
        let config = WebConfig::enabled(0, bind.to_string());
        assert!(
            !config.is_loopback_bind(),
            "{bind} must not count as loopback"
        );
    }
}

#[test]
fn token_and_token_env_are_mutually_exclusive() {
    let config = WebConfig::enabled(0, "127.0.0.1".to_string()).with_auth(
        Some("literal".to_string()),
        Some("CFLX_WEB_TOKEN".to_string()),
        Vec::new(),
    );
    let error = config.validate().unwrap_err();
    assert!(error.contains("mutually exclusive"));
}

#[test]
fn the_environment_form_resolves_the_token_and_fails_closed_when_unset() {
    let var = "CFLX_TEST_WEB_TOKEN_REMOTE_CONTROL";
    // SAFETY: single-threaded test process mutation of a uniquely named variable.
    unsafe { std::env::set_var(var, "from-env") };
    let config = WebConfig::enabled(9000, "0.0.0.0".to_string()).with_auth(
        None,
        Some(var.to_string()),
        Vec::new(),
    );
    assert_eq!(config.resolve_auth_token().as_deref(), Some("from-env"));
    assert!(config.validate().is_ok());

    unsafe { std::env::remove_var(var) };
    assert_eq!(
        config.resolve_auth_token(),
        None,
        "an unset variable must not silently fall back to another secret"
    );
    assert!(config.validate().is_err());
}

#[test]
fn an_empty_token_does_not_satisfy_the_non_loopback_requirement() {
    let config = WebConfig::enabled(9000, "0.0.0.0".to_string()).with_auth(
        Some(String::new()),
        None,
        Vec::new(),
    );
    assert!(config.validate().is_err());
}

#[test]
fn wildcard_and_malformed_allowed_origins_are_rejected_at_startup() {
    for origin in ["*", "http://*.example.com", "example.com", "http://a/b"] {
        let config = WebConfig::enabled(0, "127.0.0.1".to_string()).with_auth(
            None,
            None,
            vec![origin.to_string()],
        );
        let error = config.validate().unwrap_err();
        assert!(
            error.contains(origin),
            "{origin} must be named in the error"
        );
    }
}

#[test]
fn repeatable_exact_origins_are_accepted() {
    let config = WebConfig::enabled(0, "127.0.0.1".to_string()).with_auth(
        None,
        None,
        vec![
            "https://ops.example.com".to_string(),
            "http://localhost:5173".to_string(),
        ],
    );
    assert!(config.validate().is_ok());
    assert_eq!(config.allowed_origins.len(), 2);
}

// ── TCP Host allow-list (DNS rebinding) ──────────────────────────────────────

use crate::web::remote_control_api::ApiTransport;

const EVIL_HOST: &str = "evil.example:8080";

fn host_headers(host: Option<&str>) -> axum::http::HeaderMap {
    let mut headers = axum::http::HeaderMap::new();
    if let Some(host) = host {
        headers.insert("host", host.parse().unwrap());
    }
    headers
}

fn marked(router: &axum::Router, transport: ApiTransport) -> axum::Router {
    router.clone().layer(axum::Extension(transport))
}

fn request_with_host(method: Method, uri: &str, host: &str) -> axum::http::request::Builder {
    Request::builder()
        .method(method)
        .uri(uri)
        .header("host", host)
}

#[test]
fn tcp_host_check_accepts_ip_literals_localhost_and_allowed_origin_hosts() {
    let plain = RemoteControlAuth::new(None, &[]).unwrap();
    for host in [
        "127.0.0.1:8080",
        "[::1]:8080",
        "localhost",
        "LOCALHOST:9",
        "192.168.1.50:8080",
    ] {
        assert!(
            plain.check_host(&host_headers(Some(host)), "c").is_ok(),
            "{host} must be accepted"
        );
    }
    let proxied = RemoteControlAuth::new(None, &["https://ops.example.com".to_string()]).unwrap();
    assert!(proxied
        .check_host(&host_headers(Some("ops.example.com")), "c")
        .is_ok());
    assert!(proxied
        .check_host(&host_headers(Some("ops.example.com:1234")), "c")
        .is_ok());
}

#[test]
fn tcp_host_check_refuses_foreign_missing_and_malformed_hosts() {
    let plain = RemoteControlAuth::new(None, &[]).unwrap();
    for host in [
        Some("ops.example.com"),
        Some(EVIL_HOST),
        Some("localhost."),
        Some("localhost.evil.example"),
        Some(""),
        None,
    ] {
        let error = plain
            .check_host(&host_headers(host), "corr-1")
            .expect_err(&format!("{host:?} must be refused"));
        let (status, body) = (
            error.error_code.http_status(),
            serde_json::to_value(&error).expect("error serializes"),
        );
        assert_eq!(status, StatusCode::FORBIDDEN, "{host:?}");
        assert_eq!(body["error_code"], "forbidden", "{host:?}");
        assert_eq!(body["correlation_id"], "corr-1", "{host:?}");
    }
}

#[tokio::test]
async fn tcp_host_gate_refuses_rebinding_get_without_origin() {
    let h = harness(None, &[]);
    let tcp = marked(&h.router, ApiTransport::Tcp);
    let request = request_with_host(Method::GET, "/api/v2/state", EVIL_HOST)
        .body(Body::empty())
        .unwrap();
    let (status, body) = status_and_json(send(&tcp, request).await).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error_code"], "forbidden");
    assert!(!body["correlation_id"].as_str().unwrap_or("").is_empty());
}

#[tokio::test]
async fn tcp_host_gate_refuses_rebinding_post_with_matching_origin() {
    let h = harness(None, &[]);
    let tcp = marked(&h.router, ApiTransport::Tcp);
    let request = request_with_host(Method::POST, "/api/v2/commands", EVIL_HOST)
        .header("origin", "http://evil.example:8080")
        .header("content-type", "application/json")
        .body(Body::from(
            r#"{"type":"start","expected_revision":0,"idempotency_key":"k1"}"#,
        ))
        .unwrap();
    let response = send(&tcp, request).await;
    assert!(response
        .headers()
        .get("access-control-allow-origin")
        .is_none());
    let (status, body) = status_and_json(response).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error_code"], "forbidden");
    assert_eq!(
        h.executor.call_count(),
        0,
        "no command may reach the executor"
    );
}

#[tokio::test]
async fn tcp_host_gate_refuses_stream_upgrades_preflight_and_health() {
    let h = harness(None, &[]);
    let tcp = marked(&h.router, ApiTransport::Tcp);
    let requests = [
        request_with_host(Method::GET, "/api/v2/events", EVIL_HOST)
            .body(Body::empty())
            .unwrap(),
        request_with_host(Method::GET, "/api/v2/ws", EVIL_HOST)
            .header("connection", "upgrade")
            .header("upgrade", "websocket")
            .header("sec-websocket-version", "13")
            .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
            .body(Body::empty())
            .unwrap(),
        request_with_host(Method::OPTIONS, "/api/v2/commands", EVIL_HOST)
            .header("origin", "http://evil.example:8080")
            .body(Body::empty())
            .unwrap(),
        request_with_host(Method::GET, "/api/v2/health", EVIL_HOST)
            .body(Body::empty())
            .unwrap(),
    ];
    for request in requests {
        let label = format!("{} {}", request.method(), request.uri());
        let (status, body) = status_and_json(send(&tcp, request).await).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{label}");
        assert_eq!(body["error_code"], "forbidden", "{label}");
    }
    assert_eq!(h.executor.call_count(), 0);
}

#[tokio::test]
async fn tcp_host_gate_refuses_before_credentials() {
    let h = harness(Some(TOKEN), &[]);
    let tcp = marked(&h.router, ApiTransport::Tcp);
    for token in [Some(TOKEN), None] {
        let mut builder = request_with_host(Method::GET, "/api/v2/state", EVIL_HOST);
        if let Some(token) = token {
            builder = builder.header("authorization", format!("Bearer {token}"));
        }
        let (status, body) =
            status_and_json(send(&tcp, builder.body(Body::empty()).unwrap()).await).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "token={token:?}");
        assert_eq!(body["error_code"], "forbidden", "token={token:?}");
    }
}

#[tokio::test]
async fn tcp_host_gate_serves_loopback_lan_ip_and_allowed_origin_hosts() {
    let h = harness(None, &["https://ops.example.com"]);
    let tcp = marked(&h.router, ApiTransport::Tcp);
    for host in [
        "127.0.0.1:8080",
        "[::1]:8080",
        "localhost:8080",
        "192.168.1.50:8080",
        "ops.example.com",
    ] {
        let request = request_with_host(Method::GET, "/api/v2/state", host)
            .body(Body::empty())
            .unwrap();
        assert_eq!(send(&tcp, request).await.status(), StatusCode::OK, "{host}");
    }
}

#[tokio::test]
async fn unix_and_unmarked_routers_ignore_host() {
    let h = harness(None, &[]);
    for router in [marked(&h.router, ApiTransport::Unix), h.router.clone()] {
        let request = request_with_host(Method::GET, "/api/v2/state", EVIL_HOST)
            .body(Body::empty())
            .unwrap();
        assert_eq!(send(&router, request).await.status(), StatusCode::OK);
    }
}
