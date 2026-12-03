//! Event transport tests: fetch-streamed SSE and non-browser WebSocket.

use std::sync::Arc;
use std::time::Duration;

use axum::http::StatusCode;
use futures_util::{FutureExt, StreamExt};
use serde_json::json;
use tokio_tungstenite::tungstenite;

use crate::events::LogEntry;
use crate::web::remote_control_api::auth::RemoteControlAuth;
use crate::web::remote_control_api::dto::{EventCategory, EventEnvelope, MAX_EVENTS};
use crate::web::remote_control_api::projection::{Projection, EVENT_CHANNEL_CAPACITY};
use crate::web::remote_control_api::stream::{event_stream, StreamParams};
use crate::web::remote_control_api::{router, RemoteControlState};

use super::{get, harness, send, snapshot_with, status_and_json, RecordingExecutor};

const TOKEN: &str = "stream-token";

/// Read an SSE body until `expected` frames have arrived (or the read times out).
///
/// This is exactly what a browser doing `fetch()` + response streaming reads:
/// the same bytes, without `EventSource`, which cannot attach a bearer token.
/// The stream stays open for live events, so the read is bounded by a frame
/// count rather than by end-of-body.
async fn read_sse_frames(
    response: axum::http::Response<axum::body::Body>,
    expected: usize,
) -> String {
    let mut body = response.into_body().into_data_stream();
    let mut text = String::new();
    while text.matches("data: ").count() < expected {
        match tokio::time::timeout(Duration::from_millis(500), body.next()).await {
            Ok(Some(Ok(chunk))) => text.push_str(&String::from_utf8_lossy(&chunk)),
            _ => break,
        }
    }
    text
}

#[tokio::test]
async fn authenticated_fetch_streamed_sse_replays_retained_events_in_order() {
    let h = harness(Some(TOKEN), &[]);
    for i in 0..3u32 {
        h.projection.apply_state(
            "progress_updated",
            Some("c1".to_string()),
            json!({ "i": i }),
            snapshot_with("c1", &format!("s{i}")),
        );
    }

    let response = send(
        &h.router,
        get("/api/v2/events?after_sequence=0", Some(TOKEN)),
    )
    .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers().get("content-type").unwrap(),
        "text/event-stream"
    );

    let text = read_sse_frames(response, 3).await;
    let sequences: Vec<u64> = text
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .filter_map(|json| serde_json::from_str::<EventEnvelope>(json).ok())
        .map(|event| event.event_sequence)
        .collect();
    assert_eq!(sequences, vec![1, 2, 3], "replay must be ordered");
    assert!(text.contains("event: progress_updated"));
    assert!(text.contains("id: 1"));
}

#[tokio::test]
async fn sse_signals_a_replay_gap_for_a_cursor_older_than_the_ring() {
    let h = harness(None, &[]);
    for i in 0..(crate::web::remote_control_api::dto::MAX_EVENTS + 5) {
        h.projection.apply_log(LogEntry::info(format!("l{i}")));
    }

    let response = send(&h.router, get("/api/v2/events?after_sequence=1", None)).await;
    let text = read_sse_frames(response, 1).await;

    assert!(text.contains("event: replay_gap"), "got: {text}");
    assert!(
        text.contains("GET /api/v2/state"),
        "the gap must tell the client how to recover"
    );
}

#[tokio::test]
async fn sse_signals_a_gap_when_the_cursor_belongs_to_another_incarnation() {
    let h = harness(None, &[]);
    h.projection
        .apply_state("a", None, json!({}), snapshot_with("c1", "queued"));

    let response = send(
        &h.router,
        get(
            "/api/v2/events?after_sequence=1&instance_id=00000000000000000000000000000000",
            None,
        ),
    )
    .await;
    let text = read_sse_frames(response, 1).await;
    assert!(text.contains("event: replay_gap"), "got: {text}");
}

#[tokio::test]
async fn sse_delivers_live_events_after_the_replay_burst() {
    let h = harness(None, &[]);
    h.projection
        .apply_state("first", None, json!({}), snapshot_with("c1", "queued"));

    let response = send(&h.router, get("/api/v2/events?after_sequence=0", None)).await;
    let projection = h.projection.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(20)).await;
        projection.apply_state("second", None, json!({}), snapshot_with("c1", "applying"));
    });

    let mut body = response.into_body().into_data_stream();
    let mut text = String::new();
    while let Ok(Some(Ok(chunk))) =
        tokio::time::timeout(Duration::from_millis(500), body.next()).await
    {
        text.push_str(&String::from_utf8_lossy(&chunk));
        if text.contains("event: second") {
            break;
        }
    }
    assert!(text.contains("event: first"), "got: {text}");
    assert!(text.contains("event: second"), "got: {text}");
}

