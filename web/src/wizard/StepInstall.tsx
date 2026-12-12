// Step 3: wiring (docs/c902-device.md §2) and the "connected and powered" confirmation.
import { useEffect } from 'react';
import { w } from './strings';
import type { StepProps } from './types';

export function StepInstall({ state, update, setBlocker }: StepProps) {
  useEffect(() => setBlocker(state.installed ? null : w.install.needConfirm), [state.installed, setBlocker]);

  return (
    <div className="stack">
      <p className="wizard-lead">{w.install.intro}</p>
      <ul className="wire-list">
        {w.install.wires.map((wire) => (
          <li key={wire.name} className="wire-card">
            <span className="wire-dot" style={{ background: wire.color }} aria-hidden="true" />
            <span className="wire-name">{wire.name}</span>
            <span className="wire-arrow" aria-hidden="true">
              →
            </span>
            <span>{wire.text}</span>
          </li>
        ))}
      </ul>
      <p className="wizard-tip">
        <span aria-hidden="true">💡</span>
        <span>{w.install.simFirst}</span>
      </p>
      <p className="wizard-tip">
        <span aria-hidden="true">🔌</span>
        <span>{w.install.bench}</span>
      </p>
      <label className="wizard-check">
        <input type="checkbox" checked={state.installed} onChange={(ev) => update({ installed: ev.target.checked })} />
        <span>{w.install.confirm}</span>
      </label>
    </div>
  );
}
