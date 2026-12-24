//! WebSocket live stream over a real TCP server, and browser push delivery.

mod common;

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use api::{LiveMessage, VapidConfig};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::{Options, TestApp, t};
use futures_util::StreamExt;
use serde_json::{Value, json};
use store::{EventType, NewEvent};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

async fn serve(app: &TestApp) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let router = app.router.clone();
    tokio::spawn(async move {
        axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });
    addr
}

type Ws =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn connect(
    addr: SocketAddr,
    cookie: Option<&str>,
) -> Result<Ws, tokio_tungstenite::tungstenite::Error> {
    let mut req = format!("ws://{addr}/api/ws").into_client_request().unwrap();
    if let Some(c) = cookie {
        req.headers_mut().insert("cookie", c.parse().unwrap());
    }
    tokio_tungstenite::connect_async(req)
        .await
        .map(|(ws, _)| ws)
}

async fn next_json(ws: &mut Ws) -> Value {
    loop {
        let msg = tokio::time::timeout(Duration::from_secs(5), ws.next())
            .await
            .expect("message in time")
            .expect("stream open")
            .expect("valid frame");
        match msg {
            Message::Text(text) => return serde_json::from_str(&text).unwrap(),
            Message::Ping(_) | Message::Pong(_) => continue,
            other => panic!("unexpected frame {other:?}"),
        }
    }
}

