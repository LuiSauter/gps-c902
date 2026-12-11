//! Geofences CRUD, validated with `rules::Geofence::validate`.
//!
//! Polygon rings may be sent open or closed; the server stores them closed.
//! A polygon has no center or radius and a circle has `coordinates: []`, so
//! switching `kind` in a `PATCH` drops the other shape's fields.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::{Deserialize, Deserializer};
use serde_json::json;
use store::{Geofence, GeofenceInput, GeofenceKind, LatLon};

use crate::auth::{AuthUser, Operator};
use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiJson, Id};
use crate::{AppState, audit};

/// Allowed circle radius in metres.
pub const CIRCLE_RADIUS_M: std::ops::RangeInclusive<f64> = 10.0..=100_000.0;

fn present<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

/// Body of `POST` (all required fields checked by validation) and `PATCH`.
/// `center` and `radius_m` distinguish "absent" from `null`.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct GeofenceBody {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    coordinates: Option<Vec<[f64; 2]>>,
    #[serde(default, deserialize_with = "present")]
    center: Option<Option<LatLon>>,
    #[serde(default, deserialize_with = "present")]
    radius_m: Option<Option<f64>>,
    #[serde(default)]
    color: Option<String>,
    #[serde(default)]
    device_ids: Option<Vec<i64>>,
}

impl GeofenceBody {
    fn merge_into(self, mut g: GeofenceInput) -> ApiResult<GeofenceInput> {
        if let Some(name) = self.name {
            g.name = name.trim().to_owned();
        }
        if let Some(kind) = self.kind {
            g.kind = match kind.as_str() {
                "polygon" => GeofenceKind::Polygon,
                "circle" => GeofenceKind::Circle,
                _ => {
                    return Err(ApiError::validation(
                        "kind",
                        "kind must be polygon or circle",
                    ));
                }
            };
        }
        if let Some(coordinates) = self.coordinates {
            g.coordinates = coordinates;
        }
        if let Some(center) = self.center {
            g.center = center;
        }
        if let Some(radius) = self.radius_m {
            g.radius_m = radius;
        }
        if let Some(color) = self.color {
            g.color = color;
        }
        if let Some(ids) = self.device_ids {
            g.device_ids = ids;
        }
        Ok(normalize(g))
    }
}

fn normalize(mut g: GeofenceInput) -> GeofenceInput {
    match g.kind {
        GeofenceKind::Polygon => {
            g.center = None;
            g.radius_m = None;
            if let (Some(first), Some(last)) = (g.coordinates.first(), g.coordinates.last())
                && first != last
            {
                g.coordinates.push(*first);
            }
        }
        GeofenceKind::Circle => g.coordinates.clear(),
    }
    g
}

async fn validate(state: &AppState, g: &GeofenceInput) -> ApiResult<()> {
    if g.name.is_empty() || g.name.chars().count() > 100 {
        return Err(ApiError::validation(
            "name",
            "the name is required (max 100 characters)",
        ));
    }
    let color_ok = g.color.len() == 7
        && g.color.starts_with('#')
        && g.color[1..].bytes().all(|b| b.is_ascii_hexdigit());
    if !color_ok {
        return Err(ApiError::validation("color", "color must be #rrggbb"));
    }
    let shape = rules::Geofence {
        id: 0,
        name: g.name.clone(),
        kind: match g.kind {
            GeofenceKind::Polygon => rules::GeofenceKind::Polygon,
            GeofenceKind::Circle => rules::GeofenceKind::Circle,
        },
        coordinates: g.coordinates.clone(),
        center: g.center.map(|c| rules::LatLon {
            lat: c.lat,
            lon: c.lon,
        }),
        radius_m: g.radius_m,
        device_ids: g.device_ids.clone(),
    };
    if let Err(e) = shape.validate() {
        let field = match (g.kind, e) {
            (GeofenceKind::Polygon, _) => "coordinates",
            (GeofenceKind::Circle, rules::GeofenceError::InvalidRadius) => "radius_m",
            (GeofenceKind::Circle, rules::GeofenceError::MissingCircle) if g.center.is_some() => {
                "radius_m"
            }
            (GeofenceKind::Circle, _) => "center",
        };
        return Err(ApiError::validation(field, e.to_string()));
    }
    if g.kind == GeofenceKind::Circle && !g.radius_m.is_some_and(|r| CIRCLE_RADIUS_M.contains(&r)) {
        return Err(ApiError::validation(
            "radius_m",
            "radius_m must be 10 to 100000 metres",
        ));
    }
    if !g.device_ids.is_empty() {
        let known: Vec<i64> = state
            .store
            .list_devices()
            .await?
            .into_iter()
            .map(|d| d.id)
            .collect();
        if let Some(unknown) = g.device_ids.iter().find(|id| !known.contains(id)) {
            return Err(ApiError::validation(
                "device_ids",
                format!("unknown device id {unknown}"),
            ));
        }
    }
    Ok(())
}

