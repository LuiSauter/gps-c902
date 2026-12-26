# dimax C902 (GPS Vehicular 4G): device reference

The reference that the development plan (`docs/plan.md`) builds on. It covers what the device does, how it is wired, and how it talks to a server.
Sources: `device/gps-vehiculoar-4g.pdf` (datasheet), `device/C902-gps-traker-communication-protocol.pdf` (protocol), and photos of the printed manual and of the unit.

Status legend used throughout:

| Mark | Meaning |
|------|---------|
| ✅ | Documented for our unit (4G, 8 wires) |
| ⚙️ | Present in the protocol, but the manual has no command for it: **confirm on the real device (plan task T1)** or implement it on the server |
| ❌ | Not available on our unit (other variants only) |

## 1. Hardware

| Item | Value |
|------|-------|
| Model | dimax C902, "GPS Vehicular 4G", **8-wire 4G variant** |
| Modem | SIMCom A7670SA (LTE Cat-1, Latin America), fallback to 2G |
| LTE-FDD | B1/B2/B3/B4/B5/B7/B8/B28/B66 |
| LTE-TDD | B34/B38/B39/B40/B41 |
| GSM | 850/900/1800/1900 MHz |
| GNSS | 66 channels, −165 dBm tracking, <5 m CEP, TTFF cold <35 s / hot <1 s |
| Supply | 9–90 V DC |
| Consumption | 5–50 mA (the printed manual says 47 mA) |
| Backup battery | 150 mAh, 3.7 V Li-Po (≈1–2 h of real tracking after a power cut) |
| Size | 79 × 34 × 18 mm, internal GSM and GPS antennas |
| Temperature | −20 °C to +70 °C |
| Protocol | GT06 family (Concox-compatible) over TCP |

## 2. Wiring (8-wire 4G variant)

| Connector | Wire | Function |
|-----------|------|----------|
| 4-pin | Red | +12/24 V permanent, through the **2 A fuse** |
| 4-pin | Black | Ground |
| 4-pin | Orange | ACC (ignition, live only with the key in ON) |
| 4-pin | Yellow | Relay coil control: to relay pin 86; pin 85 goes to battery + |
| 2-pin | Red/Black | Microphone |
| 2-pin | Red/Black | SOS button |

- The fuel pump line runs through relay contacts **30 and 87a** (normally closed). If the tracker loses power, the vehicle keeps running.
- The two 2-pin connectors look identical. Label the microphone and the SOS button before connecting them.
- Mount the device with the label side up and no metal above it. Metallized window film blocks the signal.

| LED | Normal | Fault |
|-----|--------|-------|
| Yellow (network) | Flashes every 3 s | Steady: no network |
| Blue (GPS) | Flashes | Off: no GPS signal |
| Red (power) | Steady | Flashing: external power disconnected |

## 3. Feature catalog

The plan refers to these IDs. Every ID is mapped to a plan task in `docs/plan.md` §7.

### Location
| ID | Feature | Status |
|----|---------|--------|
| F01 | Real-time GPS tracking | ✅ |
| F02 | Position history and route playback | ✅ (server) |
| F03 | Approximate position from the cell tower (LBS) when there is no GPS fix | ✅ (needs a cell database on the server) |
| F04 | Buffers positions without coverage and re-uploads them later (flagged) | ✅ |
| F05 | Google Maps link by SMS (`WHERE#`) | ✅ |
| F06 | Position query over GPRS (`DWXX`) | ✅ |
| F07 | Address query by phone number (packet `0x1A`, the server answers) | ⚙️ |

### Reporting
| ID | Feature | Status |
|----|---------|--------|
| F08 | Time-interval reporting, separate for ACC on/off (`TIMER,T1,T2#`) | ✅ |
| F09 | Distance-interval reporting | ⚙️ |
| F10 | Extra point on heading change (cornering) | ✅ |
| F11 | Report on ACC change | ✅ |
| F12 | Last point re-sent when the vehicle becomes static | ✅ |
| F13 | Heartbeat every ~3 min (connection, battery, signal) | ✅ |

