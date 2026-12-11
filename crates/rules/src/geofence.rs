//! Geofences (F20): polygon and circle containment, and enter/exit transitions.
//!
//! The geometry runs in Rust instead of PostGIS (plan D13). Polygons use ray casting on
//! the plane of `[lon, lat]` degrees, accurate for city-sized fences away from the
//! antimeridian (Bolivia is far from it). Circles use the haversine distance.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::events::{EventType, NewEvent};
use crate::geodesy::{haversine_m, is_valid_coordinate};
use crate::{DeviceId, GeofenceId};

/// Geofence shape (`Geofence.kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GeofenceKind {
    /// `coordinates` is a `[lon, lat]` ring.
    Polygon,
    /// `center` + `radius_m`.
    Circle,
}

/// A WGS84 point.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LatLon {
    /// Latitude.
    pub lat: f64,
    /// Longitude.
    pub lon: f64,
}

/// A geofence, field-compatible with the `Geofence` model of `docs/api.md` (extra fields
/// such as `color` are ignored when deserializing).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Geofence {
    /// Geofence id.
    pub id: GeofenceId,
    /// Display name.
    #[serde(default)]
    pub name: String,
    /// Polygon or circle.
    pub kind: GeofenceKind,
    /// Polygon ring as `[lon, lat]` pairs; closing the ring is optional.
    #[serde(default)]
    pub coordinates: Vec<[f64; 2]>,
    /// Circle center.
    #[serde(default)]
    pub center: Option<LatLon>,
    /// Circle radius in metres.
    #[serde(default)]
    pub radius_m: Option<f64>,
    /// Devices it applies to; empty = all devices.
    #[serde(default)]
    pub device_ids: Vec<DeviceId>,
}

/// Why a geofence definition is unusable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum GeofenceError {
    /// A polygon needs at least 3 distinct vertices.
    #[error("a polygon needs at least 3 distinct vertices")]
    TooFewVertices,
    /// A coordinate is not a valid WGS84 point.
    #[error("invalid coordinate in geofence")]
    InvalidCoordinate,
    /// A circle needs `center` and `radius_m`.
    #[error("a circle needs center and radius_m")]
    MissingCircle,
    /// The radius must be finite and positive.
    #[error("radius_m must be finite and greater than 0")]
    InvalidRadius,
}

impl Geofence {
    /// Checks the definition (for API validation, answer `422` on error).
    pub fn validate(&self) -> Result<(), GeofenceError> {
        match self.kind {
            GeofenceKind::Polygon => {
                if self
                    .coordinates
                    .iter()
                    .any(|[lon, lat]| !is_valid_coordinate(*lat, *lon))
                {
                    return Err(GeofenceError::InvalidCoordinate);
                }
                let mut distinct: Vec<&[f64; 2]> = Vec::new();
                for p in &self.coordinates {
                    if !distinct.contains(&p) {
                        distinct.push(p);
                    }
                }
                if distinct.len() < 3 {
                    return Err(GeofenceError::TooFewVertices);
                }
                Ok(())
            }
            GeofenceKind::Circle => {
                let (Some(center), Some(radius)) = (self.center, self.radius_m) else {
                    return Err(GeofenceError::MissingCircle);
                };
                if !is_valid_coordinate(center.lat, center.lon) {
                    return Err(GeofenceError::InvalidCoordinate);
                }
                if !(radius.is_finite() && radius > 0.0) {
                    return Err(GeofenceError::InvalidRadius);
                }
                Ok(())
            }
        }
    }

    /// `true` when the point is inside (boundary included for circles). Degenerate
    /// polygons, non-finite values and missing or non-positive radii contain nothing.
    /// Cheap enough to call per position: it does not run [`Geofence::validate`].
    pub fn contains(&self, lat: f64, lon: f64) -> bool {
        match (self.kind, self.center, self.radius_m) {
            (GeofenceKind::Polygon, _, _) => point_in_ring(&self.coordinates, lon, lat),
            (GeofenceKind::Circle, Some(c), Some(r)) if r.is_finite() && r > 0.0 => {
                point_in_circle(c.lat, c.lon, r, lat, lon)
            }
            (GeofenceKind::Circle, _, _) => false,
        }
    }

