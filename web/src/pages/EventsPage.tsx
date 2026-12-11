// Events inbox (F14-F25): filters, severity colors, acknowledge; live list by default.
import { useQuery } from '@tanstack/react-query';
import { useMemo, useState } from 'react';
import { api } from '../api/client';
import { keys, type EventListFilter } from '../api/keys';
import { EVENT_TYPES, type EventType } from '../api/types';
import { EventsTable } from '../components/EventsTable';
import { DeviceSelect, RangeFields, presetRange, toIsoRange, type RangeInputs } from '../components/RangeFields';
import { ErrorBox, Loading } from '../components/ui';
import { es } from '../i18n/es';
import { hoursAgo, rangeErrorMessage, toIsoSeconds, validateRange } from '../lib/time';

export function EventsPage() {
  const [device, setDevice] = useState<number | undefined>();
  const [type, setType] = useState<EventType | undefined>();
  const [unack, setUnack] = useState(false);
  const [live, setLive] = useState(true);
  const [range, setRange] = useState<RangeInputs>(() => presetRange('last24h'));
  const [liveFrom] = useState(() => hoursAgo(24));
  const [applied, setApplied] = useState<{ from: string; to: string } | null>(null);
  const [formError, setFormError] = useState<string | null>(null);

  const filter: EventListFilter = useMemo(() => {
    const base = live || !applied ? { from: liveFrom, to: liveFrom, live: true } : { ...applied, live: false };
    return {
      ...base,
      ...(device !== undefined ? { device_id: device } : {}),
      ...(type !== undefined ? { type } : {}),
      ...(unack ? { unacknowledged: true } : {}),
    };
  }, [live, applied, liveFrom, device, type, unack]);

  const events = useQuery({
    queryKey: keys.events(filter),
    // live lists always ask up to "now" (also when refetching after a reconnect)
    queryFn: () => api.events(filter.live ? { ...filter, to: toIsoSeconds(Date.now()) } : filter),
  });
  const devices = useQuery({ queryKey: keys.devices, queryFn: api.devices });
  const geofences = useQuery({ queryKey: keys.geofences, queryFn: api.geofences });

  return (
    <div className="page">
      <div className="page-head">
        <h1>{es.events.title}</h1>
        {filter.live && <span className="badge badge-ok">{es.events.live}</span>}
      </div>
      <form
        className="filters card"
        onSubmit={(ev) => {
          ev.preventDefault();
          const iso = toIsoRange(range);
          const err = validateRange(iso.from, iso.to);
          if (err) return setFormError(rangeErrorMessage(err));
          setFormError(null);
          setApplied({ from: iso.from!, to: iso.to! });
          setLive(false);
        }}
      >
        <DeviceSelect label={es.events.device} value={device} onChange={setDevice} allLabel={es.events.allDevices} />
        <label>
          <span>{es.events.type}</span>
          <select value={type ?? ''} onChange={(ev) => setType((ev.target.value || undefined) as EventType | undefined)}>
            <option value="">{es.events.allTypes}</option>
            {EVENT_TYPES.map((t) => (
              <option key={t} value={t}>
                {es.events.types[t]}
              </option>
            ))}
          </select>
        </label>
        <label className="check">
          <input type="checkbox" checked={unack} onChange={(ev) => setUnack(ev.target.checked)} />
          {es.events.unacknowledgedOnly}
        </label>
        <label className="check">
          <input type="checkbox" checked={live} onChange={(ev) => setLive(ev.target.checked)} />
          {es.events.live} ({es.time.presets.last24h})
        </label>
        {!live && (
          <>
            <RangeFields value={range} onChange={setRange} />
            <button type="submit" className="btn-primary">
              {es.app.search}
            </button>
          </>
        )}
        {formError && (
          <div className="error-box" role="alert">
            {formError}
          </div>
        )}
      </form>
      {events.isPending && <Loading />}
      <ErrorBox error={events.error} />
      {events.data && <EventsTable events={events.data} devices={devices.data} geofences={geofences.data} />}
    </div>
  );
}
