//! The `fleet` scenario: 10 vehicles driving in Santa Cruz de la Sierra, Bolivia, one
//! behavior each, so that every computed navigation event of the server fires with its
//! default threshold (harsh acceleration 8 and braking 10 km/h per second, idle 5 min,
//! stops of 3 min, continuous driving, maintenance every 5,000 km, overspeed).
//!
//! Local tooling only: the IMEIs below are registered by hand against a local server with
//! `crates/simulator/fleet.csv` and `deploy/register-devices.sh`; nothing here is product
//! data.
//!
//! [`VehicleSim`] is the deterministic motion model (fixed seed, simulated clock, one physics
//! step per second). It emits V3 (`0x22`) positions: every `report_secs` seconds (upload mode
//! 0), when the heading changes by 30 degrees or more while moving (mode 2) and when ACC
//! changes (mode 3). Mileage is the odometer, accumulated from the distance travelled.

use gt06::{DateTime, GpsInfo, Lbs, Packet, UploadMode};

use crate::{Route, SimError};

/// What a vehicle of the fleet does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Behavior {
    /// Drives a ring at 40-55 km/h with short traffic-light stops; parks (ACC off) for 5 min
    /// after about 20 min of driving.
    Commuter,
    /// Drives the 4th ring with bursts above 80 km/h.
    Speeding,
    /// Brakes hard (about 18 km/h per second) to a stop and pulls away hard (about 15 km/h per
    /// second) every few minutes.
    Harsh,
    /// Stops with the engine on (ACC on, speed 0) for 7 minutes between short drives.
    Idle,
    /// Delivery van: drives about 4 minutes, then stops with ACC off for 4-5 minutes.
    Delivery,
    /// Drives for hours with only short traffic-light stops.
    LongDriver,
    /// Starts at an odometer of 4,990 km and drives on, crossing 5,000 km.
    Maintenance,
    /// Loses coverage for 2 minutes out of every 6, buffering positions that are re-uploaded.
    Offline,
    /// Parked with ACC off; reports the same position.
    Parked,
}

/// One vehicle of the fleet scenario (one row of `crates/simulator/fleet.csv`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FleetVehicle {
    /// 15-digit IMEI with a valid Luhn check digit.
    pub imei: &'static str,
    /// Vehicle name (CSV `name`).
    pub name: &'static str,
    /// Plate (CSV `plate`).
    pub plate: &'static str,
    /// What it does.
    pub behavior: Behavior,
}

const fn vehicle(
    imei: &'static str,
    name: &'static str,
    plate: &'static str,
    behavior: Behavior,
) -> FleetVehicle {
    FleetVehicle {
        imei,
        name,
        plate,
        behavior,
    }
}

/// The 10 vehicles, in CSV order.
pub const VEHICLES: [FleetVehicle; 10] = [
    vehicle(
        "861900000000017",
        "SIM 01 Normal 2do anillo",
        "SIM-01",
        Behavior::Commuter,
    ),
    vehicle(
        "861900000000025",
        "SIM 02 Normal Av. Brasil",
        "SIM-02",
        Behavior::Commuter,
    ),
    vehicle(
        "861900000000033",
        "SIM 03 Exceso de velocidad",
        "SIM-03",
        Behavior::Speeding,
    ),
    vehicle(
        "861900000000041",
        "SIM 04 Conducción brusca",
        "SIM-04",
        Behavior::Harsh,
    ),
    vehicle(
        "861900000000058",
        "SIM 05 Ralentí",
        "SIM-05",
        Behavior::Idle,
    ),
    vehicle(
        "861900000000066",
        "SIM 06 Reparto",
        "SIM-06",
        Behavior::Delivery,
    ),
    vehicle(
        "861900000000074",
        "SIM 07 Conducción continua",
        "SIM-07",
        Behavior::LongDriver,
    ),
    vehicle(
        "861900000000082",
        "SIM 08 Mantenimiento 5000 km",
        "SIM-08",
        Behavior::Maintenance,
    ),
    vehicle(
        "861900000000090",
        "SIM 09 Sin cobertura",
        "SIM-09",
        Behavior::Offline,
    ),
    vehicle(
        "861900000000108",
        "SIM 10 Estacionado",
        "SIM-10",
        Behavior::Parked,
    ),
];

