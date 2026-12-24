# Fleet rollout: 100 vehicles (T8)

Bring each C902 onto `gps.nextlogsrl.com` with the same steps, and take it off the vendor platform. Prerequisites: the server is installed ([`../deploy/README.md`](../deploy/README.md)), T1 is closed ([`field-test.md`](field-test.md)) and the APN per operator is confirmed.

## 1. Bulk registration (once per batch)

1. Fill a CSV (UTF-8, comma separated, header exactly as below, no commas inside fields):

   ```csv
   imei,name,plate,sim_phone,operator
   860000000000001,Camión 01,1234-ABC,+59170000001,Entel
   860000000000002,Camioneta 02,2345-BCD,+59170000002,Tigo
   860000000000003,Moto 03,3456-CDE,+59170000003,Viva
   ```

   | Column | Rule |
   |--------|------|
   | `imei` | 15 digits, from the device label (also in the `STATUS#` reply) |
   | `name` | What operators see on the map |
   | `plate` | Vehicle plate |
   | `sim_phone` | SIM number with `+591`; needed for the 2 setup SMS and for listening (F31) |
   | `operator` | `Entel`, `Tigo` or `Viva` |

2. Import (logs in with the operator's e-mail and asks for the password; rows already registered are skipped):

   ```bash
   deploy/register-devices.sh devices.csv operator@example.com
   ```

   Or register one by one in the web (Devices → New). Every device gets the default configuration profile.
3. The ICCID fills in by itself when the device reports it (F40, profile `iccid_report`).

## 2. Per-device checklist

Print one per vehicle, or track it in a spreadsheet with one column per step.

**Vehicle:** ____________ **Plate:** ________ **IMEI:** ________________ **SIM:** ____________ **Installer:** ____________ **Date:** ________

| # | Step | How | Done when | ✓ |
|---|------|-----|-----------|---|
| 1 | Registered | CSV import or web | The device appears in the list, offline | ☐ |
| 2 | SIM ready | Data plan active, PIN disabled, SIM in Nextlog's name | Tested in a phone | ☐ |
| 3 | SIM inserted | Before connecting power | | ☐ |
| 4 | SMS 1: APN | Web → device → **Setup SMS** panel: send the first text exactly, e.g. `APN,<operator APN>,,#` | Reply SMS received | ☐ |
| 5 | SMS 2: server | `SERVER,1,gps.nextlogsrl.com,5023,0#` | Reply SMS received | ☐ |
| 6 | Wiring | See §3 | Multimeter checks done | ☐ |
| 7 | Mounting | Label side up, no metal above, hidden, cable tied | Yellow LED flashes every 3 s, blue flashes | ☐ |
| 8 | First login | Web device list | **Online**, position on the map at the install site | ☐ |
| 9 | Profile applied | Device detail | "Profile applied" has a time; `PARAM#` (raw command) shows the profile values | ☐ |
| 10 | Ignition | Key on, key off | ACC on/off events; status follows the key | ☐ |
| 11 | Engine cut test | **Vehicle stopped**, parking brake on, engine idling: Engine cut (double confirmation) | Engine stops within seconds; cut state shown | ☐ |
| 12 | Engine restore | Engine restore | Engine starts again; cut state cleared | ☐ |
| 13 | SOS (if fitted) | Hold the button 3 s | SOS event in the web; acknowledge it | ☐ |
| 14 | Vendor platform | §4: device is off gps16888, vendor password changed | | ☐ |
| 15 | Sign-off | Installer and fleet manager sign | | ☐ |

Signatures: Installer ____________________ Fleet manager ____________________

## 3. Physical install

| Device wire | Vehicle | Check |
|-------------|---------|-------|
| Red (4-pin) | +12/24 V **permanent** (battery or permanent fuse) through the **2 A fuse** | 12–14 V with key off |
| Black (4-pin) | Chassis ground or battery − | < 0.1 Ω to battery − |
| Orange (4-pin) | ACC: a wire live **only with the key in ON** | 0 V key off, 12 V key on |
| Yellow (4-pin) | Relay pin **86**; relay pin **85** to battery + | |
| Relay contacts | Fuel pump wire cut and joined through **30 and 87a** (normally closed) | Engine starts with the relay unpowered |
| 2-pin SOS | SOS button within the driver's reach, hidden | Labeled before connecting |
| 2-pin microphone | Microphone in the cabin (only if F31 is used; legal review first, D8) | Labeled before connecting |

- 30/87a means a tracker without power never stops the vehicle; only an energized relay cuts the pump.
- Never install the cut on a line that also feeds brakes, steering or lights.
- Metallized window film blocks GPS and cellular: mount below the dashboard plastic, not behind it.

## 4. Moving devices off the vendor platform (gps16888)

Devices bought pre-configured may point to `www.gps16888.com` (login = IMEI, default password `123456`).

| # | Step | How |
|---|------|-----|
| 1 | Check where it points | SMS `SERVER#` |
| 2 | Log in to the vendor platform | `www.gps16888.com`, user = IMEI, password `123456` |
| 3 | **Change the vendor password** at once | Strong random password, stored in the company password manager; anyone with `123456` could track or cut the vehicle |
| 4 | Remove the device / account from the vendor platform if it allows it | Vendor UI |
| 5 | Point it to our server | SMS `SERVER,1,gps.nextlogsrl.com,5023,0#` (and `APN,<operator APN>,,#` if the SIM changed) |
| 6 | Confirm | Online in our web; `SERVER#` shows our domain |
| 7 | Vendor SIMs | Replace with Nextlog SIMs (in Nextlog's name, plan §11); re-run steps 2–5 of §2 |
| 8 | Device command password | Change `000000` if the firmware allows it (field test row 45) and update it in the web settings |

Ask dimax to ship future batches with `SERVER,1,gps.nextlogsrl.com,5023,0#` already set.

## 5. Batch tracking

| Batch | Vehicles | Registered | Installed | Online | Profile | Cut test | Signed off |
|-------|----------|-----------|-----------|--------|---------|----------|------------|
| 1 (pilot) | 5 | | | | | | |
| 2 | 25 | | | | | | |
| 3 | 35 | | | | | | |
| 4 | 35 | | | | | | |

Start with a pilot of 5 vehicles for a week before the next batches. Problems: [`runbooks/device-offline.md`](runbooks/device-offline.md), [`runbooks/engine-cut-failed.md`](runbooks/engine-cut-failed.md).