### Alarms
| ID | Feature | Status | Command |
|----|---------|--------|---------|
| F14 | External power cut (keeps reporting on battery) | ✅ | `POWERALM,ON,M,T1,T2#` |
| F15 | Vibration / movement | ✅ | `SENALM,ON,M#` |
| F16 | Ignition on | ✅ | `ACCALM,ON,M#` |
| F17 | Ignition off | ✅ | `ACCOFFALM,ON,M#` |
| F18 | SOS panic button (hold 3 s) | ✅ | `SOSALM,ON,M#` |
| F19 | Overspeed | ⚙️ (implement on the server) | code `0x06` |
| F20 | Geofence enter / exit | ⚙️ (implement on the server) | codes `0x04`/`0x05`/`0x09` |
| F21 | Vehicle battery low voltage | ⚙️ | code `0x0E` |
| F22 | Internal battery low | ✅ | code `0x19` |
| F23 | Device removal (tamper) | ⚙️ | code `0x13` |
| F24 | Harsh acceleration / braking | ⚙️ | codes `0xF0`/`0xF1` |
| F25 | Jammer detection, **cuts fuel automatically** | ❌ never enabled: the platform always sends `JAMMER,OFF#` with the profile (vehicle control is manual only) | `JAMMER,OFF#` |
| F26 | Alarm delivery mode and up to 3 center numbers | ✅ | `M`: 0 GPRS, 1 +SMS, 2 +call; `CENTER,A,n1,n2,n3#` |

### Remote control
| ID | Feature | Status | Command |
|----|---------|--------|---------|
| F27 | Cut fuel / power (external relay) | ✅ | SMS `RELAY,1#`, GPRS `DYD,000000#` |
| F28 | Restore fuel / power | ✅ | SMS `RELAY,0#`, GPRS `HFYD,000000#` |

The platform sends F27 / F28 only when an operator confirms them while the device is online; they are never automatic, never queued for later and cannot be sent as free text (`docs/api.md`, "Vehicle control is manual only").
| F29 | Cut state reported in every heartbeat | ✅ | status bit 7 |
| F30 | Remote reboot | ✅ | `RESET#` |

### Audio (voice calls, not data)
| ID | Feature | Status |
|----|---------|--------|
| F31 | Remote listening to the cabin (`monitor#` / `tracker#`) | ✅ (legal review required) |
| F32 | Phone call on SOS (alarm mode 2) | ✅ |

### Status data
| ID | Feature | Status |
|----|---------|--------|
| F33 | Ignition (ACC) state | ✅ |
| F34 | Odometer (V3 packet; unit via `GT06METER`) | ✅ |
| F35 | Vehicle battery voltage in volts (`GT06IEXVOL`) | ✅ |
| F36 | Internal battery level (0–6) | ✅ |
| F37 | Cellular signal level (0–4) | ✅ |
| F38 | Charging state | ✅ |
| F39 | Satellites in use and GPS fix state | ✅ |
| F40 | IMEI, IMSI and ICCID report (`GT06ICCID`) | ✅ |

### Configuration
| ID | Feature | Command |
|----|---------|---------|
| F41 | Operator APN | `APN,<apn>,,#` when no APN credentials are needed |
| F42 | Server by IP or domain | `SERVER,0,<ip>,<port>,0#` / `SERVER,1,<domain>,<port>,0#` |
| F43 | SMS time zone | `GMT,A,B,C#` |
| F44 | Standard or V3 protocol | `SZCS#GT06SEL=1` |
| F45 | Status, parameter and version queries | `STATUS#`, `PARAM#`, `VERSION#` |
| F46 | Any SMS command over the data link | packet `0x80`, reply `0x15` (the real C902 answers with `0x21`) |

### Derived on the server (sold as features)
| ID | Feature |
|----|---------|
| F47 | Engine hours, stops and idle time |
| F48 | Street addresses for positions (reverse geocoding) |

### Not available on our unit
❌ Driver ID by iButton (4G 10-wire variant) · ❌ door input (white wire) and general output (blue wire), 2G 10-wire variant only · ❌ CAN bus / OBD · ❌ fuel level, temperature, camera · ❌ Bluetooth · ❌ transport encryption or authentication.

## 4. SMS command list (printed manual)

Transcribed from a photo of small, rotated print. **Verify every command on the device (task T1) before relying on it.**

