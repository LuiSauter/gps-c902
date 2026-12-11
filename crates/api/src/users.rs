//! User administration (operators only). Nobody can delete themselves, and
//! the last operator can neither be deleted nor demoted. Changing another
//! user's password ends that user's sessions.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::json;
use store::{Role, StoreError, User};

use crate::auth::{Operator, check_password, check_username, hash_password_blocking};
use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiJson, Id};
use crate::{AppState, audit};

fn parse_role(role: Option<&str>) -> ApiResult<Role> {
    role.and_then(|r| r.parse::<Role>().ok())
        .ok_or_else(|| ApiError::validation("role", "role must be viewer or operator"))
}

async fn operator_count(state: &AppState) -> ApiResult<usize> {
    Ok(state
        .store
        .list_users()
        .await?
        .iter()
        .filter(|u| u.role == Role::Operator)
        .count())
}

fn last_operator() -> ApiError {
    ApiError::conflict("last_operator", "at least one operator must remain")
}

/// `GET /api/users`.
pub(crate) async fn list(State(state): State<AppState>, _: Operator) -> ApiResult<Json<Vec<User>>> {
    Ok(Json(state.store.list_users().await?))
}

#[derive(Deserialize)]
pub(crate) struct NewUserBody {
    #[serde(default)]
    username: Option<String>,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    role: Option<String>,
}

/// `POST /api/users`.
pub(crate) async fn create(
    State(state): State<AppState>,
    op: Operator,
    ApiJson(body): ApiJson<NewUserBody>,
) -> ApiResult<(StatusCode, Json<User>)> {
    let username = body.username.unwrap_or_default().trim().to_owned();
    check_username(&username)?;
    let password = body.password.unwrap_or_default();
    check_password(&password)?;
    let role = parse_role(body.role.as_deref())?;
    let hash = hash_password_blocking(password).await?;
    let user = state
        .store
        .create_user(&username, &hash, role)
        .await
        .map_err(|e| match e {
            StoreError::Conflict { .. } => {
                ApiError::conflict("username_taken", "this username already exists")
            }
            other => other.into(),
        })?;
    audit::record(
        &state.store,
        Some(op.username()),
        "user.create",
        Some(format!("user:{}", user.id)),
        json!({"username": user.username, "role": user.role}),
    )
    .await;
    Ok((StatusCode::CREATED, Json(user)))
}

#[derive(Deserialize)]
pub(crate) struct UserPatchBody {
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    role: Option<String>,
}

/// `PATCH /api/users/{id}`.
pub(crate) async fn update(
    State(state): State<AppState>,
    op: Operator,
    Id(id): Id,
    ApiJson(body): ApiJson<UserPatchBody>,
) -> ApiResult<Json<User>> {
    let target = state
        .store
        .user(id)
        .await?
        .ok_or_else(|| ApiError::not_found("user"))?;
    if let Some(password) = &body.password {
        check_password(password)?;
    }
    let role = body
        .role
        .as_deref()
        .map(|r| parse_role(Some(r)))
        .transpose()?;
    if target.role == Role::Operator
        && role == Some(Role::Viewer)
        && operator_count(&state).await? <= 1
    {
        return Err(last_operator());
    }
    let hash = match body.password.clone() {
        Some(password) => Some(hash_password_blocking(password).await?),
        None => None,
    };
    let user = state
        .store
        .update_user(id, hash.as_deref(), role)
        .await?
        .ok_or_else(|| ApiError::not_found("user"))?;
    if hash.is_some() && id != op.user().id {
        state.store.delete_user_sessions(id).await?;
    }
    audit::record(
        &state.store,
        Some(op.username()),
        "user.update",
        Some(format!("user:{id}")),
        json!({"username": user.username, "role": user.role, "password_changed": hash.is_some()}),
    )
    .await;
    Ok(Json(user))
}

/// `DELETE /api/users/{id}`.
pub(crate) async fn delete(
    State(state): State<AppState>,
    op: Operator,
    Id(id): Id,
) -> ApiResult<StatusCode> {
    if id == op.user().id {
        return Err(ApiError::conflict(
            "cannot_delete_self",
            "you cannot delete your own user",
        ));
    }
    let target = state
        .store
        .user(id)
        .await?
        .ok_or_else(|| ApiError::not_found("user"))?;
    if target.role == Role::Operator && operator_count(&state).await? <= 1 {
        return Err(last_operator());
    }
    if !state.store.delete_user(id).await? {
        return Err(ApiError::not_found("user"));
    }
    audit::record(
        &state.store,
        Some(op.username()),
        "user.delete",
        Some(format!("user:{id}")),
        json!({"username": target.username}),
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}
