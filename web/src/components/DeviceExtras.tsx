// Setup SMS (F41, F42) and "Escuchar cabina" (F31) for the vehicle detail page. Operators only.
import { useQuery } from '@tanstack/react-query';
import { useState } from 'react';
import { api } from '../api/client';
import { keys } from '../api/keys';
import type { Device } from '../api/types';
import { es } from '../i18n/es';
import { ErrorBox, Loading, Modal } from './ui';

export function CopyButton({ text }: { text: string }) {
  const [copied, setCopied] = useState(false);
  return (
    <button
      type="button"
      onClick={() => {
        void navigator.clipboard?.writeText(text).then(() => {
          setCopied(true);
          setTimeout(() => setCopied(false), 1500);
        });
      }}
    >
      {copied ? es.app.copied : es.app.copy}
    </button>
  );
}

export function SetupSmsSection({ device }: { device: Device }) {
  const q = useQuery({ queryKey: keys.setupSms(device.id), queryFn: () => api.setupSms(device.id) });
  return (
    <section className="card">
      <h3>{es.setupSms.title}</h3>
      {q.isPending && <Loading />}
      <ErrorBox error={q.error} />
      {q.data && (
        <>
          <p className="small">{es.setupSms.hint(q.data.phone || device.sim_phone)}</p>
          <ol className="sms-list">
            {q.data.messages.map((m) => (
              <li key={m}>
                <code className="mono">{m}</code>
                <span className="btn-row">
                  <CopyButton text={m} />
                  {q.data.phone && (
                    <a className="btn" href={`sms:${q.data.phone}?body=${encodeURIComponent(m)}`}>
                      SMS
                    </a>
                  )}
                </span>
              </li>
            ))}
          </ol>
        </>
      )}
    </section>
  );
}

export function ListenCabin({ device }: { device: Device }) {
  const [open, setOpen] = useState(false);
  const [accepted, setAccepted] = useState(false);
  const close = () => {
    setOpen(false);
    setAccepted(false);
  };
  return (
    <>
      <button type="button" onClick={() => setOpen(true)}>
        🎧 {es.listen.button}
      </button>
      {open && (
        <Modal title={es.listen.title} onClose={close}>
          <div className="stack">
            <p className="warning-box">{es.listen.notice}</p>
            <label className="check">
              <input type="checkbox" checked={accepted} onChange={(ev) => setAccepted(ev.target.checked)} />
              {es.listen.accept}
            </label>
            {!device.sim_phone ? (
              <p className="error-box">{es.listen.noPhone}</p>
            ) : accepted ? (
              <a className="btn btn-primary" href={`tel:${device.sim_phone}`} onClick={close}>
                {es.listen.call(device.sim_phone)}
              </a>
            ) : (
              <button type="button" className="btn-primary" disabled>
                {es.listen.call(device.sim_phone)}
              </button>
            )}
            <p className="field-hint">{es.listen.callHint}</p>
          </div>
        </Modal>
      )}
    </>
  );
}