async fn stored_event(app: &TestApp, dev: i64, kind: EventType) -> store::Event {
    app.store()
        .insert_event(&NewEvent {
            device_id: dev,
            time: t(0),
            event_type: kind,
            lat: Some(-16.5),
            lon: Some(-68.15),
            details: json!({}),
            dedup_key: None,
        })
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn websocket_requires_a_session_and_forwards_live_messages() {
    let app = TestApp::new().await;
    let cookie = app.viewer().await;
    let op = app.operator().await;
    let dev = app.device("860000000000001").await;
    let addr = serve(&app).await;

    match connect(addr, None).await {
        Err(tokio_tungstenite::tungstenite::Error::Http(res)) => {
            assert_eq!(res.status(), StatusCode::UNAUTHORIZED)
        }
        other => panic!("expected 401, got {:?}", other.map(|_| ())),
    }

    let mut ws = connect(addr, Some(&cookie)).await.expect("upgrade");
    // Wait until the socket task subscribed.
    for _ in 0..100 {
        if app.state.live.receiver_count() > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let event = stored_event(&app, dev, EventType::Sos).await;
    app.state.live.publish(LiveMessage::Event(event.clone()));
    let msg = next_json(&mut ws).await;
    assert_eq!(msg["type"], "event");
    assert_eq!(msg["data"], serde_json::to_value(&event).unwrap());

    // A command created through the API reaches the viewer with the password masked.
    app.gateway
        .online
        .lock()
        .unwrap()
        .insert("860000000000001".to_owned());
    let res = app
        .post(
            &format!("/api/devices/{dev}/commands"),
            &op,
            json!({"type": "engine_restore", "params": {"confirm": true}}),
        )
        .await;
    assert_eq!(res.status, StatusCode::ACCEPTED);
    let msg = next_json(&mut ws).await;
    assert_eq!(msg["type"], "command");
    assert_eq!(msg["data"]["text"], "HFYD,******#");

    app.state.live.publish(LiveMessage::Device(api::DeviceLive {
        device_id: dev,
        online: true,
        last_seen_at: Some(t(5)),
    }));
    assert_eq!(
        next_json(&mut ws).await,
        json!({"type": "device", "data": {"device_id": dev, "online": true, "last_seen_at": "2026-12-01T12:00:05Z"}})
    );

    // Server shutdown closes the socket cleanly.
    app.state.live.shutdown();
    let closing = tokio::time::timeout(Duration::from_secs(5), ws.next())
        .await
        .expect("close in time");
    match closing {
        Some(Ok(Message::Close(Some(frame)))) => assert_eq!(u16::from(frame.code), 1001),
        other => panic!("expected a close frame, got {other:?}"),
    }
    ws.close(None).await.ok();
}

#[tokio::test(flavor = "current_thread")]
async fn a_lagging_socket_gets_a_resync_message() {
    let app = TestApp::with(Options {
        live_capacity: 4,
        ..Options::default()
    })
    .await;
    let cookie = app.viewer().await;
    let dev = app.device("860000000000001").await;
    let event = stored_event(&app, dev, EventType::Vibration).await;
    let addr = serve(&app).await;
    let mut ws = connect(addr, Some(&cookie)).await.expect("upgrade");
    for _ in 0..100 {
        if app.state.live.receiver_count() > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    // Publish more than the buffer holds without yielding to the socket task.
    for _ in 0..20 {
        app.state.live.publish(LiveMessage::Event(event.clone()));
    }
    assert_eq!(next_json(&mut ws).await, json!({"type": "resync"}));
    // The stream continues with the buffered messages.
    assert_eq!(next_json(&mut ws).await["type"], "event");
}

// ------------------------------------------------------------------ push

#[derive(Default)]
struct PushService {
    requests: Mutex<Vec<(String, HeaderMap, usize)>>,
}

async fn push_endpoint(
    State(service): State<Arc<PushService>>,
    Path(name): Path<String>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> StatusCode {
    service
        .requests
        .lock()
        .unwrap()
        .push((name.clone(), headers, body.len()));
    match name.as_str() {
        "gone" => StatusCode::GONE,
        "missing" => StatusCode::NOT_FOUND,
        _ => StatusCode::CREATED,
    }
}

fn p256_keypair() -> (Vec<u8>, Vec<u8>) {
    use openssl::bn::BigNumContext;
    use openssl::ec::{EcGroup, EcKey, PointConversionForm};
    use openssl::nid::Nid;
    let group = EcGroup::from_curve_name(Nid::X9_62_PRIME256V1).unwrap();
    let key = EcKey::generate(&group).unwrap();
    let mut ctx = BigNumContext::new().unwrap();
    let public = key
        .public_key()
        .to_bytes(&group, PointConversionForm::UNCOMPRESSED, &mut ctx)
        .unwrap();
    let private = key.private_key().to_vec_padded(32).unwrap();
    (private, public)
}

#[tokio::test]
async fn push_is_disabled_without_vapid_keys() {
    let app = TestApp::new().await;
    let cookie = app.viewer().await;
    app.get("/api/push/vapid-public-key", &cookie)
        .await
        .assert_error(StatusCode::NOT_FOUND, "not_found");
    app.post(
        "/api/push/subscribe",
        &cookie,
        json!({"endpoint": "https://push.example/x", "keys": {"p256dh": "a", "auth": "b"}}),
    )
    .await
    .assert_error(StatusCode::NOT_FOUND, "not_found");
    assert!(
        app.store()
            .list_push_subscriptions()
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn push_notifies_subscriptions_and_drops_dead_ones() {
    let (private, public) = p256_keypair();
    let vapid = VapidConfig {
        public_key: URL_SAFE_NO_PAD.encode(&public),
        private_key: URL_SAFE_NO_PAD.encode(&private),
        subject: "mailto:admin@example.test".into(),
    };
    let app = TestApp::with(Options {
        push: Some(vapid.clone()),
        ..Options::default()
    })
    .await;
    let cookie = app.viewer().await;
    let dev = app.device("860000000000001").await;

    let key = app.get("/api/push/vapid-public-key", &cookie).await;
    assert_eq!(key.json(), json!({"key": vapid.public_key}));

    // A local push service.
    let service = Arc::new(PushService::default());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let push_addr = listener.local_addr().unwrap();
    let push_router = axum::Router::new()
        .route("/push/{name}", post(push_endpoint))
        .with_state(service.clone());
    tokio::spawn(async move { axum::serve(listener, push_router).await.unwrap() });

    let (_, browser_public) = p256_keypair();
    let p256dh = URL_SAFE_NO_PAD.encode(browser_public);
    let auth = URL_SAFE_NO_PAD.encode([7u8; 16]);
    // Through the API (https only) ...
    app.post(
        "/api/push/subscribe",
        &cookie,
        json!({"endpoint": "http://insecure.example/x", "keys": {"p256dh": p256dh, "auth": auth}}),
    )
    .await
    .assert_validation("endpoint");
    app.post(
        "/api/push/subscribe",
        &cookie,
        json!({"endpoint": "https://push.example/sub", "keys": {"p256dh": "short", "auth": auth}}),
    )
    .await
    .assert_validation("keys.p256dh");
    let res = app
        .post(
            "/api/push/subscribe",
            &cookie,
            json!({"endpoint": "https://push.example/sub", "keys": {"p256dh": p256dh, "auth": auth}}),
        )
        .await;
    assert_eq!(res.status, StatusCode::NO_CONTENT, "{}", res.text());
    assert_eq!(
        app.store().list_push_subscriptions().await.unwrap().len(),
        1
    );
    // Unsubscribe removes it (and is idempotent).
    for _ in 0..2 {
        let res = app
            .call(
                axum::http::Method::DELETE,
                "/api/push/subscribe",
                Some(&cookie),
                Some(json!({"endpoint": "https://push.example/sub"})),
            )
            .await;
        assert_eq!(res.status, StatusCode::NO_CONTENT);
    }
    assert!(
        app.store()
            .list_push_subscriptions()
            .await
            .unwrap()
            .is_empty()
    );
    // Delivery runs against the local service (plain http) directly.
    let user = app.store().list_users().await.unwrap()[0].id;
    for name in ["ok", "gone", "missing"] {
        app.store()
            .upsert_push_subscription(
                user,
                &format!("http://{push_addr}/push/{name}"),
                &p256dh,
                &auth,
            )
            .await
            .unwrap();
    }
    let push = app.state.push.clone().expect("push enabled");

    // Info events are not pushed.
    let info = stored_event(&app, dev, EventType::AccOn).await;
    let report = push.notify_event(&info).await;
    assert_eq!(report.sent, 0);
    assert!(service.requests.lock().unwrap().is_empty());

    let sos = stored_event(&app, dev, EventType::Sos).await;
    let report = push.notify_event(&sos).await;
    assert_eq!((report.sent, report.removed, report.failed), (1, 2, 0));
    let requests = service.requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 3);
    for (_, headers, len) in &requests {
        assert_eq!(headers["content-encoding"], "aes128gcm");
        let auth = headers["authorization"].to_str().unwrap();
        assert!(auth.starts_with("vapid t="), "{auth}");
        assert!(auth.contains(&format!("k={}", vapid.public_key)), "{auth}");
        assert!(*len > 100, "encrypted payload");
    }
    let left: Vec<String> = app
        .store()
        .list_push_subscriptions()
        .await
        .unwrap()
        .into_iter()
        .map(|s| s.endpoint)
        .collect();
    assert_eq!(left, vec![format!("http://{push_addr}/push/ok")]);

    assert_eq!(
        api::push_payload(&sos, Some("Camión 01")),
        json!({"event": serde_json::to_value(&sos).unwrap(), "device_name": "Camión 01"})
    );
    assert_eq!(
        api::push_payload(&sos, None)["device_name"],
        format!("#{dev}")
    );
}
