// Config profile editor (F08, F14-F19, F25, F26, F32, F43, F44). Saved with PATCH /api/devices/{id};
// the server applies it to the device automatically (T5) and reports profile_applied_at.
import { useMutation, useQueryClient } from '@tanstack/react-query';
import { useEffect, useState } from 'react';
import { api } from '../api/client';
import { keys } from '../api/keys';
import { ALARM_MODES, ALARM_NAMES, type AlarmMode, type ConfigProfile, type Device } from '../api/types';
import { useAuth } from '../auth/auth';
import { es } from '../i18n/es';
import { applyLiveMessage } from '../live/reducer';
import { PROFILE_LIMITS, validateProfile } from '../lib/profile';
import { formatLaPaz } from '../lib/time';
import { ErrorBox, Field } from './ui';

interface Draft {
  profile: ConfigProfile;
  timerOn: string;
  timerOff: string;
  overspeed: string;
}

function toDraft(p: ConfigProfile): Draft {
  return {
    profile: structuredClone(p),
    timerOn: String(p.timer_acc_on_secs),
    timerOff: String(p.timer_acc_off_secs),
    overspeed: p.overspeed_kmh === null ? '' : String(p.overspeed_kmh),
  };
}

function fromDraft(d: Draft): ConfigProfile {
  const num = (s: string) => (s.trim() === '' ? Number.NaN : Number(s));
  return {
    ...d.profile,
    timer_acc_on_secs: num(d.timerOn),
    timer_acc_off_secs: num(d.timerOff),
    center_numbers: d.profile.center_numbers.map((n) => n.trim()).filter((n) => n !== ''),
    timezone: d.profile.timezone.trim(),
    overspeed_kmh: d.overspeed.trim() === '' ? null : num(d.overspeed),
  };
}

