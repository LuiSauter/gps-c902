// Vehicle detail: status (F33-F40), last position with address (F48), commands (F06, F27-F30,
// F45, F46), command history, config profile (F08, F14-F19, F25, F26, F32, F43, F44),
// setup SMS (F41, F42) and remote listening (F31).
import { useQuery } from '@tanstack/react-query';
import * as maplibregl from 'maplibre-gl';
import { useEffect, useRef } from 'react';
import { Link, useParams } from 'react-router-dom';
import { api } from '../api/client';
import { keys } from '../api/keys';
import type { Device } from '../api/types';
import { useAuth } from '../auth/auth';
import { Level, OnlineBadge } from '../components/Badges';
import { CommandHistory } from '../components/CommandHistory';
import { CommandPanel } from '../components/CommandPanel';
import { ListenCabin, SetupSmsSection } from '../components/DeviceExtras';
import { ProfileEditor } from '../components/ProfileEditor';
import { ErrorBox, Loading } from '../components/ui';
import { es } from '../i18n/es';
import { formatLaPaz } from '../lib/time';
import { useNow } from '../lib/useNow';
import { reportReason } from '../lib/vehicle';
import { createVehicleMarkerEl, updateVehicleMarkerEl } from '../map/markers';
import { useMap } from '../map/useMap';

function StatusGrid({ device }: { device: Device }) {
  const s = device.status;
  const p = device.last_position;
  const item = (label: string, value: React.ReactNode) => (
    <div className="kv">
      <dt>{label}</dt>
      <dd>{value}</dd>
    </div>
  );
  return (
    <section className="card">
      <h3>{es.vehicle.status}</h3>
      <dl className="kv-grid">
        {item(es.vehicle.acc, s ? (s.acc ? es.vehicle.accOn : es.vehicle.accOff) : es.app.none)}
        {item(es.vehicle.speed, p ? es.vehicle.kmh(p.speed_kmh) : es.app.none)}
        {item(
          es.vehicle.fuelState,
          s ? <span className={`badge ${s.fuel_cut ? 'badge-crit' : 'badge-ok'}`}>{s.fuel_cut ? es.vehicle.fuelCut : es.vehicle.fuelOk}</span> : es.app.none,
        )}
        {item(es.vehicle.odometer, p?.mileage_km != null ? es.vehicle.km(p.mileage_km) : es.app.none)}
        {item(es.vehicle.voltage, s?.external_voltage != null ? es.vehicle.volts(s.external_voltage) : es.app.none)}
        {item(
          es.vehicle.battery,
          s ? (
            <>
              <Level value={s.battery_level} max={6} label={es.vehicle.battery} /> {es.vehicle.batteryLevel(s.battery_level)}
            </>
          ) : (
            es.app.none
          ),
        )}
        {item(
          es.vehicle.gsm,
          s ? (
            <>
              <Level value={s.gsm_level} max={4} label={es.vehicle.gsm} /> {es.vehicle.gsmLevel(s.gsm_level)}
            </>
          ) : (
            es.app.none
          ),
        )}
        {item(es.vehicle.charging, s ? (s.charging ? es.vehicle.charging : es.vehicle.notCharging) : es.app.none)}
        {item(
          es.vehicle.satellites,
          p ? `${es.vehicle.satellitesN(p.satellites)}${p.valid_fix ? '' : ` · ${es.vehicle.noFix}`}` : es.app.none,
        )}
        {item(es.vehicle.source, p ? (p.source === 'lbs' ? es.vehicle.sourceLbs : es.vehicle.sourceGps) : es.app.none)}
        {item(es.vehicle.armed, s ? (s.armed ? es.app.yes : es.app.no) : es.app.none)}
        {item(es.vehicle.gpsTracking, s ? (s.gps_tracking ? es.app.yes : es.app.no) : es.app.none)}
        {item(es.vehicle.imei, <span className="mono">{device.imei}</span>)}
        {item(es.vehicle.iccid, <span className="mono">{device.iccid ?? es.app.none}</span>)}
        {item(es.vehicle.simPhone, device.sim_phone || es.app.none)}
        {item(es.vehicle.operator, device.operator || es.app.none)}
        {item(es.vehicle.statusTime, formatLaPaz(s?.time))}
      </dl>
    </section>
  );
}

function LastPosition({ device }: { device: Device }) {
  const container = useRef<HTMLDivElement>(null);
  const map = useMap(container, { zoom: 15 });
  const marker = useRef<maplibregl.Marker | null>(null);
  const p = device.last_position;
  useEffect(() => {
    if (!map || !p) return;
    if (!marker.current) {
      marker.current = new maplibregl.Marker({ element: createVehicleMarkerEl(device, () => {}) }).setLngLat([p.lon, p.lat]).addTo(map);
    } else {
      marker.current.setLngLat([p.lon, p.lat]);
      updateVehicleMarkerEl(marker.current.getElement(), device);
    }
    map.easeTo({ center: [p.lon, p.lat], duration: 600 });
  }, [map, p, device]);
  useEffect(
    () => () => {
      marker.current?.remove();
      marker.current = null;
    },
    [map],
  );
  return (
    <section className="card">
      <h3>{es.vehicle.lastPosition}</h3>
      {p ? (
        <>
          <p>
            <strong>{p.address ?? es.vehicle.noAddress}</strong>
          </p>
          <p className="small muted">
            {formatLaPaz(p.device_time)} · {p.lat.toFixed(6)}, {p.lon.toFixed(6)}
            {p.source === 'lbs' && <> · {es.vehicle.sourceLbs}</>}
            {p.reupload && <> · {es.vehicle.reupload}</>}
            {reportReason(p.upload_mode) && <> · {reportReason(p.upload_mode)}</>}
          </p>
        </>
      ) : (
        <p className="muted">{es.vehicle.noPosition}</p>
      )}
      <div className="mini-map" ref={container} />
    </section>
  );
}

export function VehiclePage() {
  const id = Number(useParams().id);
  const { isOperator } = useAuth();
  const now = useNow();
  const device = useQuery({ queryKey: keys.device(id), queryFn: () => api.device(id), enabled: Number.isFinite(id) });
  const settings = useQuery({ queryKey: keys.settings, queryFn: api.settings });

  if (device.isPending) return <div className="page"><Loading /></div>;
  if (!device.data) {
    return (
      <div className="page">
        <ErrorBox error={device.error} />
        <p>{es.vehicle.notFound}</p>
        <Link to="/">{es.vehicle.back}</Link>
      </div>
    );
  }
  const d = device.data;
  return (
    <div className="page">
      <div className="page-head">
        <div>
          <h1>
            {d.name} <span className="plate">{d.plate}</span>
          </h1>
          <OnlineBadge device={d} now={now} />{' '}
          {d.online || <span className="small muted">{es.vehicle.lastSeen}: {formatLaPaz(d.last_seen_at)}</span>}
        </div>
        <div className="btn-row">
          <Link className="btn" to="/">
            {es.vehicle.back}
          </Link>
          <Link className="btn" to={`/history?device=${d.id}`}>
            {es.vehicle.history}
          </Link>
          {isOperator && <ListenCabin device={d} />}
        </div>
      </div>
      <div className="detail-grid">
        <StatusGrid device={d} />
        <LastPosition device={d} />
        <CommandPanel device={d} maxSpeedKmh={settings.data?.engine_cut_max_speed_kmh} />
        <CommandHistory deviceId={d.id} />
        <ProfileEditor device={d} />
        {isOperator && <SetupSmsSection device={d} />}
      </div>
    </div>
  );
}
