# Field test of the C902 (T1)

Find out what our firmware really does before building on it (plan §8 T1). Two stages: **T1a bench** (no vehicle) and **T1b vehicle**. Fill the result column, then update the status marks in [`c902-device.md`](c902-device.md) §3 and the ODD log.

**Result codes:** **C** confirmed · **N** not supported · **S** server-side (we implement it in fleet-server) · **–** not tested yet.
Feature IDs: [`c902-device.md`](c902-device.md) §3. Commands: §4. Packet layouts: §5.

## 0. Before you start

- [ ] DNS `gps.nextlogsrl.com` → office IP, and TCP 5023 forwarded to the server ([`../deploy/README.md`](../deploy/README.md) §1).
- [ ] `nc -vz gps.nextlogsrl.com 5023` succeeds from outside the office (after step 4 below is running).
- [ ] A phone with SMS credit to send commands and receive replies. Write its number down: it becomes the test **center number**.
- [ ] A printed copy of this checklist, or a laptop next to the bench.

## 1. Parts list (T1a)

| # | Part | Notes |
|---|------|-------|
| 1 | dimax C902 (4G, 8 wires) with harness, SOS button and microphone | Label the two identical 2-pin connectors (SOS vs microphone) first |
| 2 | 12 V DC power supply, at least 1 A (adjustable 9–15 V if possible), or a 12 V battery | Adjustable supply lets you test low voltage (F21) |
| 3 | 2 A fuse with holder | On the red wire |
| 4 | Toggle switch | Simulates the ignition key (orange wire) |
| 5 | 12 V automotive relay (30/87/87a/85/86) **or** an LED + 1 kΩ resistor | Shows engine cut/restore |
| 6 | Data SIM (Entel, Tigo or Viva), PIN disabled, data plan active | See §3 |
| 7 | Multimeter | Compare the reported voltage (F35) |
| 8 | Wires, connectors or a breadboard, electrical tape | |
| 9 | Laptop or SSH session to the office server | Runs `fleet-server capture` |

## 2. Bench wiring (T1a)

Power **off** while wiring. Place the device next to a window, label side up, no metal above it.

| Device wire | Connect to | Tests |
|-------------|-----------|-------|
| Red (4-pin) | +12 V **through the 2 A fuse** | Power, login, heartbeat |
| Black (4-pin) | − (ground) of the supply | |
| Orange (4-pin) | +12 V **through the switch** | Ignition (ACC) on/off: F11, F16, F17, F33 |
| Yellow (4-pin) | Relay coil pin **86**; relay pin **85** to +12 V. Or: LED cathode; LED anode → 1 kΩ → +12 V | Engine cut / restore (F27–F29): the relay clicks or the LED lights on "cut" |
| 2-pin SOS | The kit's SOS button | SOS (F18, F32) |
| 2-pin microphone | The kit's microphone | Remote listening (F31) |

In a vehicle the fuel pump line runs through relay contacts **30 and 87a** (normally closed), so a tracker without power never stops the engine. On the bench, contacts are optional: the click (or LED) is enough.

## 3. SIM preparation

1. Put the SIM in a phone: disable the **PIN** (Settings → Security → SIM lock), check that **mobile data works**, and note the **phone number** and the **ICCID** printed on the card.
2. On Android, open Settings → Mobile network → Access Point Names and write down the APN the phone received automatically (see §9).
3. Device unpowered: insert the SIM, then connect power. LEDs: yellow flashing every 3 s = network OK; blue flashing = GPS OK; red steady = external power OK.

## 4. Start capture mode

Capture mode ACKs login and heartbeat and logs every frame as hex with a UTC timestamp. It needs no database. Only one program can own port 5023: stop `serve` first if it is running.

On the office server (binary installed per [`../deploy/README.md`](../deploy/README.md) §2.3, firewalld open for 5023/tcp per §2.6):

```bash
sudo systemctl stop fleet-server            # only if the full server is running
sudo -u fleet /opt/fleet-server/fleet-server capture --out /var/lib/fleet-server/capture.log
# Ctrl-C ends the session; then, if it was running before:
sudo systemctl start fleet-server
```

Copy the capture to your user for §10 (it holds real IMEIs and positions; never commit it):

```bash
sudo install -m 600 -o "$USER" /var/lib/fleet-server/capture.log ~/capture.log
```

From a source checkout instead (any machine that receives the 5023 forward):

```bash
cargo run --release -p server --bin fleet-server -- capture --out capture.log
```

Keep it running for the whole session. Write the UTC time of every action in the "Notes" column so you can find the frames later.

