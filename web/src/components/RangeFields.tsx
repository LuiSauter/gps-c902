// Date-time range inputs in La Paz time, with presets and the 31-day cap.
import { useQuery } from '@tanstack/react-query';
import { api } from '../api/client';
import { keys } from '../api/keys';
import { es } from '../i18n/es';
import { fromLaPazInput, hoursAgo, startOfLaPazDay, toIsoSeconds, toLaPazInput } from '../lib/time';
import { deviceLabel } from '../lib/vehicle';

export interface RangeInputs {
  from: string;
  to: string;
}

export function rangeInputsFromIso(from: string, to: string): RangeInputs {
  return { from: toLaPazInput(from), to: toLaPazInput(to) };
}

export function presetRange(preset: 'today' | 'yesterday' | 'last24h' | 'last7d', now = Date.now()): RangeInputs {
  switch (preset) {
    case 'today':
      return rangeInputsFromIso(startOfLaPazDay(now), toIsoSeconds(now));
    case 'yesterday':
      return rangeInputsFromIso(startOfLaPazDay(now, 1), startOfLaPazDay(now));
    case 'last24h':
      return rangeInputsFromIso(hoursAgo(24, now), toIsoSeconds(now));
    case 'last7d':
      return rangeInputsFromIso(startOfLaPazDay(now, 7), toIsoSeconds(now));
  }
}

export function toIsoRange(r: RangeInputs): { from: string | null; to: string | null } {
  return { from: fromLaPazInput(r.from), to: fromLaPazInput(r.to) };
}

export function RangeFields({ value, onChange }: { value: RangeInputs; onChange: (r: RangeInputs) => void }) {
  return (
    <div className="range-fields">
      <label>
        <span>{es.time.from}</span>
        <input type="datetime-local" value={value.from} onChange={(ev) => onChange({ ...value, from: ev.target.value })} />
      </label>
      <label>
        <span>{es.time.to}</span>
        <input type="datetime-local" value={value.to} onChange={(ev) => onChange({ ...value, to: ev.target.value })} />
      </label>
      <div className="presets">
        {(['today', 'yesterday', 'last24h', 'last7d'] as const).map((p) => (
          <button key={p} type="button" className="btn-small" onClick={() => onChange(presetRange(p))}>
            {es.time.presets[p]}
          </button>
        ))}
      </div>
      <span className="field-hint">{es.time.tzNote}</span>
    </div>
  );
}

export function DeviceSelect({
  value,
  onChange,
  allLabel,
  label,
}: {
  value: number | undefined;
  onChange: (id: number | undefined) => void;
  allLabel?: string;
  label: string;
}) {
  const devices = useQuery({ queryKey: keys.devices, queryFn: api.devices });
  return (
    <label>
      <span>{label}</span>
      <select value={value ?? ''} onChange={(ev) => onChange(ev.target.value ? Number(ev.target.value) : undefined)}>
        <option value="">{allLabel ?? es.history.selectDevice}</option>
        {devices.data?.map((d) => (
          <option key={d.id} value={d.id}>
            {deviceLabel(d)}
          </option>
        ))}
      </select>
    </label>
  );
}