// ── WebSocket ────────────────────────────────────────────────────────────────

/// Serve a v2 router on an ephemeral loopback port for real handshake tests.
async fn serve(token: Option<&str>) -> (String, Arc<Projection>) {
    let projection = Arc::new(Projection::new());
    let auth = RemoteControlAuth::new(token.map(str::to_string), &[]).unwrap();
    let app = router(RemoteControlState::new(
        projection.clone(),
        Arc::new(auth),
        RecordingExecutor::new(),
    ));

    (serve_router(app).await, projection)
}

/// Serve one router on an ephemeral loopback port.
async fn serve_router(app: axum::Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("{addr}")
}

#[tokio::test]
async fn an_authorized_header_upgrade_receives_ordered_replay_and_live_events() {
    let (addr, projection) = serve(Some(TOKEN)).await;
    projection.apply_state("first", None, json!({}), snapshot_with("c1", "queued"));

    let request = tungstenite::handshake::client::Request::builder()
        .uri(format!("ws://{addr}/api/v2/ws?after_sequence=0"))
        .header("host", addr.clone())
        .header("connection", "Upgrade")
        .header("upgrade", "websocket")
        .header("sec-websocket-version", "13")
        .header(
            "sec-websocket-key",
            tungstenite::handshake::client::generate_key(),
        )
        .header("authorization", format!("Bearer {TOKEN}"))
        .body(())
        .unwrap();

    let (mut socket, _) = tokio_tungstenite::connect_async(request)
        .await
        .expect("an Authorization-header upgrade must be accepted");

    let first = socket.next().await.unwrap().unwrap();
    let event: EventEnvelope = serde_json::from_str(first.to_text().unwrap()).unwrap();
    assert_eq!(event.event_sequence, 1);
    assert_eq!(event.event_type, "first");
    assert_eq!(event.instance_id, projection.instance_id());

    projection.apply_state("second", None, json!({}), snapshot_with("c1", "applying"));
    let second = socket.next().await.unwrap().unwrap();
    let event: EventEnvelope = serde_json::from_str(second.to_text().unwrap()).unwrap();
    assert_eq!(event.event_sequence, 2);
    assert_eq!(event.event_type, "second");

    socket.close(None).await.unwrap();
}

#[tokio::test]
async fn an_upgrade_without_credentials_is_refused() {
    let (addr, _) = serve(Some(TOKEN)).await;
    let result = tokio_tungstenite::connect_async(format!("ws://{addr}/api/v2/ws")).await;
    let error = result.expect_err("an unauthenticated upgrade must fail");
    assert!(
        format!("{error}").contains("401"),
        "expected an unauthorized handshake, got: {error}"
    );
}

#[tokio::test]
async fn a_query_token_upgrade_is_refused_over_a_real_handshake() {
    let (addr, _) = serve(Some(TOKEN)).await;
    let result =
        tokio_tungstenite::connect_async(format!("ws://{addr}/api/v2/ws?token={TOKEN}")).await;
    let error = result.expect_err("a query-string token must never authenticate");
    assert!(format!("{error}").contains("401"), "got: {error}");
}

#[tokio::test]
async fn a_subprotocol_token_upgrade_is_refused_over_a_real_handshake() {
    let (addr, _) = serve(Some(TOKEN)).await;
    let request = tungstenite::handshake::client::Request::builder()
        .uri(format!("ws://{addr}/api/v2/ws"))
        .header("host", addr.clone())
        .header("connection", "Upgrade")
        .header("upgrade", "websocket")
        .header("sec-websocket-version", "13")
        .header(
            "sec-websocket-key",
            tungstenite::handshake::client::generate_key(),
        )
        .header("sec-websocket-protocol", format!("bearer.{TOKEN}"))
        .body(())
        .unwrap();

    let error = tokio_tungstenite::connect_async(request)
        .await
        .expect_err("a subprotocol token must never authenticate");
    assert!(format!("{error}").contains("401"), "got: {error}");
}

#[tokio::test]
async fn a_disconnecting_client_does_not_disturb_the_projection() {
    let (addr, projection) = serve(None).await;
    projection.apply_state("first", None, json!({}), snapshot_with("c1", "queued"));

    let (mut socket, _) =
        tokio_tungstenite::connect_async(format!("ws://{addr}/api/v2/ws?after_sequence=0"))
            .await
            .unwrap();
    let _ = socket.next().await.unwrap().unwrap();
    socket.close(None).await.unwrap();
    drop(socket);

    projection.apply_state("second", None, json!({}), snapshot_with("c1", "applying"));
    let (_, revision, sequence) = projection.snapshot();
    assert_eq!(revision, 2);
    assert_eq!(sequence, 2);
}