    /// `true` when the fence applies to the device (`device_ids` empty = all).
    pub fn applies_to(&self, device_id: DeviceId) -> bool {
        self.device_ids.is_empty() || self.device_ids.contains(&device_id)
    }
}

/// Ray-casting point-in-polygon on a `[lon, lat]` ring. The ring closes automatically.
/// Never panics: rings with fewer than 3 points or non-finite values contain nothing.
pub fn point_in_ring(ring: &[[f64; 2]], lon: f64, lat: f64) -> bool {
    // An explicit closing vertex equals the first one; its zero-length edge is harmless.
    if ring.len() < 3 || !lon.is_finite() || !lat.is_finite() {
        return false;
    }
    if ring.iter().flatten().any(|v| !v.is_finite()) {
        return false;
    }
    let mut inside = false;
    let mut prev = ring[ring.len() - 1];
    for &cur in ring {
        let ([x1, y1], [x2, y2]) = (prev, cur);
        // Half-open rule on y avoids counting a vertex twice; y1 != y2 inside the branch.
        if (y1 > lat) != (y2 > lat) {
            let x_cross = x1 + (lat - y1) * (x2 - x1) / (y2 - y1);
            if lon < x_cross {
                inside = !inside;
            }
        }
        prev = cur;
    }
    inside
}

/// `true` when the point lies within `radius_m` metres (inclusive) of the center.
pub fn point_in_circle(
    center_lat: f64,
    center_lon: f64,
    radius_m: f64,
    lat: f64,
    lon: f64,
) -> bool {
    haversine_m(center_lat, center_lon, lat, lon) <= radius_m
}

/// Enter or exit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Transition {
    /// Was outside, now inside.
    Enter,
    /// Was inside, now outside.
    Exit,
}

/// A geofence transition of one device.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GeofenceTransition {
    /// Device.
    pub device_id: DeviceId,
    /// Geofence.
    pub geofence_id: GeofenceId,
    /// Enter or exit.
    pub transition: Transition,
    /// Time of the first position on the new side.
    pub time: DateTime<Utc>,
    /// Latitude of that position.
    pub lat: f64,
    /// Longitude of that position.
    pub lon: f64,
}

impl GeofenceTransition {
    /// The `geofence_enter` / `geofence_exit` event, details `{"geofence_id": id}`.
    pub fn to_event(&self) -> NewEvent {
        let event_type = match self.transition {
            Transition::Enter => EventType::GeofenceEnter,
            Transition::Exit => EventType::GeofenceExit,
        };
        NewEvent::new(self.device_id, self.time, event_type)
            .with_position(self.lat, self.lon)
            .with_details(serde_json::json!({ "geofence_id": self.geofence_id }))
    }
}

/// Inside/outside state per (device, geofence). Feed it accepted GPS positions in
/// device-time order (LBS estimates would make it flap).
#[derive(Debug, Clone, Default)]
pub struct GeofenceTracker {
    inside: HashMap<(DeviceId, GeofenceId), bool>,
}

impl GeofenceTracker {
    /// An empty tracker.
    pub fn new() -> Self {
        Self::default()
    }

    /// Restores a known state (for example from the last stored event after a restart).
    pub fn set_state(&mut self, device_id: DeviceId, geofence_id: GeofenceId, inside: bool) {
        self.inside.insert((device_id, geofence_id), inside);
    }

    /// Current state, `None` before the first observation.
    pub fn state(&self, device_id: DeviceId, geofence_id: GeofenceId) -> Option<bool> {
        self.inside.get(&(device_id, geofence_id)).copied()
    }

    /// Forgets a deleted or edited geofence; the next observation sets its state again.
    pub fn forget_geofence(&mut self, geofence_id: GeofenceId) {
        self.inside.retain(|(_, g), _| *g != geofence_id);
    }

