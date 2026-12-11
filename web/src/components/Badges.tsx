// Status badges for the vehicle list and detail (F29, F33-F39, F03).
import type { Device } from '../api/types';
import { es } from '../i18n/es';
import { formatAgo, formatLaPaz } from '../lib/time';

export function OnlineBadge({ device, now }: { device: Device; now: number }) {
  return device.online ? (
    <span className="badge badge-ok">{es.vehicle.online}</span>
  ) : (
    <span className="badge badge-off" title={formatLaPaz(device.last_seen_at)}>
      {es.vehicle.offline} · {device.last_seen_at ? formatAgo(device.last_seen_at, now) : es.vehicle.neverSeen}
    </span>
  );
}

export function Level({ value, max, label }: { value: number; max: number; label: string }) {
  return (
    <span className="level" title={label} aria-label={label} role="img">
      {Array.from({ length: max }, (_, i) => (
        <i key={i} className={i < value ? 'on' : ''} style={{ height: `${4 + (i * 8) / max}px` }} />
      ))}
    </span>
  );
}

export function StatusBadges({ device }: { device: Device }) {
  const s = device.status;
  const p = device.last_position;
  return (
    <div className="badges">
      {s && (
        <span className={`badge ${s.acc ? 'badge-ok' : 'badge-muted'}`} title={es.vehicle.acc}>
          {s.acc ? es.vehicle.accOn : es.vehicle.accOff}
        </span>
      )}
      {p && <span className="badge badge-muted">{es.vehicle.kmh(p.speed_kmh)}</span>}
      {s?.fuel_cut && <span className="badge badge-crit">{es.vehicle.fuelCut}</span>}
      {p && (
        <span className={`badge ${p.source === 'lbs' ? 'badge-warn' : 'badge-muted'}`} title={es.vehicle.source}>
          {p.source === 'lbs' ? es.vehicle.sourceLbs : `${es.vehicle.sourceGps} · ${es.vehicle.satellitesN(p.satellites)}`}
        </span>
      )}
      {s && (
        <span className="badge badge-muted" title={es.vehicle.battery}>
          🔋 <Level value={s.battery_level} max={6} label={`${es.vehicle.battery} ${es.vehicle.batteryLevel(s.battery_level)}`} />
        </span>
      )}
      {s && (
        <span className="badge badge-muted" title={es.vehicle.gsm}>
          📶 <Level value={s.gsm_level} max={4} label={`${es.vehicle.gsm} ${es.vehicle.gsmLevel(s.gsm_level)}`} />
        </span>
      )}
      {s?.external_voltage != null && (
        <span className={`badge ${s.external_voltage < 11.8 ? 'badge-warn' : 'badge-muted'}`} title={es.vehicle.voltage}>
          {es.vehicle.volts(s.external_voltage)}
        </span>
      )}
    </div>
  );
}