// ── Listener shutdown ────────────────────────────────────────────────────────

/// A request admitted just before listener shutdown builds its SSE body late:
/// when the signal is already set at the first poll, the whole body —
/// retained replay included — ends on that poll, with no second notification.
#[tokio::test]
async fn sse_shutdown_precancelled() {
    for retained in [true, false] {
        let projection = Arc::new(Projection::new());
        if retained {
            for i in 0..3u32 {
                projection.apply_state(
                    "progress_updated",
                    Some("c1".to_string()),
                    json!({ "i": i }),
                    snapshot_with("c1", &format!("s{i}")),
                );
            }
        }
        let shutdown = tokio_util::sync::CancellationToken::new();
        let app = router(
            RemoteControlState::new(
                projection.clone(),
                Arc::new(RemoteControlAuth::new(None, &[]).unwrap()),
                RecordingExecutor::new(),
            )
            .with_shutdown(shutdown.clone()),
        );
        shutdown.cancel();

        let response = send(&app, get("/api/v2/events?after_sequence=0", None)).await;
        assert_eq!(response.status(), StatusCode::OK);
        let mut body = response.into_body().into_data_stream();
        let first = body.next().now_or_never();
        assert!(
            matches!(first, Some(None)),
            "retained={retained}: the first poll must be end-of-body, got {first:?}"
        );
    }
}

// ── Terminal live gap ────────────────────────────────────────────────────────

/// Hang safeguard only. Reaching it fails the test; it never stands in for EOF.
const HANG: Duration = Duration::from_secs(30);

/// Publish `count` events without yielding, so no subscriber task can drain them.
fn publish(projection: &Projection, count: usize) {
    for i in 0..count {
        projection.apply_log(LogEntry::info(format!("burst {i}")));
    }
}

/// Overrun a subscriber that has drained everything published so far.
fn overrun(projection: &Projection) {
    publish(projection, EVENT_CHANNEL_CAPACITY + 1);
}

fn cursor(after_sequence: u64, instance_id: Option<&str>) -> StreamParams {
    StreamParams {
        after_sequence: Some(after_sequence),
        instance_id: instance_id.map(str::to_string),
    }
}

/// The wire fields of the live gap, with `current` as the sequence it carries.
fn assert_live_gap(gap: &EventEnvelope, projection: &Projection, current: u64) {
    assert_eq!(gap.category, EventCategory::Gap);
    assert_eq!(gap.event_type, "replay_gap");
    assert_eq!(gap.instance_id, projection.instance_id());
    assert_eq!(gap.event_sequence, current);
    assert_eq!(gap.state_revision, projection.revision());
    assert_eq!(gap.change_id, None);
    assert_eq!(
        gap.payload,
        json!({
            "requested_after": 0,
            "oldest_retained": 1,
            "recover_with": "GET /api/v2/state",
        })
    );
}

