# GPS C902 fleet tracker

Our own tracking platform for the **dimax C902** 4G GPS tracker (GT06 protocol). It has two parts:

- **Backend:** one Rust program, `fleet-server`. It receives the GPS devices on TCP port 5023, stores the data in PostgreSQL and serves the API on port 8080.
- **Frontend:** a React web app in `web/`.

This guide runs both on your Mac (localhost) so you can test the GPS.

## 1. Install the tools (once)

```bash
# Homebrew: https://brew.sh
brew install postgresql@17 node@24
brew services start postgresql@17

# Rust
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

If you already have PostgreSQL running locally, keep it and skip the `postgresql@17` lines.

## 2. Create the database

```bash
createdb fleet
```

## 3. Backend: create the `.env` file

Run this from the repository root. It writes the file `.env` next to `env.example`:

```bash
cat > .env <<EOF
FLEET_DATABASE_URL=postgres://$(whoami)@localhost:5432/fleet
ADMIN_EMAIL=you@example.com
ADMIN_PASSWORD=change-me-please
FLEET_HTTP_ADDR=127.0.0.1:8080
FLEET_GT06_ADDR=0.0.0.0:5023
FLEET_WEB_DIR=./web/dist
FLEET_PUBLIC_URL=http://localhost:8080
RUST_LOG=info
EOF
```

Then edit `.env` and set your own `ADMIN_EMAIL` and `ADMIN_PASSWORD` (8 characters or more).

- The admin user is created the first time the backend starts. Later changes to `ADMIN_PASSWORD` do not touch it; change the password from the web.
- All the variables are listed in `env.example` and explained in [`docs/config.md`](docs/config.md).
- `.env` is ignored by git, so your password never reaches the repository.

## 4. Start the backend

```bash
cargo run --release -p server --bin fleet-server -- serve
```

The first build takes a few minutes. The database tables are created automatically. Leave this terminal open.

## 5. Frontend: create the `web/.env` file

In a second terminal, from the repository root:

```bash
cat > web/.env <<'EOF'
VITE_MAPTILER_KEY=
API_PROXY_TARGET=http://localhost:8080
EOF
```

- `VITE_MAPTILER_KEY` is optional. Leave it empty to use OpenStreetMap tiles.
- Variables that start with `VITE_` end up inside the browser code. Never put a password or a secret there.

## 6. Start the frontend

```bash
cd web
npm install
npm run dev
```

Open **http://localhost:5173** and log in with your `ADMIN_EMAIL` and `ADMIN_PASSWORD`.

## 7. Register the GPS

In the web, press **Vincular vehículo** (on the map or on **Vehículos**). It guides you through every step: vehicle, IMEI (15 digits, printed on the device label) and SIM, wiring, the setup SMS, and waiting for the first position.

Only registered IMEIs are shown in the app. Unknown devices are answered but kept apart.

## 8. Connect the real C902

The GPS connects over the mobile network, so it must reach your Mac from the internet.

1. In `.env`, keep `FLEET_GT06_ADDR=0.0.0.0:5023`.
2. On the office router, forward **TCP port 5023** to your Mac's local IP (System Settings → Network). If the macOS firewall asks, allow `fleet-server`.
3. Find the office public IP: `curl ifconfig.me`.
4. Put a data SIM without a PIN in the C902, power it with 12 V (see [`docs/field-test.md`](docs/field-test.md) for the bench wiring), and send it these 2 SMS from any phone:

   ```text
   APN,<your operator APN>,,#
   SERVER,0,<office public IP>,5023,0#
   ```

5. Within a minute the device appears online on the map. The backend sends the rest of the configuration automatically.

For near real-time tracking, open the vehicle and set **Perfil de configuración → Intervalos de reporte** to 5 s with the engine on (the C902 minimum; the engine-off interval accepts 5-1800 s). Shorter intervals use more mobile data on the SIM. Besides the timer, the device also reports on heading changes and when the engine turns on or off; the vehicle and trip views show the reason of each report.

To see the raw bytes the device sends, stop the backend and run the capture mode instead (no database needed):

```bash
cargo run --release -p server --bin fleet-server -- capture --out capture.log
```

## Optional: simulated GPS

To test without the device, register the IMEIs `860000000000000` to `860000000000004` in the web, then run:

```bash
cargo run -p simulator --bin c902-sim -- --devices 5 --imei-base 860000000000000 --scenario normal
```

Use `--scenario alarms` for SOS and power-cut alarms, or `--scenario offline` for buffered positions. Stop it with Ctrl+C.

## Optional: simulate 10 vehicles locally

The `fleet` scenario drives 10 simulated vehicles around Santa Cruz de la Sierra, each with its own behavior: two normal drivers, speeding above 80 km/h, harsh acceleration and braking, idling with the engine on, a delivery van with long stops, a long continuous drive, an odometer crossing 5,000 km, a vehicle that loses coverage and re-uploads its positions, and one parked. They report every 5 seconds.

The vehicles drive closed loops on real streets of the city (the 1er, 2do, 3er and 4to anillo, Av. Brasil, Av. Alemania, Av. Cristo Redentor, Av. San Martín, Av. Grigotá, Av. Santos Dumont, Av. Roca y Coronado and others), slowing down at corners and roundabouts. The loops were generated once from OpenStreetMap road data with `crates/simulator/tools/gen-routes.py` (one request to the public OSRM router) and are stored in `crates/simulator/src/santa_cruz_routes.rs`; the simulator, its build and its tests never use the network. Map data © OpenStreetMap contributors, ODbL (https://www.openstreetmap.org/copyright).

Use it **only against your local server** (localhost). Never point it, or the registration below, at the production server: the simulated vehicles are test data.

1. Start the backend (step 4) and the frontend (step 6), and log in once at http://localhost:5173.
2. In a third terminal, from the repository root, register the 10 simulated IMEIs listed in `crates/simulator/fleet.csv` with your `ADMIN_EMAIL` (it asks for the password):

   ```bash
   SERVER_URL=http://localhost:8080 deploy/register-devices.sh crates/simulator/fleet.csv you@example.com
   ```

   Running it again is safe: vehicles that already exist are skipped.

3. Start the simulated fleet (it connects to `127.0.0.1:5023`, the local backend):

   ```bash
   cargo run -p simulator --bin c902-sim -- --scenario fleet
   ```

4. Watch the 10 vehicles move on the map. Stop the simulator with Ctrl+C. To remove them, delete the `SIM` vehicles from **Vehículos**.

## Tests

```bash
cargo test --workspace
cd web && npm test -- --run
```

The backend tests create their own temporary databases and delete them when they finish.

## More

| Topic | Document |
|-------|----------|
| Development plan | [`docs/plan.md`](docs/plan.md) |
| Device reference (features, wiring, protocol) | [`docs/c902-device.md`](docs/c902-device.md) |
| API contract | [`docs/api.md`](docs/api.md) |
| Configuration variables | [`docs/config.md`](docs/config.md) |
| Bench and vehicle test | [`docs/field-test.md`](docs/field-test.md) |
| Coolify deployment | [`deploy/coolify.md`](deploy/coolify.md) |
| Server installation (AlmaLinux, later) | [`deploy/README.md`](deploy/README.md) |
