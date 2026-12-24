// Settings (engine-cut speed limit D10, command password, APN/server for setup SMS F41/F42),
// fleet-wide navigation event thresholds (harsh driving, stops/trips, idling, continuous
// driving, maintenance by km) and browser push (T7). Viewers see the values read-only.
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { useEffect, useState } from 'react';
import { api } from '../api/client';
import { keys } from '../api/keys';
import type { Settings } from '../api/types';
import { useAuth } from '../auth/auth';
import { PushToggle } from '../components/PushToggle';
import { ErrorBox, Field, Loading } from '../components/ui';
import { es } from '../i18n/es';

type NavigationKey =
  | 'harsh_accel_kmh_per_s'
  | 'harsh_brake_kmh_per_s'
  | 'stop_speed_kmh'
  | 'min_stop_minutes'
  | 'idle_minutes'
  | 'continuous_driving_minutes'
  | 'maintenance_interval_km';

/** Navigation thresholds with their limits (docs/api.md "Other rules"). */
export const NAVIGATION_FIELDS: readonly { field: NavigationKey; min: number; max: number; label: string; hint?: string }[] = [
  { field: 'harsh_accel_kmh_per_s', min: 1, max: 50, label: es.settings.harshAccel },
  { field: 'harsh_brake_kmh_per_s', min: 1, max: 50, label: es.settings.harshBrake },
  { field: 'stop_speed_kmh', min: 0, max: 20, label: es.settings.stopSpeed, hint: es.settings.hints.stopSpeed },
  { field: 'min_stop_minutes', min: 1, max: 120, label: es.settings.minStop },
  { field: 'idle_minutes', min: 1, max: 240, label: es.settings.idleMinutes, hint: es.settings.hints.idleMinutes },
  {
    field: 'continuous_driving_minutes',
    min: 15,
    max: 720,
    label: es.settings.continuousDriving,
    hint: es.settings.hints.continuousDriving,
  },
  { field: 'maintenance_interval_km', min: 0, max: 100000, label: es.settings.maintenanceKm, hint: es.settings.hints.maintenanceKm },
];

type Form = {
  engine_cut_max_speed_kmh: string;
  command_password: string;
  apn: string;
  server_domain: string;
  server_port: string;
} & Record<NavigationKey, string>;

const toForm = (s: Settings): Form => ({
  engine_cut_max_speed_kmh: String(s.engine_cut_max_speed_kmh),
  command_password: s.command_password ?? '',
  apn: s.apn,
  server_domain: s.server_domain,
  server_port: String(s.server_port),
  harsh_accel_kmh_per_s: String(s.harsh_accel_kmh_per_s),
  harsh_brake_kmh_per_s: String(s.harsh_brake_kmh_per_s),
  stop_speed_kmh: String(s.stop_speed_kmh),
  min_stop_minutes: String(s.min_stop_minutes),
  idle_minutes: String(s.idle_minutes),
  continuous_driving_minutes: String(s.continuous_driving_minutes),
  maintenance_interval_km: String(s.maintenance_interval_km),
});

const WHOLE_NUMBER_RE = /^\d+$/;

/** docs/api.md "Other rules": 1-16 letters or digits. */
export const COMMAND_PASSWORD_RE = /^[A-Za-z0-9]{1,16}$/;

export function validateSettings(f: Form, withPassword: boolean): Partial<Record<keyof Form, string>> {
  const e: Partial<Record<keyof Form, string>> = {};
  const speed = Number(f.engine_cut_max_speed_kmh);
  if (f.engine_cut_max_speed_kmh.trim() === '' || !(speed >= 0 && speed <= 120)) e.engine_cut_max_speed_kmh = es.settings.errors.speed;
  if (withPassword && !COMMAND_PASSWORD_RE.test(f.command_password)) e.command_password = es.settings.errors.password;
  const port = Number(f.server_port);
  if (!Number.isInteger(port) || port < 1 || port > 65535) e.server_port = es.settings.errors.port;
  if (!f.server_domain.trim()) e.server_domain = es.settings.errors.domain;
  for (const { field, min, max } of NAVIGATION_FIELDS) {
    const raw = f[field].trim();
    const n = Number(raw);
    if (!WHOLE_NUMBER_RE.test(raw) || n < min || n > max) e[field] = es.settings.errors.range(min, max);
  }
  return e;
}

