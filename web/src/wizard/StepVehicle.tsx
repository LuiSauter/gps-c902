// Step 1: the vehicle's name (required) and plate (optional).
import { useEffect } from 'react';
import { Field } from '../components/ui';
import { w } from './strings';
import type { StepProps } from './types';

export function StepVehicle({ state, update, setBlocker }: StepProps) {
  const valid = state.name.trim().length > 0;
  useEffect(() => setBlocker(valid ? null : w.vehicle.needName), [valid, setBlocker]);

  return (
    <div className="stack">
      <p className="wizard-lead">{w.vehicle.intro}</p>
      <Field label={w.vehicle.name} hint={w.vehicle.nameHint}>
        {(id) => (
          <input
            id={id}
            className="wizard-input"
            maxLength={100}
            autoComplete="off"
            value={state.name}
            onChange={(ev) => update({ name: ev.target.value })}
          />
        )}
      </Field>
      <Field label={w.vehicle.plate}>
        {(id) => (
          <input
            id={id}
            className="wizard-input"
            autoComplete="off"
            value={state.plate}
            onChange={(ev) => update({ plate: ev.target.value.toUpperCase() })}
          />
        )}
      </Field>
    </div>
  );
}
