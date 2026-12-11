//! Browser push (T7): VAPID-signed, aes128gcm-encrypted Web Push messages
//! for critical and warning events, and the subscription endpoints.
//!
//! The payload is `{"event": Event, "device_name": "Camión 01"}`
//! (`docs/api.md`, "Push payload"). Subscriptions whose push service answers
//! `404` or `410` are deleted. Without VAPID keys the server runs without a
//! [`PushSender`] and the push endpoints answer `404 not_found`.

use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Deserialize;
use serde_json::{Value, json};
use store::{Event, PushSubscription, Severity, Store};
use web_push::{
    ContentEncoding, PartialVapidSignatureBuilder, SubscriptionInfo, Urgency,
    VapidSignatureBuilder, WebPushMessageBuilder, request_builder,
};

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::extract::ApiJson;

/// How long a push service keeps an undelivered message (seconds).
const PUSH_TTL_SECS: u32 = 12 * 3600;

/// Timeout of one push service request.
const PUSH_TIMEOUT: Duration = Duration::from_secs(10);

/// VAPID keys (base64url, no padding: the 65-byte uncompressed public key and
/// the 32-byte private scalar) and the contact subject (`mailto:` or URL).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VapidConfig {
    pub public_key: String,
    pub private_key: String,
    pub subject: String,
}

/// Invalid VAPID configuration.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PushError {
    #[error("the VAPID private key is not a base64url P-256 private key")]
    InvalidPrivateKey,
    #[error("the VAPID public key does not belong to the private key")]
    PublicKeyMismatch,
    #[error("push HTTP client: {0}")]
    Client(String),
}

/// Outcome of [`PushSender::notify_event`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PushReport {
    /// Accepted by the push service.
    pub sent: usize,
    /// Subscriptions deleted after a `404` / `410`.
    pub removed: usize,
    /// Other failures (logged).
    pub failed: usize,
}

struct Inner {
    store: Store,
    vapid: VapidConfig,
    signer: PartialVapidSignatureBuilder,
    http: reqwest::Client,
}

/// Sends Web Push notifications. Cheap to clone.
#[derive(Clone)]
pub struct PushSender {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for PushSender {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PushSender")
            .field("public_key", &self.inner.vapid.public_key)
            .field("subject", &self.inner.vapid.subject)
            .finish_non_exhaustive()
    }
}

/// The push payload: `{"event": Event, "device_name": "..."}`. Without a
/// device name it is `#<device_id>`.
pub fn push_payload(event: &Event, device_name: Option<&str>) -> Value {
    let name = device_name
        .map(str::to_owned)
        .unwrap_or_else(|| format!("#{}", event.device_id));
    json!({"event": event, "device_name": name})
}

impl PushSender {
    /// Checks the keys (the public key must match the private one).
    pub fn new(store: Store, vapid: VapidConfig) -> Result<Self, PushError> {
        let signer = VapidSignatureBuilder::from_base64_no_sub(&vapid.private_key)
            .map_err(|_| PushError::InvalidPrivateKey)?;
        let public = URL_SAFE_NO_PAD
            .decode(vapid.public_key.trim_end_matches('='))
            .map_err(|_| PushError::PublicKeyMismatch)?;
        if public != signer.get_public_key() {
            return Err(PushError::PublicKeyMismatch);
        }
        let http = reqwest::Client::builder()
            .timeout(PUSH_TIMEOUT)
            .build()
            .map_err(|e| PushError::Client(e.to_string()))?;
        Ok(PushSender {
            inner: Arc::new(Inner {
                store,
                vapid,
                signer,
                http,
            }),
        })
    }

    /// The VAPID public key (base64url) for `PushManager.subscribe`.
    pub fn public_key(&self) -> &str {
        &self.inner.vapid.public_key
    }

    /// Sends a critical or warning event to every subscription (info events
    /// are skipped) and deletes subscriptions the push service no longer
    /// knows. Never fails; problems are logged and counted.
    pub async fn notify_event(&self, event: &Event) -> PushReport {
        let mut report = PushReport::default();
        if event.severity == Severity::Info {
            return report;
        }
        let store = &self.inner.store;
        let subscriptions = match store.list_push_subscriptions().await {
            Ok(subs) => subs,
            Err(e) => {
                tracing::error!(error = %e, "push: cannot read subscriptions");
                return report;
            }
        };
        if subscriptions.is_empty() {
            return report;
        }
        let name = match store.device(event.device_id).await {
            Ok(device) => device.map(|d| d.name),
            Err(e) => {
                tracing::warn!(error = %e, "push: cannot read the device name");
                None
            }
        };
        let payload = push_payload(event, name.as_deref()).to_string();
        let urgency = if event.severity == Severity::Critical {
            Urgency::High
        } else {
            Urgency::Normal
        };
        for sub in &subscriptions {
            match self.send(sub, payload.as_bytes(), urgency).await {
                Ok(Delivery::Accepted) => report.sent += 1,
                Ok(Delivery::Gone) => match store.delete_push_subscription(&sub.endpoint).await {
                    Ok(_) => report.removed += 1,
                    Err(e) => {
                        tracing::warn!(error = %e, "push: cannot delete a dead subscription");
                        report.failed += 1;
                    }
                },
                Err(e) => {
                    tracing::warn!(error = %e, subscription = sub.id, "push delivery failed");
                    report.failed += 1;
                }
            }
        }
        report
    }

