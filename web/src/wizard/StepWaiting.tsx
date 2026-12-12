// Step 5: waits for the GPS to connect (live updates plus polling every 5 s), shows a checklist and,
// after 3 minutes, plain-language troubleshooting. Moves on by itself once a position arrives.
import { useQuery } from '@tanstack/react-query';
import { useEffect, useState } from 'react';
import { api } from '../api/client';
import { keys } from '../api/keys';
import { useNow } from '../lib/useNow';
import { w } from './strings';
import { STEP_KEYS, type StepProps } from './types';

const HELP_AFTER_S = 180;

export function StepWaiting({ state, update, goTo, finish }: StepProps) {
  const id = state.deviceId ?? 0;
  const device = useQuery({
    queryKey: keys.device(id),
    queryFn: () => api.device(id),
    enabled: state.deviceId != null,
    refetchInterval: 5000,
  });
  const [start] = useState(() => Date.now());
  const now = useNow(1000);
  const elapsed = Math.max(0, Math.floor((now - start) / 1000));

  const d = device.data;
  const ready = Boolean(d?.online && d.last_position);
  useEffect(() => {
    if (ready) goTo(STEP_KEYS.indexOf('done'));
  }, [ready, goTo]);

  const items = [
    { label: w.waiting.smsSent, done: state.smsSent.every(Boolean) },
    { label: w.waiting.online, done: Boolean(d?.online) },
    { label: w.waiting.position, done: Boolean(d?.last_position) },
    { label: w.waiting.profile, done: Boolean(d?.profile_applied_at) },
  ];

  return (
    <div className="stack">
      <p className="wizard-lead">{w.waiting.intro}</p>
      <ul className="wait-list">
        {items.map((it) => (
          <li key={it.label} className={it.done ? 'done' : ''}>
            <span className="wait-mark" aria-hidden="true">
              {it.done ? '✓' : '…'}
            </span>
            <span>{it.label}</span>
          </li>
        ))}
      </ul>
      <p className="muted" aria-live="off">
        {w.waiting.elapsed(elapsed)}
      </p>
      {elapsed >= HELP_AFTER_S && (
        <div className="wizard-warn stack">
          <h3>{w.waiting.helpTitle}</h3>
          <ul className="help-list">
            {w.waiting.help.map((h) => (
              <li key={h}>{h}</li>
            ))}
          </ul>
          <button
            type="button"
            className="wizard-btn"
            onClick={() => {
              update({ smsSent: [false, false] });
              goTo(STEP_KEYS.indexOf('sms'));
            }}
          >
            {w.waiting.resend}
          </button>
        </div>
      )}
      <button type="button" className="wizard-btn" onClick={() => finish(`/vehicles/${id}`)}>
        {w.waiting.later}
      </button>
    </div>
  );
}
