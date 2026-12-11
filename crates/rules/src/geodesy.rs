//! Small WGS84 helpers: haversine distance and coordinate validity.

/// Mean Earth radius in metres (IUGG).
pub const EARTH_RADIUS_M: f64 = 6_371_008.8;

/// Great-circle distance in metres between two WGS84 points (degrees).
///
/// Never panics; non-finite input yields a non-finite result.
pub fn haversine_m(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let (phi1, phi2) = (lat1.to_radians(), lat2.to_radians());
    let dphi = (lat2 - lat1).to_radians();
    let dlambda = (lon2 - lon1).to_radians();
    let a = (dphi / 2.0).sin().powi(2) + phi1.cos() * phi2.cos() * (dlambda / 2.0).sin().powi(2);
    // Rounding can push `a` slightly outside [0, 1]; clamp keeps sqrt and atan2 defined.
    let a = a.clamp(0.0, 1.0);
    2.0 * EARTH_RADIUS_M * a.sqrt().atan2((1.0 - a).sqrt())
}

/// `true` when the point is finite, inside the WGS84 range and not the `(0, 0)` "no fix"
/// placeholder.
pub fn is_valid_coordinate(lat: f64, lon: f64) -> bool {
    lat.is_finite()
        && lon.is_finite()
        && (-90.0..=90.0).contains(&lat)
        && (-180.0..=180.0).contains(&lon)
        && !(lat == 0.0 && lon == 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn haversine_known_distances() {
        assert_eq!(haversine_m(-16.5, -68.15, -16.5, -68.15), 0.0);
        // One degree of latitude ≈ 111.195 km.
        let d = haversine_m(-16.0, -68.0, -17.0, -68.0);
        assert!((d - 111_195.0).abs() < 10.0, "{d}");
        // La Paz → Santa Cruz de la Sierra ≈ 550 km.
        let d = haversine_m(-16.5, -68.15, -17.78, -63.18);
        assert!((540_000.0..560_000.0).contains(&d), "{d}");
    }

    #[test]
    fn coordinate_validity() {
        assert!(is_valid_coordinate(-16.5, -68.15));
        assert!(is_valid_coordinate(90.0, 180.0));
        assert!(!is_valid_coordinate(0.0, 0.0));
        assert!(!is_valid_coordinate(90.01, 0.0));
        assert!(!is_valid_coordinate(-16.5, -180.01));
        assert!(!is_valid_coordinate(f64::NAN, -68.15));
        assert!(!is_valid_coordinate(-16.5, f64::INFINITY));
    }
}