**Reading frames quickly** (`78 78 LEN PROTO …`, counting bytes from 1):

| Frame | Where to look |
|-------|---------------|
| Any | Byte 4 = protocol: `01` login, `12` position, `22` V3 position, `13` heartbeat, `16` alarm, `15` command reply, `1A` address query, `94` info (`79 79` frames: byte 5) |
| `01` login | Byte 3 = LEN: `0D` (standard) or `11` (newer firmware) |
| `13` heartbeat | Byte 5 = terminal info (bit 7 cut, bit 2 charging, bit 1 ACC), byte 6 = battery level 0–6, byte 7 = GSM level 0–4 |
| `16` alarm | 8th byte from the end = alarm code (`01` SOS, `02` power cut, `03` shock, `0E` external low voltage, `13` removal, `19` battery low, `F0`/`F1` harsh, `FE`/`FF` ACC on/off) |
| `22` V3 | After the cell ID: ACC (1 byte), upload mode (0 interval, 1 distance, 2 heading, 3 ACC change, 4 static, 5 network recovery), re-upload flag, mileage (4 bytes) |

## 5. Setup SMS (the only 2 sent by hand)

| # | SMS to the device SIM | Expected | Result | Notes |
|---|-----------------------|----------|--------|-------|
| 5.1 | `APN,<operator APN>,,#` (APN from §9) | Reply SMS confirming | | |
| 5.2 | `SERVER,1,gps.nextlogsrl.com,5023,0#` | Reply SMS; within ~1 min a `01` login frame appears in the capture, ACKed | | |
| 5.3 | `SERVER#` | Reply shows domain, port 5023 and the APN | | |

## 6. T1a bench checklist

Send each SMS from the test phone and record the reply text in "Notes". Use alarm mode `M=0` (GPRS only) unless the row says otherwise.

### 6.1 Protocol facts (T1 acceptance)

| # | Check | How | Expected / record | Result |
|---|-------|-----|-------------------|--------|
| P1 | Login length | First `01` frame | LEN `0D` or `11` (record which; if `11`, note type ID and time-zone bytes) | |
| P2 | Heartbeat interval | Time between `13` frames | ≈ 3 min (F13) | |
| P3 | Alarm ACK behavior, no ACK | Capture mode does not ACK `16`. Trigger SOS (6.4) once | Record whether and how often the device repeats the same `16` frame | |
| P4 | Alarm ACK behavior, with ACK | Repeat P3 in Part B (§7) where `serve` ACKs `16` | Record: no repeats? | |
| P5 | `94` frames without ACK | Watch after enabling ICCID / voltage reports | Record whether they repeat | |
| P6 | SMS from a non-center number | After `CENTER,A,…#` (6.3), send `STATUS#` from **another** phone | Reply or silence (record) | |
| P7 | Device time is UTC | Compare `01`/`12`/`22` timestamps with the capture's UTC clock, also after `GMT,…#` | Device time = UTC within seconds | |
| P8 | Operator, MCC/MNC | LBS fields of a `12`/`22` frame | MCC `736` (`02E0`); record the MNC and operator | |

### 6.2 Location and reporting

| # | F | SMS / action | Expected observation | Result (C/N/S) | Notes |
|---|---|--------------|----------------------|----------------|-------|
| 1 | F01 | Wait with ACC on (switch on) | `12` (or `22` after row 5) frames at the report interval; position matches the bench location, latitude **south**, longitude **west** | | |
| 2 | F05 | `WHERE#` | SMS with a Google Maps link to the bench location | | |
| 3 | F03 | Move the device away from windows (center of the building) until the blue LED stops flashing | Frames with fix-valid bit off and LBS (MCC 736, LAC, cell) still present; record whether the device keeps sending positions | | |
| 4 | F45 | `STATUS#`, `PARAM#`, `VERSION#` | Replies; **save the full text** (firmware version, every parameter name) | | |
| 5 | F44 | `SZCS#GT06SEL=1`, then `CXCS#GT06SEL` | Positions arrive as `22` instead of `12`; query returns 1 | | |
| 6 | F08 | `TIMER,10,60#` | ACC on: a position every 10 s; ACC off: every 60 s | | |
| 7 | F11 | Toggle the switch on → off → on | Immediate `22` with upload mode 3 on each change | | |
| 8 | F33 | Same as row 7 | Heartbeat bit 1 and `22` ACC byte follow the switch | | |
| 9 | F13 | Leave it 10 min | `13` every ≈3 min, each ACKed | | |
| 10 | F36, F37, F39 | Read heartbeats and positions | Battery level 0–6, GSM level 0–4, satellites (low nibble of the GPS info byte) plausible | | |
| 11 | F38 | Unplug the supply 1 min, plug back | Heartbeat bit 2 (charging) 0 while unplugged, 1 after | | |
| 12 | F40 | `SZCS#GT06ICCID=1`, then `RESET#` | A `94`/`0A` frame with IMEI, IMSI, ICCID; ICCID equals the card | | |
| 13 | F35 | `SZCS#GT06IEXVOL=1` | `94`/`00` frames; volts within ±0.2 V of the multimeter | | |
| 14 | F34 | `CXCS#GT06METER` | Record the value and its meaning (unit); mileage bytes present in `22` | | |
| 15 | F43 | `GMT,W,4,0#` then `WHERE#` | SMS times in La Paz time (UTC−4); protocol times stay UTC (P7) | | |
| 16 | F04 | Stop capture (Ctrl-C) for 10 min with ACC on, then start it again | After reconnect: `22` frames with re-upload flag 1 and device times inside the gap, in order | | |
| 17 | F09 | Look for a distance parameter in the `PARAM#` reply; ask dimax for the command | Record the command if one exists; otherwise **N** (no command) | | |
| 18 | F07 | No documented trigger. Send `WHERE#` and, if dimax supplies one, their address-query SMS | Record whether any `1A` frame appears; otherwise **N** or **S** | | |
| 19 | F12 | Switch ACC off and leave the device still 10 min | A `22` with upload mode 4 (static last point) | | |

