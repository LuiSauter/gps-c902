// Global banner for critical events arriving over the live stream (sos, power_cut, removal, jammer, fuel_cut).
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { useNavigate } from 'react-router-dom';
import { api } from '../api/client';
import { keys } from '../api/keys';
import { useAuth } from '../auth/auth';
import { es } from '../i18n/es';
import { useLive } from '../live/LiveProvider';
import { applyLiveMessage } from '../live/reducer';
import { formatLaPaz } from '../lib/time';
import { deviceLabel } from '../lib/vehicle';

export function AlertBanner() {
  const { alerts, dismiss, dismissAll } = useLive();
  const { isOperator } = useAuth();
  const navigate = useNavigate();
  const qc = useQueryClient();
  const devices = useQuery({ queryKey: keys.devices, queryFn: api.devices });
  const ack = useMutation({
    mutationFn: api.ackEvent,
    onSuccess: (e) => {
      applyLiveMessage(qc, { type: 'event', data: e });
      dismiss(e.id);
    },
  });
  const top = alerts[0];
  if (!top) return null;
  const device = devices.data?.find((d) => d.id === top.device_id);
  return (
    <div className="alert-banner" role="alert">
      <div className="alert-text">
        <strong>{es.alert.title(es.events.types[top.type], deviceLabel(device, top.device_id))}</strong>
        <span className="alert-time">{formatLaPaz(top.time)}</span>
        {alerts.length > 1 && <span className="alert-more">{es.alert.more(alerts.length - 1)}</span>}
      </div>
      <div className="alert-actions">
        <button type="button" onClick={() => navigate(`/vehicles/${top.device_id}`)}>
          {es.alert.view}
        </button>
        {isOperator && (
          <button type="button" disabled={ack.isPending} onClick={() => ack.mutate(top.id)}>
            {es.events.acknowledge}
          </button>
        )}
        <button type="button" onClick={() => dismiss(top.id)}>
          {es.alert.dismiss}
        </button>
        {alerts.length > 1 && (
          <button type="button" onClick={dismissAll}>
            {es.alert.dismissAll}
          </button>
        )}
      </div>
    </div>
  );
}