    async fn send(
        &self,
        sub: &PushSubscription,
        payload: &[u8],
        urgency: Urgency,
    ) -> Result<Delivery, String> {
        let info = SubscriptionInfo::new(&sub.endpoint, &sub.p256dh, &sub.auth);
        let mut signature = self.inner.signer.clone().add_sub_info(&info);
        signature.add_claim("sub", self.inner.vapid.subject.as_str());
        let signature = signature.build().map_err(|e| e.to_string())?;
        let mut builder = WebPushMessageBuilder::new(&info);
        builder.set_payload(ContentEncoding::Aes128Gcm, payload);
        builder.set_vapid_signature(signature);
        builder.set_ttl(PUSH_TTL_SECS);
        builder.set_urgency(urgency);
        let message = builder.build().map_err(|e| e.to_string())?;
        let (parts, body) = request_builder::build_request::<Vec<u8>>(message).into_parts();
        let mut request = self.inner.http.post(parts.uri.to_string());
        for (name, value) in &parts.headers {
            request = request.header(name.as_str(), value.as_bytes());
        }
        let response = request.body(body).send().await.map_err(|e| e.to_string())?;
        let status = response.status().as_u16();
        match status {
            200..=299 => Ok(Delivery::Accepted),
            404 | 410 => Ok(Delivery::Gone),
            _ => {
                let text = response.text().await.unwrap_or_default();
                Err(format!("push service answered {status}: {text}"))
            }
        }
    }
}

enum Delivery {
    Accepted,
    Gone,
}

fn disabled() -> ApiError {
    ApiError::not_found("push notifications (no VAPID keys configured)")
}

/// `GET /api/push/vapid-public-key`.
pub(crate) async fn vapid_public_key(
    State(state): State<AppState>,
    _: AuthUser,
) -> ApiResult<Json<Value>> {
    let push = state.push.as_ref().ok_or_else(disabled)?;
    Ok(Json(json!({"key": push.public_key()})))
}

#[derive(Deserialize)]
pub(crate) struct SubscriptionKeysBody {
    p256dh: String,
    auth: String,
}

#[derive(Deserialize)]
pub(crate) struct SubscribeBody {
    endpoint: String,
    keys: SubscriptionKeysBody,
}

fn decoded_len(value: &str) -> Option<usize> {
    URL_SAFE_NO_PAD
        .decode(value.trim_end_matches('='))
        .ok()
        .map(|b| b.len())
}

/// `POST /api/push/subscribe`.
pub(crate) async fn subscribe(
    State(state): State<AppState>,
    user: AuthUser,
    ApiJson(body): ApiJson<SubscribeBody>,
) -> ApiResult<StatusCode> {
    if state.push.is_none() {
        return Err(disabled());
    }
    let endpoint_ok = body.endpoint.len() <= 2048
        && reqwest::Url::parse(&body.endpoint).is_ok_and(|u| u.scheme() == "https");
    if !endpoint_ok {
        return Err(ApiError::validation(
            "endpoint",
            "endpoint must be an https URL",
        ));
    }
    if decoded_len(&body.keys.p256dh) != Some(65) {
        return Err(ApiError::validation(
            "keys.p256dh",
            "p256dh must be a base64url P-256 public key",
        ));
    }
    if decoded_len(&body.keys.auth) != Some(16) {
        return Err(ApiError::validation(
            "keys.auth",
            "auth must be a base64url 16-byte secret",
        ));
    }
    state
        .store
        .upsert_push_subscription(
            user.user.id,
            &body.endpoint,
            &body.keys.p256dh,
            &body.keys.auth,
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub(crate) struct UnsubscribeBody {
    endpoint: String,
}

/// `DELETE /api/push/subscribe`: removes the caller's subscription (`204`
/// also when it does not exist).
pub(crate) async fn unsubscribe(
    State(state): State<AppState>,
    user: AuthUser,
    ApiJson(body): ApiJson<UnsubscribeBody>,
) -> ApiResult<StatusCode> {
    let own = state.store.user_push_subscriptions(user.user.id).await?;
    if own.iter().any(|s| s.endpoint == body.endpoint) {
        state.store.delete_push_subscription(&body.endpoint).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}