### 6.3 Alarm delivery and center numbers

| # | F | SMS / action | Expected observation | Result (C/N/S) | Notes |
|---|---|--------------|----------------------|----------------|-------|
| 20 | F26 | `CENTER,A,<test phone>#` then `CENTER#` | Reply lists the number | | |
| 21 | F26 | Any alarm below with `M=1` (e.g. `SOSALM,ON,1#`) | `16` frame **and** an SMS to the center number | | |
| 22 | F26 | `CENTER,D#` then `CENTER#` | List empty | | |

### 6.4 Alarms

| # | F | SMS / action | Expected observation | Result (C/N/S) | Notes |
|---|---|--------------|----------------------|----------------|-------|
| 23 | F14 | `POWERALM,ON,0,5,60#` (record the T1 unit from the reply), then unplug the supply | Red LED flashing; `16` with code `02`; positions continue on battery | | |
| 24 | F22 | Keep it on battery until it dies (time it) | `16` with code `19` before shutdown; battery level falls in heartbeats; record minutes on battery | | |
| 25 | F15 | `SENALM,ON,0#`, ACC off, wait (record the arming delay), shake | `16` with code `03` | | |
| 26 | F16 | `ACCALM,ON,0#`, switch ACC on | `16` with the ACC-on code (`FE`?) | | |
| 27 | F17 | `ACCOFFALM,ON,0#`, switch ACC off | `16` with the ACC-off code (`FF`?) | | |
| 28 | F18 | `SOSALM,ON,0#`, hold SOS 3 s | `16` with code `01`; see also P3 | | |
| 29 | F21 | Adjustable supply: lower slowly from 12 V to 10.5 V | `16` with code `0E` (record the threshold); else **S** using the `94`/`00` voltage | | |
| 30 | F23 | Unplug red, then black, then the whole harness | Any `16` with code `13`? Record; otherwise **N** | | |
| 31 | F25 | `JAMMER,OFF#` only (the platform never enables anti-jamming, because the device would cut fuel by itself) | Reply only. **Do not use a jammer** (illegal); detection is not tested | | |
| 32 | F19 | Look for a speed setting in `PARAM#` | No command expected: **S** (server rule) | | |
| 33 | F20 | Look for a fence setting in `PARAM#` | No command expected: **S** (server rule) | | |

### 6.5 Remote control and audio

| # | F | SMS / action | Expected observation | Result (C/N/S) | Notes |
|---|---|--------------|----------------------|----------------|-------|
| 34 | F27 | `RELAY,1#` | Relay clicks (LED on); reply SMS | | |
| 35 | F29 | Next heartbeat after row 34 | Terminal info bit 7 = 1 | | |
| 36 | F28 | `RELAY,0#` | Relay releases (LED off); bit 7 = 0 in the next heartbeat | | |
| 37 | F30 | `RESET#` | TCP closes, new `01` login, serial restarts at 1 | | |
| 38 | F31 | `monitor#` (try the password variants the manual shows if refused), then call the device SIM | You hear the room through the microphone. `tracker#` returns to tracking. **Legal review before any use with employees (D8)** | | |
| 39 | F32 | `CENTER,A,<test phone>#`, `SOSALM,ON,2#`, hold SOS 3 s | The device calls the test phone, plus `16` code `01` | | |
| 40 | — | Center numbers off again: `CENTER,D#`, `SOSALM,ON,0#` | Back to GPRS-only alarms (production default) | | |

