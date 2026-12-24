-- Navigation events (odd/tasks/navigation-events.md, T1 / L4): fleet-wide thresholds in the
-- settings row and the computed event types. The existing settings row gets the defaults.

ALTER TABLE settings
    ADD COLUMN harsh_accel_kmh_per_s      INTEGER NOT NULL DEFAULT 8
        CHECK (harsh_accel_kmh_per_s BETWEEN 1 AND 50),
    ADD COLUMN harsh_brake_kmh_per_s      INTEGER NOT NULL DEFAULT 10
        CHECK (harsh_brake_kmh_per_s BETWEEN 1 AND 50),
    ADD COLUMN stop_speed_kmh             INTEGER NOT NULL DEFAULT 3
        CHECK (stop_speed_kmh BETWEEN 0 AND 20),
    ADD COLUMN min_stop_minutes           INTEGER NOT NULL DEFAULT 3
        CHECK (min_stop_minutes BETWEEN 1 AND 120),
    ADD COLUMN idle_minutes               INTEGER NOT NULL DEFAULT 5
        CHECK (idle_minutes BETWEEN 1 AND 240),
    ADD COLUMN continuous_driving_minutes INTEGER NOT NULL DEFAULT 240
        CHECK (continuous_driving_minutes BETWEEN 15 AND 720),
    -- 0 disables the maintenance event.
    ADD COLUMN maintenance_interval_km    INTEGER NOT NULL DEFAULT 5000
        CHECK (maintenance_interval_km BETWEEN 0 AND 100000);

-- The column CHECK of 0001 is named events_type_check by PostgreSQL.
ALTER TABLE events DROP CONSTRAINT events_type_check;
ALTER TABLE events ADD CONSTRAINT events_type_check CHECK (type IN (
    'sos', 'power_cut', 'vibration', 'acc_on', 'acc_off', 'low_battery',
    'external_low_voltage', 'removal', 'harsh_acceleration', 'harsh_braking',
    'jammer', 'overspeed', 'geofence_enter', 'geofence_exit', 'device_online',
    'device_offline', 'fuel_cut', 'fuel_restore', 'other',
    'trip_start', 'trip_end', 'idle', 'continuous_driving', 'maintenance_due'));
