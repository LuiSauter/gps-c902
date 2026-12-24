-- Manual vehicle control (odd/tasks/manual-vehicle-control.md, L3.1): the anti-jamming
-- setting is removed from every configuration profile and from the column default, because
-- `JAMMER,ON#` makes the C902 cut the fuel by itself. Applying a profile always sends
-- `JAMMER,OFF#` now, so a device whose stored profile had it on gets its profile sent again
-- on its next connection (marked pending: changed after its last apply).

UPDATE devices
   SET profile_updated_at = GREATEST(now(), profile_applied_at + interval '1 millisecond')
 WHERE profile -> 'jammer' = 'true'::jsonb
   AND profile_applied_at IS NOT NULL;

UPDATE devices SET profile = profile - 'jammer' WHERE profile ? 'jammer';

-- Default ConfigProfile (docs/api.md); must equal ConfigProfile::default() in Rust.
ALTER TABLE devices ALTER COLUMN profile SET DEFAULT '{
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
    "timezone": "W,4,0",
    "overspeed_kmh": 80
}'::jsonb;