/// Odometer at start, km.
const START_ODOMETER_KM: [f64; 10] = [
    18_420.0, 26_310.0, 41_870.0, 33_050.0, 12_640.0, 57_230.0, 88_910.0, 4_990.0, 21_480.0,
    9_760.0,
];

/// Plaza 24 de Septiembre, centre of Santa Cruz de la Sierra.
const CENTRE: (f64, f64) = (-17.7834, -63.1821);
const KM_PER_DEG_LAT: f64 = 111.2;

/// Normal driving limits, km/h per second (the speed test allows about 7).
const NORMAL_ACCEL: f64 = 3.0;
const NORMAL_BRAKE: f64 = 5.0;
/// Deceleration planned before a corner (below [`NORMAL_BRAKE`] to leave margin).
const PLAN_BRAKE: f64 = 3.0;
/// Harsh manoeuvres of [`Behavior::Harsh`], well above the 8 / 10 km/h/s defaults.
const HARSH_ACCEL: f64 = 15.0;
const HARSH_BRAKE: f64 = 18.0;
/// Speed reached by a harsh pull-away.
const HARSH_TOP: f64 = 60.0;
/// Speed through a corner of 30 degrees or more.
const CORNER_KMH: f64 = 30.0;
/// Heading change (degrees) that triggers an upload-mode-2 point.
const HEADING_CHANGE_DEG: i32 = 30;
/// [`Behavior::Offline`]: seconds in coverage, then out of coverage, per cycle.
const ONLINE_SECS: u64 = 240;
const OFFLINE_SECS: u64 = 120;
/// [`Behavior::Commuter`]: driving seconds before parking.
const COMMUTE_SECS: u64 = 1_200;
/// Bolivia.
const MCC_BOLIVIA: u16 = 736;

/// Approximate ring road (anillo) around the centre: an octagon of `radius_km`.
fn ring(radius_km: f64) -> Vec<(f64, f64)> {
    let km_per_deg_lon = KM_PER_DEG_LAT * CENTRE.0.to_radians().cos();
    (0..8)
        .map(|k| {
            let a = (f64::from(k) * 45.0 + 22.5).to_radians();
            (
                CENTRE.0 + radius_km * a.cos() / KM_PER_DEG_LAT,
                CENTRE.1 + radius_km * a.sin() / km_per_deg_lon,
            )
        })
        .collect()
}

/// Route of vehicle `index`: rings and radial avenues of Santa Cruz (approximate).
fn route(index: usize) -> Result<Route, SimError> {
    let points = match index {
        // 2do anillo.
        0 => ring(2.0),
        // Plaza → Av. Brasil → 4to anillo → Av. Alemana → Av. Busch.
        1 => vec![
            (-17.7834, -63.1821),
            (-17.7840, -63.1720),
            (-17.7850, -63.1560),
            (-17.7850, -63.1400),
            (-17.7620, -63.1460),
            (-17.7500, -63.1550),
            (-17.7700, -63.1680),
            (-17.7760, -63.1760),
        ],
        // 4to anillo: long straight stretches for the speeding bursts.
        2 => ring(4.5),
        // 3er anillo.
        3 => ring(3.2),
        // Casco viejo blocks around the plaza.
        4 | 9 => vec![
            (-17.7790, -63.1870),
            (-17.7790, -63.1770),
            (-17.7880, -63.1770),
            (-17.7880, -63.1870),
        ],
        // Equipetrol: Av. San Martín → 4to anillo → Av. Banzer → 2do anillo.
        5 => vec![
            (-17.7700, -63.1950),
            (-17.7550, -63.2050),
            (-17.7450, -63.1920),
            (-17.7660, -63.1860),
        ],
        // North: Av. Cristo Redentor → 6to anillo → Av. Alemana → 2do anillo.
        6 => vec![
            (-17.7650, -63.1800),
            (-17.7450, -63.1780),
            (-17.7250, -63.1720),
            (-17.7330, -63.1450),
            (-17.7500, -63.1550),
            (-17.7700, -63.1680),
        ],
        // South: Av. Grigotá → 4to anillo → Av. Santos Dumont → 2do anillo.
        7 => vec![
            (-17.7920, -63.1870),
            (-17.8150, -63.2000),
            (-17.8250, -63.1750),
            (-17.8000, -63.1780),
            (-17.7930, -63.1810),
        ],
        // West: Av. Roca y Coronado → 4to anillo → 2do anillo → Av. San Martín.
        _ => vec![
            (-17.7840, -63.2000),
            (-17.7830, -63.2250),
            (-17.7620, -63.2190),
            (-17.7700, -63.1950),
        ],
    };
    Route::new(points)
}

