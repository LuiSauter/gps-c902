-- Fleet platform schema (plain PostgreSQL 14+, no extensions: decision D13).
-- All times are TIMESTAMPTZ and written as UTC by the application.

-- ---------------------------------------------------------------- users

CREATE TABLE users (
    id            BIGSERIAL PRIMARY KEY,
    username      TEXT        NOT NULL UNIQUE CHECK (length(username) BETWEEN 1 AND 64),
    password_hash TEXT        NOT NULL,
    role          TEXT        NOT NULL CHECK (role IN ('viewer', 'operator')),
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE sessions (
    id           BIGSERIAL PRIMARY KEY,
    token_hash   TEXT        NOT NULL UNIQUE,
    user_id      BIGINT      NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at   TIMESTAMPTZ NOT NULL,
    last_seen_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX sessions_user_id_idx ON sessions (user_id);
CREATE INDEX sessions_expires_at_idx ON sessions (expires_at);

-- ---------------------------------------------------------------- devices

CREATE TABLE devices (
    id                   BIGSERIAL PRIMARY KEY,
    imei                 TEXT        NOT NULL UNIQUE CHECK (imei ~ '^[0-9]{15}$'),
    name                 TEXT        NOT NULL DEFAULT '',
    plate                TEXT        NOT NULL DEFAULT '',
    sim_phone            TEXT        NOT NULL DEFAULT '',
    iccid                TEXT,
    imsi                 TEXT,
    operator             TEXT        NOT NULL DEFAULT '',
    notes                TEXT        NOT NULL DEFAULT '',
    -- Default ConfigProfile (docs/api.md); must equal ConfigProfile::default() in Rust.
    profile              JSONB       NOT NULL DEFAULT '{
        "timer_acc_on_secs": 10,
        "timer_acc_off_secs": 300,
        "alarms": {
            "vibration": {"enabled": true, "mode": "gprs"},
            "power_cut": {"enabled": true, "mode": "gprs"},
            "acc_on":    {"enabled": true, "mode": "gprs"},
            "acc_off":   {"enabled": true, "mode": "gprs"},
            "sos":       {"enabled": true, "mode": "gprs"}
        },
        "center_numbers": [],
        "v3_protocol": true,
        "ext_voltage_report": true,
        "iccid_report": true,
        "jammer": false,
        "timezone": "W,4,0",
        "overspeed_kmh": 80
    }'::jsonb CHECK (jsonb_typeof(profile) = 'object'),
    profile_updated_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    profile_applied_at   TIMESTAMPTZ,
    online               BOOLEAN     NOT NULL DEFAULT false,
    last_seen_at         TIMESTAMPTZ,
    last_login_at        TIMESTAMPTZ,
    firmware_version     TEXT,
    -- Latest 0x94 external voltage report; merged into the latest status read.
    external_voltage     DOUBLE PRECISION,
    external_voltage_at  TIMESTAMPTZ,
    created_at           TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Unknown IMEIs: still ACKed by the gateway, never devices.
CREATE TABLE quarantine (
    imei         TEXT        PRIMARY KEY,
    first_seen   TIMESTAMPTZ NOT NULL,
    last_seen    TIMESTAMPTZ NOT NULL,
    packet_count BIGINT      NOT NULL DEFAULT 1 CHECK (packet_count >= 0),
    remote_addr  TEXT
);
CREATE INDEX quarantine_last_seen_idx ON quarantine (last_seen);

-- ---------------------------------------------------------------- raw traffic

-- Every frame in or out. Deliberately not linked to devices: raw data of
-- quarantined or deleted devices is kept for reprocessing and migration (S4).
CREATE TABLE raw_packets (
    id          BIGSERIAL PRIMARY KEY,
    imei        TEXT,
    received_at TIMESTAMPTZ NOT NULL,
    remote_addr TEXT,
    direction   TEXT        NOT NULL CHECK (direction IN ('in', 'out')),
    bytes       BYTEA       NOT NULL,
    decoded     BOOLEAN     NOT NULL DEFAULT false,
    error       TEXT
);
CREATE INDEX raw_packets_imei_received_at_idx ON raw_packets (imei, received_at);
-- Retention deletes and reprocess keyset pagination on (received_at, id).
CREATE INDEX raw_packets_received_at_id_idx ON raw_packets (received_at, id);

-- ---------------------------------------------------------------- positions

CREATE TABLE positions (
    id          BIGSERIAL PRIMARY KEY,
    device_id   BIGINT           NOT NULL REFERENCES devices (id) ON DELETE CASCADE,
    device_time TIMESTAMPTZ      NOT NULL,
    server_time TIMESTAMPTZ      NOT NULL,
    lat         DOUBLE PRECISION NOT NULL CHECK (lat BETWEEN -90 AND 90),
    lon         DOUBLE PRECISION NOT NULL CHECK (lon BETWEEN -180 AND 180),
    speed_kmh   SMALLINT         NOT NULL CHECK (speed_kmh >= 0),
    course      SMALLINT         NOT NULL CHECK (course BETWEEN 0 AND 360),
    satellites  SMALLINT         NOT NULL CHECK (satellites >= 0),
    valid_fix   BOOLEAN          NOT NULL,
    source      TEXT             NOT NULL CHECK (source IN ('gps', 'lbs')),
    acc         BOOLEAN,
    mileage_km  DOUBLE PRECISION,
    reupload    BOOLEAN          NOT NULL DEFAULT false,
    upload_mode SMALLINT,
    mcc         INTEGER,
    mnc         INTEGER,
    lac         INTEGER,
    cell_id     BIGINT,
    address     TEXT,
    serial      INTEGER          NOT NULL CHECK (serial BETWEEN 0 AND 65535),
    -- Idempotency key (replays and reprocessing). Its index also serves
    -- range reads and "latest per device" on (device_id, device_time).
    CONSTRAINT positions_idempotency_key UNIQUE (device_id, device_time, serial)
);

-- ---------------------------------------------------------------- status

CREATE TABLE device_status (
    id               BIGSERIAL PRIMARY KEY,
    device_id        BIGINT      NOT NULL REFERENCES devices (id) ON DELETE CASCADE,
    time             TIMESTAMPTZ NOT NULL,
    acc              BOOLEAN     NOT NULL,
    fuel_cut         BOOLEAN     NOT NULL,
    charging         BOOLEAN     NOT NULL,
    gps_tracking     BOOLEAN     NOT NULL,
    armed            BOOLEAN     NOT NULL,
    battery_level    SMALLINT    NOT NULL CHECK (battery_level BETWEEN 0 AND 6),
    gsm_level        SMALLINT    NOT NULL CHECK (gsm_level BETWEEN 0 AND 4),
    external_voltage DOUBLE PRECISION,
    alarm_code       SMALLINT
);
-- Idempotency for replays (same packet time and alarm) and the latest-status read.
CREATE UNIQUE INDEX device_status_idempotency_idx
    ON device_status (device_id, time, (COALESCE(alarm_code, -1)));

-- ---------------------------------------------------------------- events

CREATE TABLE events (
    id              BIGSERIAL PRIMARY KEY,
    device_id       BIGINT           NOT NULL REFERENCES devices (id) ON DELETE CASCADE,
    time            TIMESTAMPTZ      NOT NULL,
    type            TEXT             NOT NULL CHECK (type IN (
                        'sos', 'power_cut', 'vibration', 'acc_on', 'acc_off', 'low_battery',
                        'external_low_voltage', 'removal', 'harsh_acceleration', 'harsh_braking',
                        'jammer', 'overspeed', 'geofence_enter', 'geofence_exit', 'device_online',
                        'device_offline', 'fuel_cut', 'fuel_restore', 'other')),
    severity        TEXT             NOT NULL CHECK (severity IN ('critical', 'warning', 'info')),
    lat             DOUBLE PRECISION CHECK (lat BETWEEN -90 AND 90),
    lon             DOUBLE PRECISION CHECK (lon BETWEEN -180 AND 180),
    details         JSONB            NOT NULL DEFAULT '{}'::jsonb,
    -- NULL = never collapsed. Same key on the same device = the same event.
    dedup_key       TEXT,
    created_at      TIMESTAMPTZ      NOT NULL DEFAULT now(),
    acknowledged_at TIMESTAMPTZ,
    acknowledged_by TEXT,
    CONSTRAINT events_dedup_key UNIQUE (device_id, dedup_key),
    CHECK ((acknowledged_at IS NULL) = (acknowledged_by IS NULL))
);
CREATE INDEX events_time_idx ON events (time DESC, id DESC);
CREATE INDEX events_device_time_idx ON events (device_id, time DESC);
CREATE INDEX events_unacknowledged_idx ON events (time DESC) WHERE acknowledged_at IS NULL;

-- ---------------------------------------------------------------- commands

CREATE SEQUENCE command_server_flag_seq AS BIGINT MINVALUE 1 MAXVALUE 4294967295 CYCLE;

CREATE TABLE commands (
    id           BIGSERIAL PRIMARY KEY,
    device_id    BIGINT      NOT NULL REFERENCES devices (id) ON DELETE CASCADE,
    type         TEXT        NOT NULL CHECK (type ~ '^[a-z][a-z0-9_]*$'),
    params       JSONB       NOT NULL DEFAULT '{}'::jsonb,
    text         TEXT        NOT NULL,
    status       TEXT        NOT NULL DEFAULT 'pending'
                             CHECK (status IN ('pending', 'sent', 'acknowledged', 'failed', 'expired')),
    -- GT06 0x80 server flag (u32); unique among in-flight commands.
    server_flag  BIGINT      CHECK (server_flag BETWEEN 0 AND 4294967295),
    requested_by TEXT        NOT NULL,
    requested_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    sent_at      TIMESTAMPTZ,
    replied_at   TIMESTAMPTZ,
    reply        TEXT,
    error        TEXT,
    expires_at   TIMESTAMPTZ NOT NULL,
    CHECK (status <> 'sent' OR (server_flag IS NOT NULL AND sent_at IS NOT NULL))
);
CREATE UNIQUE INDEX commands_inflight_server_flag_idx ON commands (server_flag) WHERE status = 'sent';
CREATE INDEX commands_device_requested_idx ON commands (device_id, requested_at DESC);
CREATE INDEX commands_pending_idx ON commands (device_id, requested_at, id) WHERE status = 'pending';

-- ---------------------------------------------------------------- geofences

CREATE TABLE geofences (
    id          BIGSERIAL PRIMARY KEY,
    name        TEXT             NOT NULL CHECK (length(name) > 0),
    kind        TEXT             NOT NULL CHECK (kind IN ('polygon', 'circle')),
    -- Polygon ring as [[lon, lat], ...]; empty array for circles.
    coordinates JSONB            NOT NULL DEFAULT '[]'::jsonb CHECK (jsonb_typeof(coordinates) = 'array'),
    center_lat  DOUBLE PRECISION CHECK (center_lat BETWEEN -90 AND 90),
    center_lon  DOUBLE PRECISION CHECK (center_lon BETWEEN -180 AND 180),
    radius_m    DOUBLE PRECISION,
    color       TEXT             NOT NULL DEFAULT '#3b82f6',
    -- Empty = all devices. Ids of deleted devices are removed by the application.
    device_ids  BIGINT[]         NOT NULL DEFAULT '{}',
    created_at  TIMESTAMPTZ      NOT NULL DEFAULT now(),
    updated_at  TIMESTAMPTZ      NOT NULL DEFAULT now(),
    CHECK (
        (kind = 'circle' AND center_lat IS NOT NULL AND center_lon IS NOT NULL AND radius_m > 0)
        OR (kind = 'polygon' AND jsonb_array_length(coordinates) >= 3
            AND center_lat IS NULL AND center_lon IS NULL AND radius_m IS NULL)
    )
);

CREATE TABLE geofence_state (
    device_id   BIGINT      NOT NULL REFERENCES devices (id) ON DELETE CASCADE,
    geofence_id BIGINT      NOT NULL REFERENCES geofences (id) ON DELETE CASCADE,
    inside      BOOLEAN     NOT NULL,
    since       TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (device_id, geofence_id)
);
CREATE INDEX geofence_state_geofence_idx ON geofence_state (geofence_id);

-- ---------------------------------------------------------------- settings

CREATE TABLE settings (
    id                       BOOLEAN     PRIMARY KEY DEFAULT true CHECK (id),
    engine_cut_max_speed_kmh INTEGER     NOT NULL DEFAULT 20 CHECK (engine_cut_max_speed_kmh >= 0),
    command_password         TEXT        NOT NULL DEFAULT '000000',
    apn                      TEXT        NOT NULL DEFAULT '',
    server_domain            TEXT        NOT NULL DEFAULT 'gps.nextlogsrl.com',
    server_port              INTEGER     NOT NULL DEFAULT 5023 CHECK (server_port BETWEEN 1 AND 65535),
    updated_at               TIMESTAMPTZ NOT NULL DEFAULT now()
);
INSERT INTO settings DEFAULT VALUES;

-- ---------------------------------------------------------------- push

CREATE TABLE push_subscriptions (
    id         BIGSERIAL PRIMARY KEY,
    user_id    BIGINT      NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    endpoint   TEXT        NOT NULL UNIQUE,
    p256dh     TEXT        NOT NULL,
    auth       TEXT        NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX push_subscriptions_user_idx ON push_subscriptions (user_id);

-- ---------------------------------------------------------------- geocoding and cells

-- Key: coordinates rounded to 4 decimals (about 11 m), stored as integers.
CREATE TABLE geocode_cache (
    lat_key    INTEGER     NOT NULL,
    lon_key    INTEGER     NOT NULL,
    address    TEXT        NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (lat_key, lon_key)
);

CREATE TABLE cell_towers (
    mcc        INTEGER          NOT NULL,
    mnc        INTEGER          NOT NULL,
    lac        INTEGER          NOT NULL,
    cell_id    BIGINT           NOT NULL,
    radio      TEXT             NOT NULL DEFAULT '',
    lat        DOUBLE PRECISION NOT NULL CHECK (lat BETWEEN -90 AND 90),
    lon        DOUBLE PRECISION NOT NULL CHECK (lon BETWEEN -180 AND 180),
    range_m    INTEGER          NOT NULL DEFAULT 0,
    samples    INTEGER          NOT NULL DEFAULT 0,
    updated_at TIMESTAMPTZ,
    PRIMARY KEY (mcc, mnc, lac, cell_id)
);

-- ---------------------------------------------------------------- audit

CREATE TABLE audit_log (
    id       BIGSERIAL PRIMARY KEY,
    time     TIMESTAMPTZ NOT NULL DEFAULT now(),
    username TEXT,
    action   TEXT        NOT NULL,
    target   TEXT,
    details  JSONB       NOT NULL DEFAULT '{}'::jsonb
);
CREATE INDEX audit_log_time_idx ON audit_log (time DESC, id DESC);
