//! Request extractors that answer in the API error shape, and the time-range
//! query (`from` required, `to` optional and defaulting to now; ISO 8601,
//! half-open `[from, to)`, at most 31 days).

use std::collections::HashMap;

use axum::extract::rejection::{JsonRejection, PathRejection, QueryRejection};
use axum::extract::{FromRequest, FromRequestParts, Path, Query, Request};
use axum::http::request::Parts;
use chrono::{DateTime, Duration, Utc};
use serde::de::DeserializeOwned;

use crate::error::ApiError;

/// Longest allowed `[from, to)` range.
pub const MAX_RANGE_DAYS: i64 = 31;

/// JSON object body; anything else (bad syntax, not an object, wrong field
/// types) answers `400 invalid_request`.
pub struct ApiJson<T>(pub T);

impl<S, T> FromRequest<S> for ApiJson<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        let value = match axum::Json::<serde_json::Value>::from_request(req, state).await {
            Ok(axum::Json(value)) => value,
            Err(rejection) => return Err(json_rejection(rejection)),
        };
        if !value.is_object() {
            return Err(ApiError::invalid_request("the body must be a JSON object"));
        }
        serde_json::from_value(value)
            .map(ApiJson)
            .map_err(|e| ApiError::invalid_request(format!("malformed JSON body: {e}")))
    }
}

fn json_rejection(rejection: JsonRejection) -> ApiError {
    let detail = match &rejection {
        JsonRejection::JsonDataError(e) => e.body_text(),
        JsonRejection::JsonSyntaxError(e) => e.body_text(),
        JsonRejection::MissingJsonContentType(_) => {
            "Content-Type: application/json is required".to_owned()
        }
        other => other.body_text(),
    };
    ApiError::invalid_request(format!("malformed JSON body: {detail}"))
}

/// A numeric `{id}` path segment; anything else is `404 not_found`.
pub struct Id(pub i64);

impl<S: Send + Sync> FromRequestParts<S> for Id {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        match Path::<i64>::from_request_parts(parts, state).await {
            Ok(Path(id)) => Ok(Id(id)),
            Err(PathRejection::FailedToDeserializePathParams(_)) => {
                Err(ApiError::not_found("resource"))
            }
            Err(other) => Err(ApiError::internal(other)),
        }
    }
}

/// The raw query string as a map; parsed field by field by the handlers so
/// each field gets a precise error code.
pub struct Params(pub HashMap<String, String>);

impl<S: Send + Sync> FromRequestParts<S> for Params {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        match Query::<HashMap<String, String>>::from_request_parts(parts, state).await {
            Ok(Query(map)) => Ok(Params(map)),
            Err(QueryRejection::FailedToDeserializeQueryString(e)) => Err(
                ApiError::invalid_request(format!("malformed query: {}", e.body_text())),
            ),
            Err(other) => Err(ApiError::internal(other)),
        }
    }
}

impl Params {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.0
            .get(key)
            .map(String::as_str)
            .filter(|v| !v.is_empty())
    }

    /// The `[from, to)` range; `to` defaults to now.
    pub fn range(&self) -> Result<TimeRange, ApiError> {
        TimeRange::parse(self.get("from"), self.get("to"), Utc::now())
    }

    /// An optional integer; `400 invalid_request` when it does not parse.
    pub fn optional_i64(&self, key: &str) -> Result<Option<i64>, ApiError> {
        self.get(key)
            .map(|v| {
                v.parse::<i64>()
                    .map_err(|_| ApiError::invalid_query(key, format!("{key} must be an integer")))
            })
            .transpose()
    }
}

/// A validated half-open `[from, to)` range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeRange {
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
}

impl TimeRange {
    /// A missing `from`, an unparseable time or an empty range is
    /// `400 invalid_request` (`details.field`); a range longer than 31 days
    /// is `422 range_too_long`. A missing `to` is `now`.
    pub fn parse(
        from: Option<&str>,
        to: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<TimeRange, ApiError> {
        let parse = |name: &str, value: &str| -> Result<DateTime<Utc>, ApiError> {
            DateTime::parse_from_rfc3339(value)
                .map(|t| t.with_timezone(&Utc))
                .map_err(|_| {
                    ApiError::invalid_query(name, format!("{name} is not an ISO 8601 time"))
                })
        };
        let from = from
            .ok_or_else(|| ApiError::invalid_query("from", "from is required (ISO 8601 UTC)"))
            .and_then(|v| parse("from", v))?;
        let to = match to {
            Some(v) => parse("to", v)?,
            None => now,
        };
        if to <= from {
            return Err(ApiError::invalid_query("to", "to must be after from"));
        }
        if to - from > Duration::days(MAX_RANGE_DAYS) {
            return Err(ApiError::unprocessable(
                "range_too_long",
                format!("time ranges are capped at {MAX_RANGE_DAYS} days"),
            ));
        }
        Ok(TimeRange { from, to })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn range_rules() {
        let now = at("2026-12-20T00:00:00Z");
        let parse = |from, to| TimeRange::parse(from, to, now);
        assert!(
            parse(Some("2026-12-01T00:00:00Z"), Some("2027-01-01T00:00:00Z")).is_ok(),
            "31 days"
        );
        let long = parse(Some("2026-12-01T00:00:00Z"), Some("2027-01-01T00:00:01Z")).unwrap_err();
        assert_eq!(
            (long.status.as_u16(), long.code.as_ref()),
            (422, "range_too_long")
        );
        let missing = parse(None, Some("2027-01-01T00:00:00Z")).unwrap_err();
        assert_eq!(
            (missing.status.as_u16(), missing.code.as_ref()),
            (400, "invalid_request")
        );
        assert_eq!(missing.details, Some(serde_json::json!({"field": "from"})));
        let open = parse(Some("2026-12-19T00:00:00Z"), None).unwrap();
        assert_eq!(open.to, now, "to defaults to now");
        let offset = parse(
            Some("2026-12-01T00:00:00-04:00"),
            Some("2026-12-01T05:00:00Z"),
        )
        .unwrap();
        assert_eq!(offset.from, at("2026-12-01T04:00:00Z"));
        let empty = parse(Some("2026-12-01T00:00:00Z"), Some("2026-12-01T00:00:00Z")).unwrap_err();
        assert_eq!(empty.details, Some(serde_json::json!({"field": "to"})));
    }
}
