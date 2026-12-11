# Runbook: move the fleet to another backend

**Symptom / trigger:** the office server is replaced, the platform moves to a hosted server, or the fleet moves to another tracking system (e.g. Traccar). Also the migration drill (plan §11, T13).

Devices point to `gps.nextlogsrl.com:5023`, never to an IP, so moving means **changing one DNS record**; no SMS to the 100 devices (S4).

## Checks (in order)

| # | Check | How |
|---|-------|-----|
| 1 | DNS TTL is 300 s | `dig gps.nextlogsrl.com` (TTL column of the answer) |
| 2 | New backend speaks GT06 on port 5023 | Traccar: GT06 listens on 5023 by default. Others: their docs |
| 3 | Every IMEI registered on the new backend | Export the device list from our web and import it there |
| 4 | Fresh backup and exports | `sudo systemctl start fleet-backup.service`; CSV reports (`/api/reports/{kind}?format=csv`); raw packets are inside the dump |
| 5 | Ports open on the new host | `nc -vz <new-host> 5023` from outside |

## Actions

1. **Tee mode (parallel run):** in `/etc/fleet-server/fleet-server.env` set `FLEET_TEE_ADDR=<new-host>:5023`, then `sudo systemctl restart fleet-server`. Our server keeps answering the devices and sending commands; the new backend receives a copy of every raw byte stream.
2. **Compare for at least one working day:** positions per device, last positions, alarms, online devices (table in [`../../deploy/README.md`](../../deploy/README.md) §7).
3. **Drill only:** write the result in the ODD log, comment `FLEET_TEE_ADDR` out, `sudo systemctl restart fleet-server`. Stop here.
4. **Switch:** point the DNS `A` record `gps.nextlogsrl.com` to the new IP. New connections go there within ≈5 min. Devices holding a long-lived connection move on their next reconnect; send a `reset` command from our web to the stragglers.
5. **Watch** `connected_devices` on our `/api/health` fall to 0 while the new backend fills up. Keep our server running for history until all 100 moved.
6. **Web address:** if the web moves too, ports 80/443 must be open on the new host; Caddy (or its equivalent) issues the certificate once DNS points there.
7. **Same software on a new server:** restore the newest dump there first ([`restore-from-backup.md`](restore-from-backup.md)); right before the switch stop `fleet-server` on the old server, take a last dump, restore it on the new one, start it, then switch DNS.
8. **Roll back** at any time: point DNS back to the old IP (TTL 300).

## After the move

- [ ] All 100 devices online on the new backend.
- [ ] A status query (`STATUS#`) works from the new backend.
- [ ] Old server: final backup kept off-site; tee mode off.
- [ ] Uptime monitors and backups point to the new host.