/// Report interval of the fleet scenario for a configured interval: whole seconds, at least
/// one (shorter intervals compress time: one simulated second per tick).
pub fn report_secs(interval: std::time::Duration) -> u32 {
    u32::try_from(interval.as_secs()).unwrap_or(u32::MAX).max(1)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Halt {
    /// Traffic light: ACC on, under a minute.
    Light,
    /// Engine idling: ACC on.
    Idle,
    /// Parked: ACC off.
    Park,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Drive { until: u64 },
    Stopping { halt: Halt, secs: u64 },
    Halted { halt: Halt, until: u64 },
    HarshBrake,
    HarshHold { until: u64 },
    HarshAccel,
    Parked,
}

/// Deterministic motion model of one fleet vehicle.
#[derive(Debug, Clone)]
pub struct VehicleSim {
    index: usize,
    behavior: Behavior,
    route: Route,
    report_secs: u32,
    start: i64,
    /// Simulated seconds since `start`.
    t: u64,
    rng: u64,
    distance_m: f64,
    odometer_m: f64,
    speed_kmh: f64,
    acc: bool,
    phase: Phase,
    cruise_kmh: f64,
    cruise_until: u64,
    fast: bool,
    driven_secs: u64,
    last_course: Option<u16>,
    reported_last_step: bool,
}

impl VehicleSim {
    /// Vehicle `index` of [`VEHICLES`], seeded with `seed`, reporting every `report_secs`
    /// seconds (at least 1) of a simulated clock that starts at unix time `start`.
    pub fn new(index: usize, seed: u64, report_secs: u32, start: i64) -> Result<Self, SimError> {
        let v = VEHICLES
            .get(index)
            .ok_or_else(|| SimError::Config(format!("fleet has no vehicle {index}")))?;
        DateTime::from_unix(start)
            .map_err(|e| SimError::Config(format!("start time {start}: {e}")))?;
        if report_secs == 0 {
            return Err(SimError::Config("report_secs must be at least 1".into()));
        }
        let route = route(index)?;
        let mut sim = VehicleSim {
            index,
            behavior: v.behavior,
            report_secs,
            start,
            t: 0,
            rng: (seed ^ (index as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15)) | 1,
            distance_m: 0.0,
            odometer_m: START_ODOMETER_KM.get(index).copied().unwrap_or(0.0) * 1000.0,
            speed_kmh: 0.0,
            acc: v.behavior != Behavior::Parked,
            phase: Phase::Parked,
            cruise_kmh: 0.0,
            cruise_until: 0,
            fast: false,
            driven_secs: 0,
            last_course: None,
            reported_last_step: false,
            route,
        };
        let offset = (index as f64 * 0.618_033_988_75 + (sim.rand() % 1000) as f64 / 1000.0)
            .fract()
            * sim.route.length_m();
        sim.distance_m = offset;
        if sim.behavior != Behavior::Parked {
            sim.phase = Phase::Drive {
                until: sim.drive_secs(),
            };
            sim.new_cruise();
        }
        Ok(sim)
    }

    /// Behavior of this vehicle.
    pub fn behavior(&self) -> Behavior {
        self.behavior
    }

    /// ACC (ignition) state.
    pub fn acc(&self) -> bool {
        self.acc
    }

    /// False while the vehicle is out of coverage ([`Behavior::Offline`] only): positions
    /// produced meanwhile carry `reupload = true` and must be buffered until it is back.
    pub fn in_coverage(&self) -> bool {
        self.behavior != Behavior::Offline || self.t % (ONLINE_SECS + OFFLINE_SECS) < ONLINE_SECS
    }

    /// Advances `secs` simulated seconds and returns the V3 positions reported meanwhile, in
    /// device-time order. With `fuel_cut` the vehicle slows down to a stop.
    pub fn advance(&mut self, secs: u32, fuel_cut: bool) -> Vec<Packet> {
        (0..secs).filter_map(|_| self.step(fuel_cut)).collect()
    }

    fn rand(&mut self) -> u64 {
        // xorshift64
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng = x;
        x
    }

    fn between(&mut self, lo: u64, hi: u64) -> u64 {
        lo + self.rand() % (hi - lo + 1)
    }

    /// Seconds until the next planned stop, from now.
    fn drive_secs(&mut self) -> u64 {
        let secs = match self.behavior {
            Behavior::Commuter => self.between(150, 270),
            Behavior::Idle => 300,
            Behavior::Delivery => self.between(200, 260),
            Behavior::Harsh => self.between(100, 140),
            _ => self.between(200, 360),
        };
        self.t + secs
    }

    fn new_cruise(&mut self) {
        let (kmh, secs) = match self.behavior {
            Behavior::Speeding => {
                self.fast = !self.fast;
                if self.fast {
                    (self.between(88, 97), 90)
                } else {
                    (self.between(50, 59), 120)
                }
            }
            Behavior::Commuter => (self.between(40, 54), self.between(30, 90)),
            Behavior::Harsh => (self.between(60, 63), self.between(30, 90)),
            Behavior::Idle => (self.between(35, 45), self.between(30, 90)),
            Behavior::Delivery => (self.between(30, 40), self.between(30, 90)),
            Behavior::LongDriver => (self.between(50, 59), self.between(30, 90)),
            Behavior::Maintenance => (self.between(45, 55), self.between(30, 90)),
            Behavior::Offline => (self.between(40, 50), self.between(30, 90)),
            Behavior::Parked => (0, u64::MAX / 2),
        };
        self.cruise_kmh = kmh as f64;
        self.cruise_until = self.t + secs;
    }

    /// Highest speed that still allows slowing down to [`CORNER_KMH`] before the next turn.
    fn corner_cap(&self) -> f64 {
        let (dist, turn) = self.route.next_turn(self.distance_m);
        if i32::from(turn) < HEADING_CHANGE_DEG {
            return f64::MAX;
        }
        let vc = CORNER_KMH / 3.6;
        let a = PLAN_BRAKE / 3.6;
        (vc * vc + 2.0 * a * dist).sqrt() * 3.6
    }

    fn update_phase(&mut self) {
        let t = self.t;
        match self.phase {
            Phase::Parked => {}
            Phase::Drive { until } => {
                if t >= self.cruise_until {
                    self.new_cruise();
                }
                if t < until {
                    return;
                }
                self.phase = match self.behavior {
                    Behavior::Harsh => {
                        let (dist, _) = self.route.next_turn(self.distance_m);
                        if self.reported_last_step && self.speed_kmh >= 55.0 && dist > 300.0 {
                            Phase::HarshBrake
                        } else {
                            return;
                        }
                    }
                    Behavior::Commuter if self.driven_secs >= COMMUTE_SECS => Phase::Stopping {
                        halt: Halt::Park,
                        secs: 300,
                    },
                    Behavior::Idle => Phase::Stopping {
                        halt: Halt::Idle,
                        secs: 420,
                    },
                    Behavior::Delivery => Phase::Stopping {
                        halt: Halt::Park,
                        secs: self.between(240, 300),
                    },
                    _ => Phase::Stopping {
                        halt: Halt::Light,
                        secs: self.between(20, 45),
                    },
                };
            }
            Phase::Stopping { halt, secs } => {
                if self.speed_kmh <= 0.0 {
                    if halt == Halt::Park {
                        self.acc = false;
                    }
                    self.phase = Phase::Halted {
                        halt,
                        until: t + secs,
                    };
                }
            }
            Phase::Halted { halt, until } => {
                if t >= until {
                    if halt == Halt::Park {
                        self.acc = true;
                        self.driven_secs = 0;
                    }
                    self.phase = Phase::Drive {
                        until: self.drive_secs(),
                    };
                    self.new_cruise();
                }
            }
            Phase::HarshBrake => {
                if self.speed_kmh <= 0.0 {
                    self.phase = Phase::HarshHold { until: t + 12 };
                }
            }
            Phase::HarshHold { until } => {
                let (dist, _) = self.route.next_turn(self.distance_m);
                if t >= until && self.reported_last_step && dist > 250.0 {
                    self.phase = Phase::HarshAccel;
                }
            }
            Phase::HarshAccel => {
                if self.speed_kmh >= HARSH_TOP {
                    self.phase = Phase::Drive {
                        until: self.drive_secs(),
                    };
                }
            }
        }
    }

    /// Target speed and the acceleration / braking limits (km/h per second) of this second.
    fn target(&self, fuel_cut: bool) -> (f64, f64, f64) {
        let (target, accel, brake) = match self.phase {
            Phase::Drive { .. } => (self.cruise_kmh, NORMAL_ACCEL, NORMAL_BRAKE),
            Phase::HarshAccel => (HARSH_TOP, HARSH_ACCEL, NORMAL_BRAKE),
            Phase::HarshBrake => (0.0, NORMAL_ACCEL, HARSH_BRAKE),
            Phase::Stopping { .. }
            | Phase::Halted { .. }
            | Phase::HarshHold { .. }
            | Phase::Parked => (0.0, NORMAL_ACCEL, NORMAL_BRAKE),
        };
        let target = if fuel_cut {
            0.0
        } else {
            target.min(self.corner_cap())
        };
        (target, accel, brake)
    }

    /// One simulated second; returns the position reported in it, if any.
    fn step(&mut self, fuel_cut: bool) -> Option<Packet> {
        self.t += 1;
        let prev_acc = self.acc;
        self.update_phase();
        let (target, accel, brake) = self.target(fuel_cut);
        let v0 = self.speed_kmh;
        let v1 = if target > v0 {
            (v0 + accel).min(target)
        } else {
            (v0 - brake).max(target).max(0.0)
        };
        self.speed_kmh = v1;
        let metres = (v0 + v1) / 2.0 / 3.6;
        self.distance_m += metres;
        self.odometer_m += metres;
        if matches!(self.phase, Phase::Drive { .. }) {
            self.driven_secs += 1;
        }

        let rp = self.route.position_at(self.distance_m);
        let speed = v1.round().clamp(0.0, 255.0) as u8;
        let upload_mode = if self.acc != prev_acc {
            Some(UploadMode::AccChange)
        } else if speed > 0
            && self.last_course.is_some_and(|c| {
                let diff = (i32::from(c) - i32::from(rp.course)).rem_euclid(360);
                diff.min(360 - diff) >= HEADING_CHANGE_DEG
            })
        {
            Some(UploadMode::HeadingChange)
        } else if self.t % u64::from(self.report_secs) == 0 {
            Some(UploadMode::Interval)
        } else {
            None
        };
        self.reported_last_step = upload_mode.is_some();
        let upload_mode = upload_mode?;
        self.last_course = Some(rp.course);

        let datetime = DateTime::from_unix(self.start + i64::try_from(self.t).unwrap_or(0))
            .unwrap_or(DateTime {
                year: 2000,
                month: 1,
                day: 1,
                hour: 0,
                minute: 0,
                second: 0,
            });
        let satellites = 7 + (self.rand() % 6) as u8;
        Some(Packet::LocationV3 {
            gps: GpsInfo {
                datetime,
                gps_info_len: 12,
                satellites,
                latitude: rp.latitude,
                longitude: rp.longitude,
                speed_kmh: speed,
                course: rp.course,
                fixed: true,
                differential: false,
            },
            lbs: Lbs {
                mcc: MCC_BOLIVIA,
                mnc: 2,
                lac: 0x0B00 + self.index as u16,
                cell_id: 0x2000 + rp.segment as u32,
            },
            acc: self.acc,
            upload_mode,
            reupload: !self.in_coverage(),
            mileage: (self.odometer_m / 1000.0) as u32,
        })
    }
}