export function SettingsPage() {
  const { isOperator } = useAuth();
  const qc = useQueryClient();
  const settings = useQuery({ queryKey: keys.settings, queryFn: api.settings });
  const [form, setForm] = useState<Form | null>(null);
  const [saved, setSaved] = useState(false);
  useEffect(() => {
    if (settings.data) setForm(toForm(settings.data));
  }, [settings.data]);
  const save = useMutation({
    mutationFn: (body: Partial<Settings>) => api.updateSettings(body),
    onSuccess: (s) => {
      qc.setQueryData(keys.settings, s);
      setSaved(true);
      setTimeout(() => setSaved(false), 2500);
    },
  });
  const withPassword = settings.data?.command_password !== undefined;
  const errors = form ? validateSettings(form, withPassword) : {};
  const ro = !isOperator;
  const set = (k: keyof Form) => (ev: React.ChangeEvent<HTMLInputElement>) => form && setForm({ ...form, [k]: ev.target.value });

  return (
    <div className="page">
      <h1>{es.settings.title}</h1>
      <div className="detail-grid">
        <section className="card">
          <h3>{es.settings.server}</h3>
          {settings.isPending && <Loading />}
          <ErrorBox error={settings.error} />
          {form && (
            <form
              className="stack"
              noValidate
              onSubmit={(ev) => {
                ev.preventDefault();
                if (ro || Object.keys(errors).length) return;
                save.mutate({
                  engine_cut_max_speed_kmh: Number(form.engine_cut_max_speed_kmh),
                  ...(withPassword ? { command_password: form.command_password } : {}),
                  apn: form.apn.trim(),
                  server_domain: form.server_domain.trim(),
                  server_port: Number(form.server_port),
                  ...Object.fromEntries(NAVIGATION_FIELDS.map(({ field }) => [field, Number(form[field])])),
                });
              }}
            >
              <fieldset disabled={ro}>
                <Field label={es.settings.engineCutMax} error={errors.engine_cut_max_speed_kmh}>
                  {(id) => <input id={id} type="number" min={0} max={120} value={form.engine_cut_max_speed_kmh} onChange={set('engine_cut_max_speed_kmh')} />}
                </Field>
                {withPassword && (
                  <Field label={es.settings.commandPassword} error={errors.command_password}>
                    {(id) => <input id={id} className="mono" autoComplete="off" maxLength={16} value={form.command_password} onChange={set('command_password')} />}
                  </Field>
                )}
                <Field label={es.settings.apn}>{(id) => <input id={id} value={form.apn} onChange={set('apn')} />}</Field>
                <div className="grid-2">
                  <Field label={es.settings.serverDomain} error={errors.server_domain}>
                    {(id) => <input id={id} value={form.server_domain} onChange={set('server_domain')} />}
                  </Field>
                  <Field label={es.settings.serverPort} error={errors.server_port}>
                    {(id) => <input id={id} type="number" min={1} max={65535} value={form.server_port} onChange={set('server_port')} />}
                  </Field>
                </div>
              </fieldset>
              <h3>{es.settings.navigation}</h3>
              <p className="muted small">{es.settings.navigationHint}</p>
              <fieldset disabled={ro}>
                <div className="grid-2">
                  {NAVIGATION_FIELDS.map(({ field, min, max, label, hint }) => (
                    <Field key={field} label={label} error={errors[field]} {...(hint ? { hint } : {})}>
                      {(id) => <input id={id} type="number" min={min} max={max} step={1} value={form[field]} onChange={set(field)} />}
                    </Field>
                  ))}
                </div>
              </fieldset>
              <ErrorBox error={save.error} />
              {saved && <div className="ok-box">{es.app.saved}</div>}
              {isOperator ? (
                <div className="row-end">
                  <button type="submit" className="btn-primary" disabled={save.isPending || Object.keys(errors).length > 0}>
                    {es.app.save}
                  </button>
                </div>
              ) : (
                <p className="muted">{es.app.readOnly}</p>
              )}
            </form>
          )}
        </section>
        <PushToggle />
      </div>
    </div>
  );
}