| Function | Command |
|----------|---------|
| APN | `APN,<apn>,,#` without credentials; `APN,<apn>,<user>,<password>#` when required by the carrier |
| Query server, port and APN | `SERVER#` |
| Server by domain | `SERVER,1,<domain>,<port>,0#` |
| Server by IP | `SERVER,0,<ip>,<port>,0#` |
| Status / version / parameters | `STATUS#` / `VERSION#` / `PARAM#` |
| Google Maps link | `WHERE#` |
| Reboot | `RESET#` |
| Cut / restore fuel | `RELAY,1#` / `RELAY,0#` |
| Center numbers: add / delete / query | `CENTER,A,n1,n2,n3#` / `CENTER,D#` / `CENTER#` |
| Report intervals | `TIMER,T1,T2#`: T1 = 5–60 s (ACC on), T2 = 5–1800 s (ACC off) |
| Vibration alarm | `SENALM,ON,M#` / `SENALM,OFF#` |
| Power cut alarm | `POWERALM,ON,M,T1,T2#` (T1 = detection time, T2 = 1–3600 s minimum charge time) / `POWERALM,OFF#` |
| Ignition on alarm | `ACCALM,ON,M#` / `ACCALM,OFF#` |
| Ignition off alarm | `ACCOFFALM,ON,M#` / `ACCOFFALM,OFF#` |
| SOS alarm | `SOSALM,ON,M#` / `SOSALM,OFF#` |
| SMS time zone | `GMT,A,B,C#` |
| Listening mode | `monitor#` / `tracker#` (manual shows passwords like `123456`) |
| Anti-jamming (cuts fuel on detection) | `JAMMER,ON#` / `JAMMER,OFF#` (the platform only ever sends `JAMMER,OFF#`) |

Protocol-level settings, sent as `SZCS#...` and queried as `CXCS#...`: `GT06SEL` (V3 location packet), `GT06ICCID` (ICCID report), `GT06IEXVOL` (external voltage report), `GT06METER` (odometer unit).

Vendor platform: `www.gps16888.com`. User = IMEI, default password `123456`. **Change it immediately.**

## 5. Protocol (GT06) summary

### Framing

```
78 78 | LEN(1) | PROTO(1) | CONTENT(N) | SERIAL(2) | CRC(2) | 0D 0A      LEN = 5 + N
79 79 | LEN(2) | PROTO(1) | CONTENT(N) | SERIAL(2) | CRC(2) | 0D 0A      extended
```

- CRC: **CRC-16/X-25** (the document calls it "CRC-ITU"; Rust crate `crc`: `CRC_16_IBM_SDLC`). It covers LEN through SERIAL.
- Multi-byte integers are big-endian.
- The serial number starts at 1 after boot and increments per packet.
- Packets with a bad CRC are discarded.

### Packet types

| Proto | Direction | Content | Server must reply |
|-------|-----------|---------|-------------------|
| `0x01` | device → server | Login: IMEI as 8-byte BCD | **Yes, within 5 s** |
| `0x12` | device → server | GPS + LBS position | No |
| `0x22` | device → server | V3 position: adds ACC, upload mode, re-upload flag, mileage | No |
| `0x13` | device → server | Heartbeat: terminal info, voltage level, GSM level, alarm/language | **Yes, within 5 s** |
| `0x16` | device → server | Alarm: position + LBS length byte + status + alarm code | Not specified; GT06 servers normally ACK |
| `0x26` | device → server | Alarm sent by the real C902 (about every 3 min while driving): same layout and fields as `0x16`. Production frame 2026-12-26: `787825261a0c1a0f1e0dcf01e817c206c76eaf3158fd080000000000000000cd0604030209afb0dc0d0a` (LBS length `08` + 8 zero bytes, alarm `03` shock) | ACKed like `0x16` (protocol and serial echoed) |
| `0x1A` | device → server | Address query by phone number | Server sends the address |
| `0x80` | server → device | Command: cmdLen(1) + server flag(4) + ASCII command | — |
| `0x15` | device → server | Command reply: cmdLen(1) + server flag(4) + ASCII + language(2) | — |
| `0x21` (79 79) | device → server | Command reply sent by the real C902: server flag(4) + encoding(1: `01` ASCII, `02` UTF-16BE) + text; no cmdLen, no language. Matched by server flag like `0x15`. Production frame 2026-12-26: `7979001f215c1490fe0143454e5445522c413a2b353931373038323930353309f6157e0d0a` (flag `5c1490fe`, text `CENTER,A:+59170829053`, answering `CENTER,A,+59170829053#`) | — |
| `0x94` (79 79) | device → server | Subtype `0x00`: external voltage. Subtype `0x0A`: IMEI + IMSI + ICCID | ACK seen in examples |

The ACK echoes the protocol number and the device serial: `78 78 05 <proto> <serial> <crc> 0D 0A`.

### Field decoding