## 7. Part B: commands over GPRS (after T3/T5, with `fleet-server serve`)

Stop capture, start the full server, register the device in the web, keep the bench wiring.

| # | F | Action in the web (or API) | Expected observation | Result (C/N/S) | Notes |
|---|---|---------------------------|----------------------|----------------|-------|
| 41 | F46 | Raw command `PARAM#` | `15` reply with the same text as the SMS reply | | |
| 42 | F06 | Position query (`DWXX`) | Reply with a position | | |
| 43 | F27 | Engine cut (`DYD,000000#`) | Relay clicks; command status acknowledged; reply `DYD=Success!` | | |
| 44 | F28 | Engine restore (`HFYD,000000#`) | Relay releases; acknowledged | | |
| 45 | — | Command password other than `000000` | Record whether the password can be changed (plan §10) | | |
| 46 | T5 | Apply profile | Every profile command acknowledged; `PARAM#` shows the values | | |
| 47 | — | P4: SOS with `serve` ACKing `16` | Record repeats | | |

## 8. T1b vehicle checklist (after installation, see [`rollout.md`](rollout.md))

Two people: one drives, one watches the live map / capture. Engine-cut tests only with the vehicle **stopped**, parking brake on, in an open area.

| # | F | Action | Expected observation | Result (C/N/S) | Notes |
|---|---|--------|----------------------|----------------|-------|
| 48 | F01 | Drive 20 min in town | Track on the map follows the streets; speed matches the dashboard ±5 km/h | | |
| 49 | F10 | Take several corners | Extra points with upload mode 2 at heading changes | | |
| 50 | F09 | Steady straight road | Any upload mode 1 points? | | |
| 51 | F34 | Note the dashboard odometer before/after a 10 km trip | Mileage difference within 3 % | | |
| 52 | F24 | Empty lot: one hard acceleration, one hard brake | `16` codes `F0` / `F1`? else **N** | | |
| 53 | F19 | Set a low overspeed limit in the profile (e.g. 30 km/h) and exceed it briefly | Server event `overspeed` (**S**) | | |
| 54 | F35 | Engine off, then running | ≈12.4–12.7 V off, ≈13.8–14.4 V running | | |
| 55 | F04 | Drive through a known no-coverage area | Points re-uploaded later, flagged, in order | | |
| 56 | F12 | Park 10 min | Static last point (upload mode 4) | | |
| 57 | F11, F16, F17 | Key on / off | ACC events match the key | | |
| 58 | F27, F28 | Vehicle stopped, engine idling: engine cut from the web; then restore | Engine stops within seconds (fuel pump on 30/87a); restarts after restore | | |
| 59 | F14 | Pull the tracker fuse with the engine off | Power-cut alarm; vehicle still starts (87a stays closed) | | |
| 60 | F37 | Drive through rural areas | Record LTE/2G fallback and weak-signal zones | | |

## 9. Identify the operator APN (do not guess)

The APN values for Entel, Tigo and Viva are **to be confirmed**; do not copy them from the internet.

1. Put the SIM in an Android phone with mobile data on. Settings → Mobile network → Access Point Names: write down the **APN**, username, password and authentication type the network provisioned.
2. Confirm it with the operator (business support line or the account representative): the APN for **IoT / machine data on this plan**, and whether it needs a username/password. Ask also whether the SIM can receive SMS (needed for setup).
3. Record the value in the web settings (`apn`). For an APN without credentials, keep both empty fields in `APN,<apn>,,#`. If the carrier requires credentials, the printed manual uses `APN,<apn>,<user>,<password>#`; the wizard only generates the no-credentials form.

| Operator | APN (confirmed) | User / password | Confirmed by (who, date) | MNC seen (P8) |
|----------|-----------------|-----------------|--------------------------|---------------|
| Entel | | | | |
| Tigo | | | | |
| Viva | | | | |

## 10. Save the capture as test fixtures (anonymized)

Never commit the raw capture: it contains the real IMEI, IMSI, ICCID, phone numbers, cell IDs and positions.

1. Anonymize with the script below. It replaces the IMEI (test IMEI `123456789012345`), IMSI and ICCID; moves the whole track so the first fix lands on Plaza Murillo, La Paz (relative movement kept); zeros LAC and cell ID (MCC/MNC kept); recomputes every CRC; drops frames with a bad CRC.
   ```bash
   python3 -I anonymize_capture.py capture.log > anonymized.log
   ```
