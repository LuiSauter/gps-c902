// Step 6: the GPS is linked. First position on a small map, status summary and what to do next.
import { StatusBadges } from '../components/Badges';
import { DoneMap } from './DoneMap';
import { w } from './strings';
import type { StepProps } from './types';

export function StepDone({ state, device, finish }: StepProps) {
  const p = device?.last_position;
  return (
    <div className="stack">
      <h2 className="wizard-done">
        <span aria-hidden="true">✓</span> <span>{w.done.title}</span>
      </h2>
      <p className="wizard-lead">
        {state.name}
        {state.plate && ` · ${state.plate}`}
      </p>
      {p && <DoneMap lat={p.lat} lon={p.lon} />}
      {p?.address && <p className="muted">{p.address}</p>}
      {device && <StatusBadges device={device} />}
      <div className="wizard-nav">
        <button type="button" className="wizard-btn btn-primary" onClick={() => finish(`/vehicles/${state.deviceId ?? ''}`)}>
          {w.done.seeMap}
        </button>
        <button type="button" className="wizard-btn" onClick={() => finish(null)}>
          {w.done.another}
        </button>
      </div>
    </div>
  );
}