| Field | Rule |
|-------|------|
| Date/time | 6 bytes `YY MM DD hh mm ss`, **UTC** |
| GPS info byte | High nibble = GPS info length, low nibble = satellites in use |
| Latitude / longitude | u32 / 1,800,000 = degrees |
| Speed | u8, km/h (0–255) |
| Course/status (u16) | bit 12 = fix valid, bit 11 = **west** (negate longitude), bit 10 = **north** (otherwise negate latitude), bits 0–9 = course in degrees. In Latin America expect west + south, so **both coordinates are negative**. |
| LBS | MCC u16, MNC u8, LAC u16, Cell ID u24 |
| V3 extras (`0x22`) | ACC u8 (0/1), upload mode u8 (0 interval, 1 distance, 2 heading change, 3 ACC change, 4 static last point, 5 network recovery), re-upload u8 (0 real-time, 1 re-upload), mileage u32 |
| Terminal info byte | bit 7 fuel/power cut · bit 6 GPS tracking on · bits 5–3 alarm (100 SOS, 011 low battery, 010 power cut, 001 shock, 000 normal) · bit 2 charging · bit 1 ACC · bit 0 armed |
| Voltage level | 0 none … 6 very high |
| GSM level | 0 none … 4 strong |
| Alarm code | 0x00 normal, 0x01 SOS, 0x02 power cut, 0x03 shock, 0x04 fence in, 0x05 fence out, 0x06 overspeed, 0x09 out of fence, 0x0E external low voltage, 0x13 removal, 0x14 door, 0x19 battery low, 0xF0 harsh acceleration, 0xF1 harsh braking, 0xFE ACC on, 0xFF ACC off |
| External voltage (`0x94/0x00`) | u16 / 100 = volts (`04 C4` → 12.20 V) |

### Server rules (from the protocol document)

1. Reply to login and heartbeat within 5 s. Otherwise the device reconnects, and after 3 failures it schedules a reboot (10–20 min).
2. **Reply to login and heartbeat even for unregistered IMEIs.** Dropping them causes endless reconnects that burn mobile data.
3. Newer firmwares may send a longer login (LEN `0x11`, with type ID and time zone fields). Accept both. Confirm in T1.

### Verified examples

All of these were checked for length and CRC with a reference decoder. They become test fixtures in task T2.

| Packet | Hex | Result |
|--------|-----|--------|
| Login | `78780D01035341353215036200022D060D0A` | CRC OK |
| Login ACK | `787805010002EB470D0A` | CRC OK |
| Position `0x12` | `78781F120B081D112E10CF027AC7EB0C46584900148F01CC00287D001FB8000380810D0A` | 2011-08-29 17:46:16 UTC, 23.11167, 114.40929, 15 sats, course 143°, MCC 460 |
| Heartbeat | `78780A134401040001000508450D0A` | CRC OK, info 0x44 |
| Heartbeat ACK | `787805130005AFD50D0A` | CRC OK |
| Command `DYD,000000#` | `787815800F0001A9584459442C3030303030302300A0DCF10D0A` | CRC OK |
| Reply `DYD=Success!` | `78781815100001A9584459443D53756363657373210002001891770D0A` | CRC OK |
| V3 position `0x22` (appendix) | `7878262217081D032418C6026CC7F80C367D7000149001CC0025EF00E88D0000010000000000B963A20D0A` | 2023-08-29 03:36:24 UTC, ACC 0, re-upload 1, mileage 0 |
| ICCID `0x94/0x0A` | `79790020940A01234567890666680460085452708410898604D4222280228410000C90730D0A` | CRC OK |
| Ext. voltage `0x94/0x00` | `79790008940004C4002030340D0A` | 12.20 V |


### Errata in the vendor protocol document

| Where | Document says | Correct |
|-------|---------------|---------|
| §5.2.1.6 latitude example | "×3000" | ×30000 (the shown result 40582974 only matches ×30000) |
| §5.2.1.8 speed | 0–225 km/h | 0–255 km/h |
| §5.2.3 V3 example (page 11) | `78 78 12 22 …` | **Corrupt**: LEN and CRC do not match. Use it only as a "must reject" fixture |
| §5.2.3 table | Protocol "0x12 (UTC)" under a 0x22 heading | 0x22 |
| Appendix | "SZCX#GT06SEL=1" | The bytes say `SZCS` |
| §5.2.2, §5.3.2, §5.4.3 | Example sections | Empty |
