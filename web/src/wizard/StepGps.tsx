// Step 2: IMEI (with duplicate check), SIM phone and operator. "Siguiente" creates the device
// (POST) the first time and updates it (PATCH) on later visits.
import { useQuery, useQueryClient } from '@tanstack/react-query';
import { useEffect, useState } from 'react';
import { Link } from 'react-router-dom';
import { api } from '../api/client';
import { keys } from '../api/keys';
import type { DeviceInput } from '../api/types';
import { ErrorBox, Field } from '../components/ui';
import { ImeiLabel } from './ImeiLabel';
import { w } from './strings';
import type { StepProps, WizardState } from './types';

/** "70000000" → "+59170000000"; other numbers only lose their spaces. */
export function normalizePhone(raw: string): string {
  const s = raw.replace(/[\s-]/g, '');
  return /^\d{8}$/.test(s) ? `+591${s}` : s;
}

const validPhone = (raw: string) => /^\+?\d{8,15}$/.test(normalizePhone(raw));

function toInput(s: WizardState): DeviceInput {
  return {
    imei: s.imei,
    name: s.name.trim(),
    plate: s.plate.trim(),
    sim_phone: normalizePhone(s.simPhone),
    operator: s.operator,
    notes: '',
  };
}

export function StepGps({ state, update, setBlocker, registerBeforeNext }: StepProps) {
  const qc = useQueryClient();
  const devices = useQuery({ queryKey: keys.devices, queryFn: api.devices });
  const [error, setError] = useState<unknown>(null);

  const complete = state.imei.length === 15;
  const duplicate = complete ? devices.data?.find((d) => d.imei === state.imei && d.id !== state.deviceId) : undefined;
  const reason = !complete
    ? w.gps.needImei
    : duplicate
      ? w.gps.duplicate(duplicate.name)
      : !validPhone(state.simPhone)
        ? w.gps.needPhone
        : !state.operator
          ? w.gps.needOperator
          : null;
  useEffect(() => setBlocker(reason), [reason, setBlocker]);

  useEffect(() => {
    registerBeforeNext(async () => {
      setError(null);
      const { notes, ...patch } = toInput(state);
      try {
        const saved = state.deviceId == null ? await api.createDevice({ ...patch, notes }) : await api.updateDevice(state.deviceId, patch);
        qc.setQueryData(keys.device(saved.id), saved);
        void qc.invalidateQueries({ queryKey: keys.devices });
        update({ deviceId: saved.id, simPhone: patch.sim_phone });
        return true;
      } catch (e) {
        setError(e);
        return false;
      }
    });
    return () => registerBeforeNext(null);
  }, [state, qc, update, registerBeforeNext]);

  const showPrefix = /^\d+$/.test(state.simPhone.replace(/\s/g, ''));

  return (
    <div className="stack">
      <p className="wizard-lead">{w.gps.intro}</p>
      <ImeiLabel />
      <Field label={w.gps.imei} hint={w.gps.imeiHint}>
        {(id) => (
          <input
            id={id}
            className="wizard-input mono"
            inputMode="numeric"
            autoComplete="off"
            value={state.imei}
            onChange={(ev) => update({ imei: ev.target.value.replace(/\D/g, '').slice(0, 15) })}
          />
        )}
      </Field>
      <p className={`wizard-counter${complete ? ' ok' : ''}`} aria-live="polite">
        {w.gps.imeiCount(state.imei.length)}
      </p>
      {duplicate && (
        <div className="wizard-warn">
          <p>{w.gps.duplicate(duplicate.name)}</p>
          <Link to={`/vehicles/${duplicate.id}`}>{w.gps.seeVehicle}</Link>
        </div>
      )}
      <Field label={w.gps.phone} hint={w.gps.phoneHint}>
        {(id) => (
          <input
            id={id}
            className="wizard-input"
            type="tel"
            inputMode="tel"
            placeholder="+59170000000"
            value={state.simPhone}
            onChange={(ev) => update({ simPhone: ev.target.value })}
          />
        )}
      </Field>
      {showPrefix && (
        <button type="button" className="wizard-btn" onClick={() => update({ simPhone: `+591${state.simPhone.replace(/\s/g, '')}` })}>
          {w.gps.addPrefix}
        </button>
      )}
      <fieldset className="wizard-cards">
        <legend>{w.gps.operator}</legend>
        {w.gps.operators.map((op) => (
          <button
            key={op}
            type="button"
            className={`wizard-card${state.operator === op ? ' selected' : ''}`}
            aria-pressed={state.operator === op}
            onClick={() => update({ operator: op })}
          >
            {op}
          </button>
        ))}
      </fieldset>
      <ErrorBox error={error} />
    </div>
  );
}
