//! Scripted routes: a closed loop of waypoints, interpolated by distance.

use crate::SimError;

const EARTH_RADIUS_M: f64 = 6_371_000.0;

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

/// A closed loop of `(latitude, longitude)` waypoints.
#[derive(Debug, Clone, PartialEq)]
pub struct Route {
    points: Vec<(f64, f64)>,
    /// Cumulative distance at the start of each segment, plus the total at the end.
    cumulative: Vec<f64>,
}

fn haversine_m(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (lat1, lat2) = (a.0.to_radians(), b.0.to_radians());
    let dlat = lat2 - lat1;
    let dlon = (b.1 - a.1).to_radians();
    let h = (dlat / 2.0).sin().powi(2) + lat1.cos() * lat2.cos() * (dlon / 2.0).sin().powi(2);
    2.0 * EARTH_RADIUS_M * h.sqrt().asin()
}

fn bearing_deg(a: (f64, f64), b: (f64, f64)) -> u16 {
    let (lat1, lat2) = (a.0.to_radians(), b.0.to_radians());
    let dlon = (b.1 - a.1).to_radians();
    let y = dlon.sin() * lat2.cos();
    let x = lat1.cos() * lat2.sin() - lat1.sin() * lat2.cos() * dlon.cos();
    (y.atan2(x).to_degrees().rem_euclid(360.0).round() as u16) % 360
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
        Ok(Route { points, cumulative })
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

    /// Loop length in metres.
    pub fn length_m(&self) -> f64 {
        self.cumulative.last().copied().unwrap_or(0.0)
    }

    /// Distance from `distance_m` to the end of its segment and the turn there, in degrees
    /// (0..=180) between this segment's heading and the next one's.
    pub(crate) fn next_turn(&self, distance_m: f64) -> (f64, u16) {
        let here = self.position_at(distance_m);
        let d = distance_m.rem_euclid(self.length_m());
        let end = self.cumulative.get(here.segment + 1).copied().unwrap_or(d);
        let next_start = self
            .cumulative
            .get(here.segment + 1)
            .copied()
            .unwrap_or(0.0);
        let next = self.position_at(next_start + 0.01);
        let diff = (i32::from(next.course) - i32::from(here.course)).rem_euclid(360);
        let turn = u16::try_from(diff.min(360 - diff)).unwrap_or(0);
        ((end - d).max(0.0), turn)
    }

    /// Position after travelling `distance_m` from the first waypoint (wraps around).
    pub fn position_at(&self, distance_m: f64) -> RoutePoint {
        let d = distance_m.rem_euclid(self.length_m());
        let segment = self
            .cumulative
            .windows(2)
            .position(|w| d < w.get(1).copied().unwrap_or(f64::MAX))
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
