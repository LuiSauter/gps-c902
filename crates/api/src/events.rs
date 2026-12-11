//! Events: list with filters and acknowledgement.

use axum::Json;
use axum::extract::State;
use chrono::Utc;
use serde_json::json;
use store::{Event, EventFilter, EventType};

use crate::auth::{AuthUser, Operator};
use crate::error::{ApiError, ApiResult};
use crate::extract::{Id, Params};
use crate::live::LiveMessage;
use crate::{AppState, audit};

/// Most events returned by `GET /api/events`.
pub const EVENT_LIST_LIMIT: i64 = 500;

/// `GET /api/events?from&to[&device_id][&type][&unacknowledged=true]`.
pub(crate) async fn list(
    State(state): State<AppState>,
    _: AuthUser,
    params: Params,
) -> ApiResult<Json<Vec<Event>>> {
    let range = params.range()?;
    let device_id = params.optional_i64("device_id")?;
    let event_type = params
        .get("type")
        .map(|v| {
            v.parse::<EventType>()
                .map_err(|_| ApiError::invalid_query("type", format!("unknown event type {v:?}")))
        })
        .transpose()?;
    let unacknowledged_only = match params.get("unacknowledged") {
        None | Some("false") => false,
        Some("true") => true,
        Some(_) => {
            return Err(ApiError::invalid_query(
                "unacknowledged",
                "unacknowledged must be true or false",
            ));
        }
    };
    let events = state
        .store
        .list_events(&EventFilter {
            from: range.from,
            to: range.to,
            device_id,
            event_type,
            unacknowledged_only,
            limit: EVENT_LIST_LIMIT,
        })
        .await?;
    Ok(Json(events))
}

/// `POST /api/events/{id}/ack`. The first acknowledgement wins.
pub(crate) async fn ack(
    State(state): State<AppState>,
    op: Operator,
    Id(id): Id,
) -> ApiResult<Json<Event>> {
    let event = state
        .store
        .acknowledge_event(id, op.username(), Utc::now())
        .await?
        .ok_or_else(|| ApiError::not_found("event"))?;
    audit::record(
        &state.store,
        Some(op.username()),
        "event.ack",
        Some(format!("event:{id}")),
        json!({"device_id": event.device_id, "type": event.event_type}),
    )
    .await;
    state.live.publish(LiveMessage::Event(event.clone()));
    Ok(Json(event))
}