/// `GET /api/geofences`.
pub(crate) async fn list(
    State(state): State<AppState>,
    _: AuthUser,
) -> ApiResult<Json<Vec<Geofence>>> {
    Ok(Json(state.store.list_geofences().await?))
}

/// `POST /api/geofences`.
pub(crate) async fn create(
    State(state): State<AppState>,
    op: Operator,
    ApiJson(body): ApiJson<GeofenceBody>,
) -> ApiResult<(StatusCode, Json<Geofence>)> {
    if body.kind.is_none() {
        return Err(ApiError::validation(
            "kind",
            "kind must be polygon or circle",
        ));
    }
    let base = GeofenceInput {
        name: String::new(),
        kind: GeofenceKind::Polygon,
        coordinates: Vec::new(),
        center: None,
        radius_m: None,
        color: "#3b82f6".to_owned(),
        device_ids: Vec::new(),
    };
    let input = body.merge_into(base)?;
    validate(&state, &input).await?;
    let geofence = state.store.create_geofence(&input).await?;
    audit::record(
        &state.store,
        Some(op.username()),
        "geofence.create",
        Some(format!("geofence:{}", geofence.id)),
        json!({"geofence": geofence}),
    )
    .await;
    Ok((StatusCode::CREATED, Json(geofence)))
}

/// `PATCH /api/geofences/{id}`: merged into the current geofence.
pub(crate) async fn update(
    State(state): State<AppState>,
    op: Operator,
    Id(id): Id,
    ApiJson(body): ApiJson<GeofenceBody>,
) -> ApiResult<Json<Geofence>> {
    let current = state
        .store
        .geofence(id)
        .await?
        .ok_or_else(|| ApiError::not_found("geofence"))?;
    let input = body.merge_into(current.into())?;
    validate(&state, &input).await?;
    let geofence = state
        .store
        .update_geofence(id, &input)
        .await?
        .ok_or_else(|| ApiError::not_found("geofence"))?;
    audit::record(
        &state.store,
        Some(op.username()),
        "geofence.update",
        Some(format!("geofence:{id}")),
        json!({"geofence": geofence}),
    )
    .await;
    Ok(Json(geofence))
}

/// `DELETE /api/geofences/{id}`.
pub(crate) async fn delete(
    State(state): State<AppState>,
    op: Operator,
    Id(id): Id,
) -> ApiResult<StatusCode> {
    if !state.store.delete_geofence(id).await? {
        return Err(ApiError::not_found("geofence"));
    }
    audit::record(
        &state.store,
        Some(op.username()),
        "geofence.delete",
        Some(format!("geofence:{id}")),
        json!({}),
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_rings_are_closed_and_kinds_drop_foreign_fields() {
        let body: GeofenceBody = serde_json::from_value(json!({
            "name": "A", "kind": "polygon",
            "coordinates": [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]],
            "center": {"lat": 1.0, "lon": 1.0}, "radius_m": 50
        }))
        .unwrap();
        let base = GeofenceInput {
            name: String::new(),
            kind: GeofenceKind::Circle,
            coordinates: Vec::new(),
            center: None,
            radius_m: None,
            color: "#3b82f6".into(),
            device_ids: Vec::new(),
        };
        let g = body.merge_into(base).unwrap();
        assert_eq!(g.coordinates.len(), 4);
        assert_eq!(g.coordinates[0], g.coordinates[3]);
        assert_eq!((g.center, g.radius_m), (None, None));
    }
}