export function ProfileEditor({ device }: { device: Device }) {
  const { isOperator } = useAuth();
  const qc = useQueryClient();
  const [draft, setDraft] = useState<Draft>(() => toDraft(device.profile));
  const [dirty, setDirty] = useState(false);
  const [touched, setTouched] = useState(false);
  const serverProfile = JSON.stringify(device.profile);

  useEffect(() => {
    if (!dirty) setDraft(toDraft(JSON.parse(serverProfile) as ConfigProfile));
  }, [serverProfile, dirty]);

  const profile = fromDraft(draft);
  const errors = validateProfile(profile);
  const hasErrors = Object.keys(errors).length > 0;
  const showErr = (k: keyof typeof errors) => (touched || dirty ? errors[k] : undefined);
  const ro = !isOperator;

  const save = useMutation({
    mutationFn: (p: ConfigProfile) => api.updateDevice(device.id, { profile: p }),
    onSuccess: (d) => {
      qc.setQueryData(keys.device(d.id), d);
      void qc.invalidateQueries({ queryKey: keys.devices });
      void qc.invalidateQueries({ queryKey: keys.commands(d.id) });
      setDirty(false);
      setTouched(false);
    },
  });
  const apply = useMutation({
    mutationFn: () => api.sendCommand(device.id, { type: 'apply_profile', params: {} }),
    onSuccess: (cmd) => applyLiveMessage(qc, { type: 'command', data: cmd }),
  });

  const edit = (f: (d: Draft) => Draft) => {
    setDraft((d) => f(structuredClone(d)));
    setDirty(true);
  };
  const setProfile = (patch: Partial<ConfigProfile>) => edit((d) => ({ ...d, profile: { ...d.profile, ...patch } }));

  return (
    <section className="card">
      <h3>{es.profile.title}</h3>
      <p className="small">
        {es.profile.appliedAt}:{' '}
        {device.profile_applied_at ? (
          <strong>{formatLaPaz(device.profile_applied_at)}</strong>
        ) : (
          <span className="badge badge-warn">{es.profile.notApplied}</span>
        )}
      </p>
      <p className="field-hint">{es.profile.autoNote}</p>
      <form
        className="profile-form"
        noValidate
        onSubmit={(ev) => {
          ev.preventDefault();
          setTouched(true);
          if (!hasErrors && !ro) save.mutate(profile);
        }}
      >
        <fieldset disabled={ro}>
          <legend>{es.profile.intervals}</legend>
          <div className="grid-2">
            <Field label={es.profile.timerOn} error={showErr('timer_acc_on_secs')}>
              {(id) => (
                <input
                  id={id}
                  type="number"
                  inputMode="numeric"
                  min={PROFILE_LIMITS.timerOn.min}
                  max={PROFILE_LIMITS.timerOn.max}
                  value={draft.timerOn}
                  disabled={ro}
                  onChange={(ev) => edit((d) => ({ ...d, timerOn: ev.target.value }))}
                />
              )}
            </Field>
            <Field label={es.profile.timerOff} error={showErr('timer_acc_off_secs')}>
              {(id) => (
                <input
                  id={id}
                  type="number"
                  inputMode="numeric"
                  min={PROFILE_LIMITS.timerOff.min}
                  max={PROFILE_LIMITS.timerOff.max}
                  value={draft.timerOff}
                  disabled={ro}
                  onChange={(ev) => edit((d) => ({ ...d, timerOff: ev.target.value }))}
                />
              )}
            </Field>
          </div>
        </fieldset>

        <fieldset disabled={ro}>
          <legend>{es.profile.alarms}</legend>
          <div className="alarm-grid">
            {ALARM_NAMES.map((name) => {
              const a = draft.profile.alarms[name];
              return (
                <div className="alarm-row" key={name}>
                  <label className="check">
                    <input
                      type="checkbox"
                      checked={a.enabled}
                      disabled={ro}
                      onChange={(ev) =>
                        setProfile({ alarms: { ...draft.profile.alarms, [name]: { ...a, enabled: ev.target.checked } } })
                      }
                    />
                    {es.profile.alarmNames[name]}
                  </label>
                  <select
                    aria-label={`${es.profile.alarmMode}: ${es.profile.alarmNames[name]}`}
                    value={a.mode}
                    disabled={ro || !a.enabled}
                    onChange={(ev) =>
                      setProfile({
                        alarms: { ...draft.profile.alarms, [name]: { ...a, mode: ev.target.value as AlarmMode } },
                      })
                    }
                  >
                    {ALARM_MODES.map((m) => (
                      <option key={m} value={m}>
                        {es.profile.modes[m]}
                      </option>
                    ))}
                  </select>
                </div>
              );
            })}
          </div>
        </fieldset>

        <fieldset disabled={ro}>
          <legend>{es.profile.centerNumbers}</legend>
          {draft.profile.center_numbers.map((n, i) => (
            <div className="row" key={i}>
              <input
                aria-label={`${es.profile.centerNumbers} ${i + 1}`}
                type="tel"
                value={n}
                disabled={ro}
                placeholder="+59170000000"
                onChange={(ev) => {
                  const list = [...draft.profile.center_numbers];
                  list[i] = ev.target.value;
                  setProfile({ center_numbers: list });
                }}
              />
              {!ro && (
                <button
                  type="button"
                  onClick={() => setProfile({ center_numbers: draft.profile.center_numbers.filter((_, j) => j !== i) })}
                >
                  {es.profile.removeNumber}
                </button>
              )}
            </div>
          ))}
          {!ro && draft.profile.center_numbers.length < PROFILE_LIMITS.centerMax && (
            <button type="button" onClick={() => setProfile({ center_numbers: [...draft.profile.center_numbers, ''] })}>
              {es.profile.addNumber}
            </button>
          )}
          {showErr('center_numbers') && <div className="field-error">{showErr('center_numbers')}</div>}
        </fieldset>

        <fieldset disabled={ro}>
          <div className="checks">
            <Field label={es.profile.v3} inline>
              {(id) => (
                <input
                  id={id}
                  type="checkbox"
                  checked={draft.profile.v3_protocol}
                  disabled={ro}
                  onChange={(ev) => setProfile({ v3_protocol: ev.target.checked })}
                />
              )}
            </Field>
            <Field label={es.profile.extVoltage} inline>
              {(id) => (
                <input
                  id={id}
                  type="checkbox"
                  checked={draft.profile.ext_voltage_report}
                  disabled={ro}
                  onChange={(ev) => setProfile({ ext_voltage_report: ev.target.checked })}
                />
              )}
            </Field>
            <Field label={es.profile.iccidReport} inline>
              {(id) => (
                <input
                  id={id}
                  type="checkbox"
                  checked={draft.profile.iccid_report}
                  disabled={ro}
                  onChange={(ev) => setProfile({ iccid_report: ev.target.checked })}
                />
              )}
            </Field>
            <Field label={es.profile.jammer} inline>
              {(id) => (
                <input
                  id={id}
                  type="checkbox"
                  checked={draft.profile.jammer}
                  disabled={ro}
                  onChange={(ev) => {
                    if (ev.target.checked && !window.confirm(es.profile.jammerWarning)) return;
                    setProfile({ jammer: ev.target.checked });
                  }}
                />
              )}
            </Field>
          </div>
          <p className={draft.profile.jammer ? 'warning-box' : 'field-hint'}>{es.profile.jammerWarning}</p>
        </fieldset>

        <fieldset disabled={ro}>
          <div className="grid-2">
            <Field label={es.profile.timezone} hint={es.profile.timezoneHint} error={showErr('timezone')}>
              {(id) => (
                <input
                  id={id}
                  className="mono"
                  value={draft.profile.timezone}
                  disabled={ro}
                  onChange={(ev) => setProfile({ timezone: ev.target.value })}
                />
              )}
            </Field>
            <Field label={es.profile.overspeed} hint={es.profile.overspeedHint} error={showErr('overspeed_kmh')}>
              {(id) => (
                <input
                  id={id}
                  type="number"
                  inputMode="numeric"
                  min={PROFILE_LIMITS.overspeed.min}
                  max={PROFILE_LIMITS.overspeed.max}
                  value={draft.overspeed}
                  disabled={ro}
                  onChange={(ev) => edit((d) => ({ ...d, overspeed: ev.target.value }))}
                />
              )}
            </Field>
          </div>
        </fieldset>

        {touched && hasErrors && <div className="error-box">{es.profile.invalid}</div>}
        <ErrorBox error={save.error ?? apply.error} />
        {!ro && (
          <div className="row-end">
            <button type="button" disabled={apply.isPending} onClick={() => apply.mutate()}>
              {es.profile.applyNow}
            </button>
            {dirty && (
              <button
                type="button"
                onClick={() => {
                  setDraft(toDraft(device.profile));
                  setDirty(false);
                  setTouched(false);
                }}
              >
                {es.app.cancel}
              </button>
            )}
            <button type="submit" className="btn-primary" disabled={!dirty || save.isPending}>
              {es.app.save}
            </button>
          </div>
        )}
      </form>
    </section>
  );
}