    /// Processes one position against every geofence. The first observation of a
    /// (device, geofence) pair only sets the state; later changes yield transitions.
    pub fn update(
        &mut self,
        device_id: DeviceId,
        time: DateTime<Utc>,
        lat: f64,
        lon: f64,
        geofences: &[Geofence],
    ) -> Vec<GeofenceTransition> {
        let mut transitions = Vec::new();
        for fence in geofences {
            let slot = (device_id, fence.id);
            if !fence.applies_to(device_id) {
                self.inside.remove(&slot);
                continue;
            }
            let inside = fence.contains(lat, lon);
            match self.inside.insert(slot, inside) {
                Some(previous) if previous != inside => transitions.push(GeofenceTransition {
                    device_id,
                    geofence_id: fence.id,
                    transition: if inside {
                        Transition::Enter
                    } else {
                        Transition::Exit
                    },
                    time,
                    lat,
                    lon,
                }),
                _ => {}
            }
        }
        transitions
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geodesy::haversine_m;

    // A block around Plaza Murillo, La Paz.
    const BLOCK: [[f64; 2]; 4] = [
        [-68.1340, -16.4960],
        [-68.1325, -16.4960],
        [-68.1325, -16.4950],
        [-68.1340, -16.4950],
    ];

    fn polygon(id: GeofenceId, ring: &[[f64; 2]], device_ids: Vec<DeviceId>) -> Geofence {
        Geofence {
            id,
            name: format!("Zona {id}"),
            kind: GeofenceKind::Polygon,
            coordinates: ring.to_vec(),
            center: None,
            radius_m: None,
            device_ids,
        }
    }

    fn t(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn polygon_around_la_paz_block() {
        let open = polygon(1, &BLOCK, vec![]);
        let mut closed_ring = BLOCK.to_vec();
        closed_ring.push(BLOCK[0]);
        let closed = polygon(2, &closed_ring, vec![]);
        for g in [&open, &closed] {
            assert_eq!(g.validate(), Ok(()));
            assert!(g.contains(-16.4955, -68.1332), "inside");
            assert!(!g.contains(-16.4970, -68.1332), "south of the block");
            assert!(!g.contains(-16.4955, -68.1350), "west of the block");
            assert!(!g.contains(16.4955, 68.1332), "sign-flipped point");
        }
    }

    #[test]
    fn concave_polygon() {
        // An L shape: the notch at the top right is outside.
        let l = [
            [0.0, 0.0],
            [2.0, 0.0],
            [2.0, 1.0],
            [1.0, 1.0],
            [1.0, 2.0],
            [0.0, 2.0],
        ];
        assert!(point_in_ring(&l, 0.5, 1.5));
        assert!(point_in_ring(&l, 1.5, 0.5));
        assert!(!point_in_ring(&l, 1.5, 1.5));
    }

    #[test]
    fn degenerate_polygons_contain_nothing() {
        assert!(!point_in_ring(&[], -68.13, -16.49));
        assert!(!point_in_ring(&BLOCK[..2], -68.13, -16.49));
        let g = polygon(1, &BLOCK[..2], vec![]);
        assert_eq!(g.validate(), Err(GeofenceError::TooFewVertices));
        assert!(!g.contains(-16.4955, -68.1332));
        let bad = polygon(
            1,
            &[[-68.13, f64::NAN], [-68.12, -16.49], [-68.12, -16.48]],
            vec![],
        );
        assert_eq!(bad.validate(), Err(GeofenceError::InvalidCoordinate));
    }

    #[test]
    fn circle_boundary_is_inclusive() {
        let (clat, clon) = (-16.4955, -68.1333);
        let (plat, plon) = (-16.4955, -68.1323);
        let d = haversine_m(clat, clon, plat, plon);
        assert!(point_in_circle(clat, clon, d, plat, plon));
        assert!(!point_in_circle(clat, clon, d - 0.01, plat, plon));
        let g = Geofence {
            id: 3,
            name: "Depósito".into(),
            kind: GeofenceKind::Circle,
            coordinates: vec![],
            center: Some(LatLon {
                lat: clat,
                lon: clon,
            }),
            radius_m: Some(100.0),
            device_ids: vec![],
        };
        assert_eq!(g.validate(), Ok(()));
        assert!(g.contains(clat, clon));
        assert!(!g.contains(plat, plon)); // ~107 m away
        assert!(g.contains(clat, -68.1328)); // ~53 m away
    }

    #[test]
    fn circle_validation() {
        let mut g = Geofence {
            id: 3,
            name: String::new(),
            kind: GeofenceKind::Circle,
            coordinates: vec![],
            center: None,
            radius_m: Some(50.0),
            device_ids: vec![],
        };
        assert_eq!(g.validate(), Err(GeofenceError::MissingCircle));
        g.center = Some(LatLon {
            lat: -16.5,
            lon: -68.15,
        });
        g.radius_m = Some(0.0);
        assert_eq!(g.validate(), Err(GeofenceError::InvalidRadius));
        assert!(!g.contains(-16.5, -68.15));
    }

    #[test]
    fn deserializes_api_geofence() {
        let g: Geofence = serde_json::from_value(serde_json::json!({
            "id": 1, "name": "Depósito", "kind": "polygon",
            "coordinates": BLOCK, "center": null, "radius_m": null,
            "color": "#3b82f6", "device_ids": []
        }))
        .unwrap();
        assert_eq!(g.kind, GeofenceKind::Polygon);
        assert!(g.contains(-16.4955, -68.1332));
    }

    #[test]
    fn tracker_enter_exit_sequence_without_event_on_first_observation() {
        let fences = [polygon(9, &BLOCK, vec![])];
        let mut tr = GeofenceTracker::new();
        let out = (-16.4970, -68.1332);
        let inside = (-16.4955, -68.1332);
        assert!(
            tr.update(1, t("2026-12-11T15:00:00Z"), out.0, out.1, &fences)
                .is_empty()
        );
        assert_eq!(tr.state(1, 9), Some(false));
        let enter = tr.update(1, t("2026-12-11T15:01:00Z"), inside.0, inside.1, &fences);
        assert_eq!(
            enter,
            vec![GeofenceTransition {
                device_id: 1,
                geofence_id: 9,
                transition: Transition::Enter,
                time: t("2026-12-11T15:01:00Z"),
                lat: inside.0,
                lon: inside.1,
            }]
        );
        assert!(
            tr.update(1, t("2026-12-11T15:02:00Z"), inside.0, inside.1, &fences)
                .is_empty()
        );
        let exit = tr.update(1, t("2026-12-11T15:03:00Z"), out.0, out.1, &fences);
        assert_eq!(exit.len(), 1);
        assert_eq!(exit[0].transition, Transition::Exit);
        let ev = exit[0].to_event();
        assert_eq!(ev.event_type, EventType::GeofenceExit);
        assert_eq!(ev.details, serde_json::json!({"geofence_id": 9}));
        assert_eq!((ev.lat, ev.lon), (Some(out.0), Some(out.1)));

        // First observation inside: no event either.
        let mut tr2 = GeofenceTracker::new();
        assert!(
            tr2.update(1, t("2026-12-11T15:00:00Z"), inside.0, inside.1, &fences)
                .is_empty()
        );
        assert_eq!(tr2.state(1, 9), Some(true));
    }

    #[test]
    fn tracker_respects_device_ids() {
        let fences = [polygon(1, &BLOCK, vec![2]), polygon(2, &BLOCK, vec![])];
        assert!(fences[0].applies_to(2));
        assert!(!fences[0].applies_to(1));
        assert!(fences[1].applies_to(1));
        let mut tr = GeofenceTracker::new();
        tr.update(1, t("2026-12-11T15:00:00Z"), -16.4970, -68.1332, &fences);
        let ev = tr.update(1, t("2026-12-11T15:01:00Z"), -16.4955, -68.1332, &fences);
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].geofence_id, 2);
        assert_eq!(tr.state(1, 1), None);
    }

    #[test]
    fn tracker_restored_state_and_forget() {
        let fences = [polygon(4, &BLOCK, vec![])];
        let mut tr = GeofenceTracker::new();
        tr.set_state(1, 4, true);
        let ev = tr.update(1, t("2026-12-11T15:00:00Z"), -16.4970, -68.1332, &fences);
        assert_eq!(ev[0].transition, Transition::Exit);
        tr.forget_geofence(4);
        assert_eq!(tr.state(1, 4), None);
        assert!(
            tr.update(1, t("2026-12-11T15:01:00Z"), -16.4955, -68.1332, &fences)
                .is_empty()
        );
    }
}
