//! Scripted routes: a closed loop of waypoints, interpolated by distance.

use crate::SimError;

const EARTH_RADIUS_M: f64 = 6_371_000.0;
/// A waypoint belongs to a real turn when the heading over this distance before it and the
/// heading over this distance after it differ by at least [`TURN_MIN_DEG`]. The window spans
/// several points of a dense road polyline, so small bends between them are not turns.
const TURN_WINDOW_M: f64 = 20.0;
/// Smallest heading change (degrees) of a real turn.
const TURN_MIN_DEG: f64 = 30.0;

/// A point on the route with the heading of the current segment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RoutePoint {
    /// Degrees, negative south.
    pub latitude: f64,
    /// Degrees, negative west.
    pub longitude: f64,
    /// Heading in degrees clockwise from north (0..360).
    pub course: u16,
    /// Index of the segment the point lies on.
    pub segment: usize,
}

/// A real turn: a run of consecutive waypoints, each turning by [`TURN_MIN_DEG`] or more
/// within [`TURN_WINDOW_M`] (a corner, or every waypoint of a roundabout).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Turn {
    /// Distance along the loop of its first waypoint.
    start: f64,
    /// Distance along the loop of its last waypoint (may exceed the loop length).
    end: f64,
    /// Largest heading change, degrees (0..=180).
    degrees: u16,
}

/// A closed loop of `(latitude, longitude)` waypoints.
#[derive(Debug, Clone, PartialEq)]
pub struct Route {
    points: Vec<(f64, f64)>,
    /// Cumulative distance at the start of each segment, plus the total at the end.
    cumulative: Vec<f64>,
    /// Real turns, in loop order.
    turns: Vec<Turn>,
}

fn haversine_m(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (lat1, lat2) = (a.0.to_radians(), b.0.to_radians());
    let dlat = lat2 - lat1;
    let dlon = (b.1 - a.1).to_radians();
    let h = (dlat / 2.0).sin().powi(2) + lat1.cos() * lat2.cos() * (dlon / 2.0).sin().powi(2);
    2.0 * EARTH_RADIUS_M * h.sqrt().asin()
}

fn bearing_f64(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (lat1, lat2) = (a.0.to_radians(), b.0.to_radians());
    let dlon = (b.1 - a.1).to_radians();
    let y = dlon.sin() * lat2.cos();
    let x = lat1.cos() * lat2.sin() - lat1.sin() * lat2.cos() * dlon.cos();
    y.atan2(x).to_degrees().rem_euclid(360.0)
}

fn bearing_deg(a: (f64, f64), b: (f64, f64)) -> u16 {
    (bearing_f64(a, b).round() as u16) % 360
}

impl Route {
    /// A loop through the given waypoints (at least 2, finite coordinates). The last point
    /// connects back to the first.
    pub fn new(points: Vec<(f64, f64)>) -> Result<Self, SimError> {
        if points.len() < 2
            || points
                .iter()
                .any(|(la, lo)| !la.is_finite() || !lo.is_finite())
        {
            return Err(SimError::Config(
                "a route needs at least 2 finite waypoints".into(),
            ));
        }
        let mut cumulative = Vec::with_capacity(points.len() + 1);
        let mut total = 0.0;
        for (i, a) in points.iter().enumerate() {
            cumulative.push(total);
            let b = points.get(i + 1).or(points.first()).copied().unwrap_or(*a);
            total += haversine_m(*a, b);
        }
        cumulative.push(total);
        if total <= 0.0 {
            return Err(SimError::Config("route has zero length".into()));
        }
        let mut route = Route {
            points,
            cumulative,
            turns: Vec::new(),
        };
        route.turns = route.find_turns();
        Ok(route)
    }