2. Review by hand every frame the script lists on stderr (`15` replies and `1A` queries can contain phone numbers, the IMEI or a maps link). Edit or remove them; recompute the CRC of anything you edit.
3. `grep` the result for the real IMEI, ICCID and phone number: no hits.
4. Save it under `crates/gt06/tests/fixtures/real/` with a short README (firmware version from `VERSION#`, date, operator).

```python
#!/usr/bin/env python3
"""Anonymize a fleet-server capture log: IMEI/IMSI/ICCID, positions, cells; CRCs recomputed.
usage: python3 -I anonymize_capture.py capture.log > anonymized.log"""
import re, sys

FAKE_IMEI = bytes.fromhex("0123456789012345")      # 8-byte BCD, test IMEI 123456789012345
REF_LAT, REF_LON = 16.4955, 68.1336                 # magnitudes; Plaza Murillo, La Paz (public)
UNIT = 1_800_000
HEX = re.compile(r"\b(7878|7979)[0-9A-Fa-f]+\b")
offset = None                                       # (dlat, dlon) in raw units, fixed by the first fix

def crc_x25(data):
    crc = 0xFFFF
    for b in data:
        crc ^= b
        for _ in range(8):
            crc = (crc >> 1) ^ 0x8408 if crc & 1 else crc >> 1
    return crc ^ 0xFFFF

def move(buf, i):
    """Translate the lat/lon u32 pair at buf[i:i+8] so the first fix lands on the reference point."""
    global offset
    lat = int.from_bytes(buf[i:i + 4], "big"); lon = int.from_bytes(buf[i + 4:i + 8], "big")
    if offset is None:
        offset = (round(REF_LAT * UNIT) - lat, round(REF_LON * UNIT) - lon)
    buf[i:i + 4] = max(0, lat + offset[0]).to_bytes(4, "big")
    buf[i + 4:i + 8] = max(0, lon + offset[1]).to_bytes(4, "big")

def anonymize(frame):
    buf = bytearray(frame)
    c = 4 if buf[0] == 0x78 else 5                  # content offset (after LEN and PROTO)
    proto = buf[c - 1]
    if proto == 0x01:                               # login: IMEI
        buf[c:c + 8] = FAKE_IMEI
    elif proto in (0x12, 0x22, 0x16):               # positions/alarm: lat/lon + cell
        move(buf, c + 7)
        lbs = c + 18 + (1 if proto == 0x16 else 0)  # 0x16 has an LBS length byte first
        buf[lbs + 3:lbs + 8] = bytes(5)             # LAC + cell ID -> 0 (MCC/MNC kept)
    elif proto == 0x94 and buf[c] == 0x0A:          # IMEI + IMSI + ICCID
        buf[c + 1:c + 9] = FAKE_IMEI
        buf[c + 9:c + 17] = bytes.fromhex("0736010000000001")
        buf[c + 17:c + 27] = bytes.fromhex("89591000000000000001")
    elif proto in (0x1A, 0x15):
        sys.stderr.write(f"REVIEW by hand (may hold a phone number, IMEI or a maps link): {frame.hex()}\n")
    buf[-4:-2] = crc_x25(buf[2:-4]).to_bytes(2, "big")
    return bytes(buf)

for line in sys.stdin if len(sys.argv) < 2 else open(sys.argv[1]):
    m = HEX.search(line)
    if m:
        frame = bytes.fromhex(m.group(0))
        if crc_x25(frame[2:-4]) != int.from_bytes(frame[-4:-2], "big"):
            sys.stderr.write(f"bad CRC, dropped: {m.group(0)}\n"); continue
        line = line[:m.start()] + anonymize(frame).hex().upper() + line[m.end():]
    sys.stdout.write(line)
```

The script assumes one frame per line and the layouts of [`c902-device.md`](c902-device.md) §5. If P1 shows a `11`-length login or the firmware sends other packet types, check those frames by hand.

## 11. Close T1

- [ ] F07, F09, F19, F20, F21, F23, F24 marked C / N / S in `c902-device.md` §3 (T1 acceptance).
- [ ] Login length (P1) and `16` ACK behavior (P3/P4) written into `c902-device.md` §5.
- [ ] Non-center SMS behavior (P6) recorded.
- [ ] APN per operator confirmed (§9) and set in the web settings.
- [ ] Anonymized fixtures committed under `crates/gt06/tests/fixtures/real/`.
- [ ] Firmware version (`VERSION#`) recorded; repeat this test on every firmware change (plan §12).
