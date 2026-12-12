// Step 4: the setup SMS (APN and server) to send from a phone. A missing APN is asked for here
// and saved in the settings; APN values are never guessed.
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { useEffect, useState } from 'react';
import { api, isApiError } from '../api/client';
import { keys } from '../api/keys';
import { ErrorBox, Field } from '../components/ui';
import { w } from './strings';
import type { StepProps } from './types';

export const smsHref = (phone: string, body: string) => `sms:${phone}?&body=${encodeURIComponent(body)}`;

function ApnForm({ deviceId }: { deviceId: number }) {
  const qc = useQueryClient();
  const [apn, setApn] = useState('');
  const save = useMutation({
    mutationFn: (value: string) => api.updateSettings({ apn: value }),
    onSuccess: (settings) => {
      qc.setQueryData(keys.settings, settings);
      void qc.invalidateQueries({ queryKey: keys.setupSms(deviceId) });
    },
  });
  return (
    <form
      className="wizard-warn stack"
      onSubmit={(ev) => {
        ev.preventDefault();
        if (apn.trim()) save.mutate(apn.trim());
      }}
    >
      <p>{w.sms.apnMissing}</p>
      <Field label={w.sms.apn} hint={w.sms.apnHint}>
        {(id) => <input id={id} className="wizard-input" autoComplete="off" value={apn} onChange={(ev) => setApn(ev.target.value)} />}
      </Field>
      <ErrorBox error={save.error} />
      <button type="submit" className="wizard-btn btn-primary" disabled={!apn.trim() || save.isPending}>
        {w.sms.saveApn}
      </button>
    </form>
  );
}

export function StepSms({ state, update, setBlocker }: StepProps) {
  const id = state.deviceId ?? 0;
  const sms = useQuery({ queryKey: keys.setupSms(id), queryFn: () => api.setupSms(id), enabled: state.deviceId != null, retry: false });
  const [copied, setCopied] = useState<number | null>(null);
  const err = sms.error;
  const apnMissing = isApiError(err) && err.code === 'validation_failed' && err.details.field === 'apn';
  const messages = sms.data?.messages ?? [];
  const allSent = messages.length > 0 && messages.every((_, i) => state.smsSent[i] === true);
  const reason = apnMissing ? w.sms.needApn : sms.isPending ? w.sms.loading : allSent ? null : w.sms.needSent;
  useEffect(() => setBlocker(reason), [reason, setBlocker]);

  const markSent = (i: number, sent: boolean) => {
    const next: [boolean, boolean] = [...state.smsSent];
    if (i === 0 || i === 1) next[i] = sent;
    update({ smsSent: next });
  };
  const copy = (i: number, text: string) => {
    void navigator.clipboard?.writeText(text).then(() => setCopied(i));
  };

  if (apnMissing) return <ApnForm deviceId={id} />;
  return (
    <div className="stack">
      {sms.isPending && <p className="muted">{w.sms.loading}</p>}
      <ErrorBox error={err} />
      {sms.data && <p className="wizard-lead">{w.sms.intro(sms.data.phone)}</p>}
      {sms.data &&
        messages.map((text, i) => (
          <div key={i} className={`sms-card${state.smsSent[i] ? ' sent' : ''}`}>
            <h3>{w.sms.card(i + 1)}</h3>
            <code className="sms-text">{text}</code>
            <div className="btn-row">
              <button type="button" className="wizard-btn" onClick={() => copy(i, text)}>
                {copied === i ? w.sms.copied : w.sms.copy}
              </button>
              <a className="btn wizard-btn" href={smsHref(sms.data.phone, text)}>
                {w.sms.open}
              </a>
            </div>
            <label className="wizard-check">
              <input type="checkbox" checked={state.smsSent[i] === true} onChange={(ev) => markSent(i, ev.target.checked)} />
              <span>{w.sms.sent}</span>
            </label>
          </div>
        ))}
    </div>
  );
}