    /// Groups the waypoints that turn by [`TURN_MIN_DEG`] or more within [`TURN_WINDOW_M`]
    /// into runs of consecutive waypoints (wrapping around the loop).
    fn find_turns(&self) -> Vec<Turn> {
        let n = self.points.len();
        let len = self.length_m();
        let turning: Vec<Option<f64>> = (0..n)
            .map(|i| {
                let s = self.cumulative.get(i).copied().unwrap_or(0.0);
                let here = self.points.get(i).copied().unwrap_or((0.0, 0.0));
                let before = self.position_at(s - TURN_WINDOW_M);
                let after = self.position_at(s + TURN_WINDOW_M);
                let diff = (bearing_f64(here, (after.latitude, after.longitude))
                    - bearing_f64((before.latitude, before.longitude), here))
                .rem_euclid(360.0);
                let degrees = diff.min(360.0 - diff);
                (degrees >= TURN_MIN_DEG).then_some(degrees)
            })
            .collect();
        let Some(first_straight) = turning.iter().position(Option::is_none) else {
            // Every waypoint turns: one turn covering the whole loop.
            let degrees = turning.iter().flatten().fold(0.0, |m: f64, d| m.max(*d));
            return vec![Turn {
                start: 0.0,
                end: len,
                degrees: degrees.round() as u16,
            }];
        };
        let mut turns = Vec::new();
        let mut current: Option<Turn> = None;
        for k in 1..=n {
            let i = (first_straight + k) % n;
            // Distance along the loop, unwrapped past the end for runs that cross the start.
            let s = self.cumulative.get(i).copied().unwrap_or(0.0)
                + if first_straight + k >= n { len } else { 0.0 };
            match (turning.get(i).copied().flatten(), current.as_mut()) {
                (Some(d), Some(turn)) => {
                    turn.end = s;
                    turn.degrees = turn.degrees.max(d.round() as u16);
                }
                (Some(d), None) => {
                    current = Some(Turn {
                        start: s,
                        end: s,
                        degrees: d.round() as u16,
                    });
                }
                (None, _) => turns.extend(current.take()),
            }
        }
        turns.extend(current);
        for turn in &mut turns {
            if turn.start >= len {
                turn.start -= len;
                turn.end -= len;
            }
        }
        turns
    }

    /// Default loop through central La Paz, Bolivia (Plaza Murillo, El Prado,
    /// Av. Arce, San Jorge, Sopocachi, Av. Ecuador). Every point is south and west.
    pub fn la_paz() -> Self {
        let points = vec![
            (-16.4958, -68.1334), // Plaza Murillo
            (-16.4990, -68.1330), // Av. Camacho
            (-16.5040, -68.1300), // El Prado
            (-16.5080, -68.1270), // Plaza del Estudiante
            (-16.5125, -68.1240), // Av. Arce
            (-16.5180, -68.1210), // San Jorge
            (-16.5150, -68.1290), // Av. 20 de Octubre
            (-16.5090, -68.1335), // Plaza Abaroa
            (-16.5030, -68.1370), // Av. Ecuador
            (-16.4985, -68.1375), // back towards the centre
        ];
        Route::new(points).unwrap_or_else(|_| unreachable!("static La Paz route is valid"))
    }

    /// Waypoints of the loop, in driving order (the last one connects back to the first).
    pub fn points(&self) -> &[(f64, f64)] {
        &self.points
    }

    /// Loop length in metres.
    pub fn length_m(&self) -> f64 {
        self.cumulative.last().copied().unwrap_or(0.0)
    }

    /// Distance from `distance_m` to the next real turn (0 while in one) and its heading
    /// change in degrees (30..=180). A real turn is a run of waypoints where the road heading
    /// 20 m before and 20 m after differs by 30 degrees or more: a corner or a roundabout,
    /// not a small bend of a dense road polyline. `(INFINITY, 0)` on a loop without turns.
    pub(crate) fn next_turn(&self, distance_m: f64) -> (f64, u16) {
        let len = self.length_m();
        let d = distance_m.rem_euclid(len);
        self.turns
            .iter()
            .map(|turn| {
                let into = (d - turn.start).rem_euclid(len);
                let ahead = if into <= turn.end - turn.start {
                    0.0
                } else {
                    len - into
                };
                (ahead, turn.degrees)
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .unwrap_or((f64::INFINITY, 0))
    }

    /// Position after travelling `distance_m` from the first waypoint (wraps around).
    pub fn position_at(&self, distance_m: f64) -> RoutePoint {
        let d = distance_m.rem_euclid(self.length_m());
        // First segment whose end lies beyond `d` (the cumulative distances never decrease).
        let segment = Some(
            self.cumulative
                .get(1..)
                .unwrap_or_default()
                .partition_point(|end| *end <= d),
        )
        .filter(|i| *i < self.points.len())
        .unwrap_or(0);
        let start = self.cumulative.get(segment).copied().unwrap_or(0.0);
        let end = self.cumulative.get(segment + 1).copied().unwrap_or(start);
        let a = self.points.get(segment).copied().unwrap_or((0.0, 0.0));
        let b = self
            .points
            .get(segment + 1)
            .or(self.points.first())
            .copied()
            .unwrap_or(a);
        let t = if end > start {
            (d - start) / (end - start)
        } else {
            0.0
        };
        RoutePoint {
            latitude: a.0 + (b.0 - a.0) * t,
            longitude: a.1 + (b.1 - a.1) * t,
            course: bearing_deg(a, b),
            segment,
        }
    }
}