/// Initial cursors that cannot be replayed, against a ring that has overflowed.
fn unusable_cursors() -> [(&'static str, String); 3] {
    [
        ("old", "after_sequence=1".to_string()),
        ("future", format!("after_sequence={}", MAX_EVENTS * 10)),
        (
            "wrong instance",
            format!("after_sequence={MAX_EVENTS}&instance_id={}", "0".repeat(32)),
        ),
    ]
}

/// One persistent SSE reader: unlike [`read_sse_frames`] it keeps the body open
/// across reads and reports true end-of-body separately from a hang.
struct SseReader {
    body: axum::body::BodyDataStream,
    buffer: String,
}

impl SseReader {
    async fn open(router: &axum::Router, query: &str) -> Self {
        let response = send(router, get(&format!("/api/v2/events?{query}"), Some(TOKEN))).await;
        assert_eq!(response.status(), StatusCode::OK);
        Self {
            body: response.into_body().into_data_stream(),
            buffer: String::new(),
        }
    }

    /// The next envelope, or `None` at real end-of-body.
    async fn next(&mut self) -> Option<EventEnvelope> {
        loop {
            while let Some(end) = self.buffer.find("\n\n") {
                let frame: String = self.buffer.drain(..end + 2).collect();
                let data = frame.lines().find_map(|line| line.strip_prefix("data: "));
                if let Some(data) = data {
                    return Some(serde_json::from_str(data).expect("an envelope"));
                }
            }
            match tokio::time::timeout(HANG, self.body.next())
                .await
                .expect("the SSE body neither produced data nor ended")
            {
                Some(chunk) => self
                    .buffer
                    .push_str(&String::from_utf8_lossy(&chunk.expect("a readable body"))),
                None => {
                    assert_eq!(self.buffer, "", "the body ended inside a frame");
                    return None;
                }
            }
        }
    }

    /// Whether the body is open with nothing deliverable right now.
    fn is_idle(&mut self) -> bool {
        self.buffer.is_empty() && self.body.next().now_or_never().is_none()
    }
}

type WsClient =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn open_ws(addr: &str, query: &str) -> WsClient {
    let request = tungstenite::handshake::client::Request::builder()
        .uri(format!("ws://{addr}/api/v2/ws?{query}"))
        .header("host", addr)
        .header("connection", "Upgrade")
        .header("upgrade", "websocket")
        .header("sec-websocket-version", "13")
        .header(
            "sec-websocket-key",
            tungstenite::handshake::client::generate_key(),
        )
        .header("authorization", format!("Bearer {TOKEN}"))
        .body(())
        .unwrap();
    tokio_tungstenite::connect_async(request).await.unwrap().0
}

/// The next envelope, or `None` once the session is over.
///
/// A Close frame, EOF, and a peer disconnect all count as the end — the contract
/// promises no close handshake. A hang does not.
async fn next_ws(socket: &mut WsClient) -> Option<EventEnvelope> {
    loop {
        match tokio::time::timeout(HANG, socket.next())
            .await
            .expect("the WebSocket session neither produced data nor ended")
        {
            Some(Ok(tungstenite::Message::Text(text))) => {
                return Some(serde_json::from_str(&text).expect("an envelope"));
            }
            Some(Ok(tungstenite::Message::Ping(_) | tungstenite::Message::Pong(_))) => {}
            Some(Ok(tungstenite::Message::Close(_))) | Some(Err(_)) | None => return None,
            Some(Ok(other)) => panic!("unexpected application frame: {other:?}"),
        }
    }
}

/// What a reference client does with a gap: read the snapshot and adopt its cursor.
async fn resnapshot(router: &axum::Router) -> (u64, String) {
    let (status, state) =
        status_and_json(send(router, get("/api/v2/state", Some(TOKEN))).await).await;
    assert_eq!(status, StatusCode::OK);
    let sequence = state["event_sequence"].as_u64().unwrap();
    let instance_id = state["instance_id"].as_str().unwrap();
    (
        sequence,
        format!("after_sequence={sequence}&instance_id={instance_id}"),
    )
}

#[test]
fn a_live_overrun_yields_one_gap_and_then_ends_the_generator() {
    // Ending must not depend on a publication, and must not be undone by one.
    for publish_after_gap in [false, true] {
        let projection = Arc::new(Projection::new());
        publish(&projection, 1);
        let mut events = Box::pin(event_stream(projection.clone(), cursor(0, None)));
        let first = events.next().now_or_never().flatten().unwrap();
        assert_eq!(first.event_sequence, 1);

        overrun(&projection);
        let gap = events.next().now_or_never().flatten().unwrap();
        assert_live_gap(&gap, &projection, 2 + EVENT_CHANNEL_CAPACITY as u64);

        if publish_after_gap {
            publish(&projection, 1);
        }
        assert!(
            matches!(events.next().now_or_never(), Some(None)),
            "publish_after_gap={publish_after_gap}: the poll after the gap must be end-of-stream"
        );
    }
}

#[test]
fn a_full_but_not_overrun_live_buffer_is_delivered_in_order_and_stays_open() {
    let projection = Arc::new(Projection::new());
    publish(&projection, 1);
    let mut events = Box::pin(event_stream(projection.clone(), cursor(0, None)));
    publish(&projection, EVENT_CHANNEL_CAPACITY);

    for expected in 1..=1 + EVENT_CHANNEL_CAPACITY as u64 {
        let event = events.next().now_or_never().flatten().unwrap();
        assert_eq!(event.category, EventCategory::Log);
        assert_eq!(event.event_sequence, expected);
    }
    assert!(events.next().now_or_never().is_none(), "the stream is open");
}

#[test]
fn an_overrun_while_the_replay_burst_is_being_read_still_ends_with_one_gap() {
    let projection = Arc::new(Projection::new());
    publish(&projection, 3);
    let mut events = Box::pin(event_stream(projection.clone(), cursor(0, None)));
    overrun(&projection);

    for expected in 1..=3 {
        let event = events.next().now_or_never().flatten().unwrap();
        assert_eq!(event.event_sequence, expected);
    }
    let gap = events.next().now_or_never().flatten().unwrap();
    assert_live_gap(&gap, &projection, 4 + EVENT_CHANNEL_CAPACITY as u64);
    assert!(matches!(events.next().now_or_never(), Some(None)));
}

#[tokio::test]
async fn an_sse_overrun_ends_the_body_after_the_gap_and_recovers_from_the_snapshot() {
    let h = harness(Some(TOKEN), &[]);
    publish(&h.projection, 1);
    let mut reader = SseReader::open(&h.router, "after_sequence=0").await;
    assert_eq!(reader.next().await.unwrap().event_sequence, 1);

    overrun(&h.projection);
    let gap = reader.next().await.expect("the gap precedes end-of-body");
    assert_live_gap(&gap, &h.projection, 2 + EVENT_CHANNEL_CAPACITY as u64);
    assert_eq!(reader.next().await, None, "the gap is the final event");

    // One event lands between the snapshot and the reconnect, one after it.
    let (sequence, query) = resnapshot(&h.router).await;
    publish(&h.projection, 1);
    let mut reader = SseReader::open(&h.router, &query).await;
    publish(&h.projection, 1);
    for expected in [sequence + 1, sequence + 2] {
        let event = reader.next().await.unwrap();
        assert_eq!(event.category, EventCategory::Log);
        assert_eq!(event.event_sequence, expected);
    }
    assert!(
        reader.is_idle(),
        "nothing is duplicated and the body is open"
    );
}

#[tokio::test]
async fn a_websocket_overrun_ends_the_session_after_the_gap_and_recovers_from_the_snapshot() {
    let h = harness(Some(TOKEN), &[]);
    let addr = serve_router(h.router.clone()).await;
    publish(&h.projection, 1);
    let mut socket = open_ws(&addr, "after_sequence=0").await;
    // Reading a retained event proves the server side has subscribed.
    assert_eq!(next_ws(&mut socket).await.unwrap().event_sequence, 1);

    // This runtime is current-thread, so the server task cannot run meanwhile.
    overrun(&h.projection);
    let gap = next_ws(&mut socket)
        .await
        .expect("the gap precedes the end");
    assert_live_gap(&gap, &h.projection, 2 + EVENT_CHANNEL_CAPACITY as u64);
    assert_eq!(
        next_ws(&mut socket).await,
        None,
        "the gap is the last frame"
    );

    let (sequence, query) = resnapshot(&h.router).await;
    publish(&h.projection, 1);
    let mut socket = open_ws(&addr, &query).await;
    let replayed = next_ws(&mut socket).await.unwrap();
    assert_eq!(replayed.event_sequence, sequence + 1);
    publish(&h.projection, 2);
    for expected in [sequence + 2, sequence + 3] {
        let event = next_ws(&mut socket).await.unwrap();
        assert_eq!(event.category, EventCategory::Log);
        assert_eq!(event.event_sequence, expected);
    }
    socket.close(None).await.unwrap();
}

#[tokio::test]
async fn an_unusable_initial_cursor_signals_a_gap_and_stays_live_over_sse() {
    for (case, query) in unusable_cursors() {
        let h = harness(Some(TOKEN), &[]);
        publish(&h.projection, MAX_EVENTS + 5);
        let mut reader = SseReader::open(&h.router, &query).await;

        let gap = reader.next().await.unwrap();
        assert_eq!(gap.event_type, "replay_gap", "{case}");
        assert!(
            reader.is_idle(),
            "{case}: the body stays open after the gap"
        );

        publish(&h.projection, 1);
        let live = reader.next().await.unwrap();
        assert_eq!(live.category, EventCategory::Log, "{case}");
        assert_eq!(live.event_sequence, gap.event_sequence + 1, "{case}");
    }
}

#[tokio::test]
async fn an_unusable_initial_cursor_signals_a_gap_and_stays_live_over_websocket() {
    for (case, query) in unusable_cursors() {
        let h = harness(Some(TOKEN), &[]);
        let addr = serve_router(h.router.clone()).await;
        publish(&h.projection, MAX_EVENTS + 5);
        let mut socket = open_ws(&addr, &query).await;

        let gap = next_ws(&mut socket).await.unwrap();
        assert_eq!(gap.event_type, "replay_gap", "{case}");

        publish(&h.projection, 1);
        let live = next_ws(&mut socket).await.unwrap();
        assert_eq!(live.category, EventCategory::Log, "{case}");
        assert_eq!(live.event_sequence, gap.event_sequence + 1, "{case}");
        socket.close(None).await.unwrap();
    }
}
