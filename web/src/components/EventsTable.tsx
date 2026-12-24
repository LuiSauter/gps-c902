// Events table with severity colors and acknowledge (operators) — F14-F25.
import { useMutation, useQueryClient } from '@tanstack/react-query';
import { Link } from 'react-router-dom';
import { api } from '../api/client';
import type { Device, FleetEvent, Geofence } from '../api/types';
import { useAuth } from '../auth/auth';
import { es } from '../i18n/es';
import { applyLiveMessage } from '../live/reducer';
import { formatDuration, formatLaPaz } from '../lib/time';
import { deviceLabel } from '../lib/vehicle';
import { ErrorBox } from './ui';

const kmFormat = new Intl.NumberFormat('es-BO', { maximumFractionDigits: 1 });

export function eventDetails(e: FleetEvent, geofences?: Geofence[]): string {
  const d = e.details ?? {};
  if (typeof d.speed_kmh === 'number' && typeof d.limit_kmh === 'number') return es.events.detailSpeed(d.speed_kmh, d.limit_kmh);
  // Navigation events (computed by the server from speed, distance and odometer).
  if (typeof d.from_kmh === 'number' && typeof d.to_kmh === 'number' && typeof d.rate_kmh_per_s === 'number') {
    return es.events.detailHarsh(d.from_kmh, d.to_kmh, d.rate_kmh_per_s);
  }
  if (d.source === 'device' && (e.type === 'harsh_acceleration' || e.type === 'harsh_braking')) return es.events.detailDevice;
  if (typeof d.distance_km === 'number' && typeof d.duration_secs === 'number') {
    return es.events.detailTrip(kmFormat.format(d.distance_km), formatDuration(d.duration_secs));
  }
  if (typeof d.duration_secs === 'number') return es.events.detailDuration(formatDuration(d.duration_secs));
  if (typeof d.odometer_km === 'number' && typeof d.milestone_km === 'number') {
    return es.events.detailMaintenance(d.odometer_km, d.milestone_km);
  }
  if (typeof d.geofence_id === 'number') {
    const g = geofences?.find((x) => x.id === d.geofence_id);
    return es.events.detailGeofence(g?.name ?? `#${d.geofence_id}`);
  }
  if (typeof d.voltage === 'number') return es.events.detailVoltage(d.voltage);
  if (d.reason === 'jammer') return es.events.detailJammer;
  if (typeof d.requested_by === 'string') return es.events.detailRequestedBy(d.requested_by);
  const entries = Object.entries(d);
  return entries.length ? entries.map(([k, v]) => `${k}: ${String(v)}`).join(', ') : '';
}

export function EventsTable({
  events,
  devices,
  geofences,
}: {
  events: FleetEvent[];
  devices: Device[] | undefined;
  geofences?: Geofence[];
}) {
  const { isOperator } = useAuth();
  const qc = useQueryClient();
  const ack = useMutation({
    mutationFn: api.ackEvent,
    onSuccess: (e) => applyLiveMessage(qc, { type: 'event', data: e }),
  });
  if (events.length === 0) return <p className="muted">{es.events.none}</p>;
  return (
    <>
      <ErrorBox error={ack.error} />
      <div className="table-wrap">
        <table className="table events-table">
          <thead>
            <tr>
              <th>{es.events.time}</th>
              <th>{es.events.device}</th>
              <th>{es.events.type}</th>
              <th>{es.events.details}</th>
              <th>{es.events.location}</th>
              <th>{es.app.actions}</th>
            </tr>
          </thead>
          <tbody>
            {events.map((e) => {
              const d = devices?.find((x) => x.id === e.device_id);
              return (
                <tr key={e.id} className={`sev-row sev-${e.severity}${e.acknowledged_at ? ' acked' : ''}`}>
                  <td className="nowrap">{formatLaPaz(e.time)}</td>
                  <td>
                    <Link to={`/vehicles/${e.device_id}`}>{deviceLabel(d, e.device_id)}</Link>
                  </td>
                  <td>
                    <span className={`badge sev-${e.severity}`} title={es.events.severities[e.severity]}>
                      {es.events.types[e.type] ?? e.type}
                    </span>
                  </td>
                  <td className="small">{eventDetails(e, geofences)}</td>
                  <td className="small">
                    {e.lat != null && e.lon != null ? (
                      <a href={`https://www.openstreetmap.org/?mlat=${e.lat}&mlon=${e.lon}#map=17/${e.lat}/${e.lon}`} target="_blank" rel="noopener">
                        {e.lat.toFixed(5)}, {e.lon.toFixed(5)}
                      </a>
                    ) : (
                      es.app.none
                    )}
                  </td>
                  <td>
                    {e.acknowledged_at ? (
                      <span className="small muted">{es.events.acknowledgedBy(e.acknowledged_by ?? '?', formatLaPaz(e.acknowledged_at))}</span>
                    ) : (
                      isOperator && (
                        <button type="button" disabled={ack.isPending} onClick={() => ack.mutate(e.id)}>
                          {es.events.acknowledge}
                        </button>
                      )
                    )}
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
    </>
  );
}
