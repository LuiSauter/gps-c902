# Deploy GPS C902 with Coolify

Use the root `compose.yaml` to run the web app, API and TCP tracker gateway in one `app` service, with a private PostgreSQL database in `db`. Coolify handles HTTPS; the tracker connects directly over TCP.

## Set up the resource

1. In Coolify, use the `gps-c902` project and create a Git-based resource with the **Compose** build strategy. Select `main`, base directory `/`, and Compose location `/compose.yaml`. The repository must be reachable by Coolify and contain the Compose file and its `Dockerfile`.
2. Under the `app` service, set the domain with the container port, for example `https://gps.example.com:8080`. Point the domain's DNS record at the VPS and let Coolify terminate HTTPS. Browsers open `https://gps.example.com` without `:8080`.
3. Set these variables in Coolify before deploying:

   | Variable | Value |
   |---|---|
   | `FLEET_PUBLIC_URL` | Public HTTPS URL, with no `:8080` (for example `https://gps.example.com`). |
   | `POSTGRES_PASSWORD` | A fresh, private hex password, generated with `openssl rand -hex 32`. Hex is safe in the database URL used by Compose. |
   | `ADMIN_EMAIL` | Email for the first operator account. |
   | `ADMIN_PASSWORD` | A strong, unique password for that account (minimum 8 characters). |
   | `VITE_MAPTILER_KEY` | Optional public map key. This is a build argument, not a secret. |

   Keep `POSTGRES_PASSWORD` and `ADMIN_PASSWORD` runtime-only; do not enable them for builds. Leave **Connect to predefined network** off to keep `db` on the stack's own network.

4. Deploy. Open **TCP 5023** in the cloud firewall for the GPS. Do not publish PostgreSQL (`5432`) or the app's HTTP port (`8080`) on the VPS. Keep the `postgres-data` volume across redeploys; deleting it deletes database data. Do not change only the Coolify password variable to rotate an initialized database's password; rotate it in PostgreSQL as well.

## Verify before sending SMS

From outside the VPS, run the following with your own hostname and VPS public IP:

```sh
curl -fsS https://gps.example.com/api/health
nc -vz VPS_PUBLIC_IP 5023
```

The first command checks the web route; the second checks the direct TCP port, not GPS login or positioning. After both work, sign in and use **Vincular vehículo** to generate the setup SMS. If the web domain is behind an HTTP-only CDN or proxy, use the VPS public IP or a DNS-only hostname for the tracker. The field test is complete when the first real position appears on the map.

Reference: [Coolify Docker Compose documentation](https://coolify.io/docs/applications/builds/docker-compose).
