// Command panel (F06, F27-F30, F45, F46). Operators only; viewers see a read-only note.
// Vehicle control is manual only: the cut asks for the plate or CORTAR, the restore asks for
// confirmation, both send {"confirm": true} and the server runs them only while the device is
// online (never queued). The raw field refuses vehicle-control texts (error under the field).
import { useMutation, useQueryClient } from '@tanstack/react-query';
import { useState } from 'react';
import { api } from '../api/client';
import type { Command, CommandRequest, Device } from '../api/types';
import { useAuth } from '../auth/auth';
import { es } from '../i18n/es';
import { applyLiveMessage } from '../live/reducer';
import { EngineCutModal } from './EngineCutModal';
import { ErrorBox } from './ui';

export function CommandPanel({ device, maxSpeedKmh }: { device: Device; maxSpeedKmh?: number }) {
  const { isOperator } = useAuth();
  const qc = useQueryClient();
  const [cutOpen, setCutOpen] = useState(false);
  const [raw, setRaw] = useState('');
  const [sentNote, setSentNote] = useState(false);
  const onSent = (cmd: Command) => {
    applyLiveMessage(qc, { type: 'command', data: cmd });
    setSentNote(true);
    setTimeout(() => setSentNote(false), 3000);
  };
  const send = useMutation({
    mutationFn: (cmd: CommandRequest) => api.sendCommand(device.id, cmd),
    onSuccess: onSent,
  });
  const sendRaw = useMutation({
    mutationFn: (text: string) => api.sendCommand(device.id, { type: 'raw', params: { text } }),
    onSuccess: (cmd) => {
      onSent(cmd);
      setRaw('');
    },
  });
  const busy = send.isPending || sendRaw.isPending;

  if (!isOperator) {
    return (
      <section className="card">
        <h3>{es.commands.title}</h3>
        <p className="muted">{es.app.readOnly}</p>
      </section>
    );
  }

  const restore = () => {
    sendRaw.reset();
    send.mutate({ type: 'engine_restore', params: { confirm: true } });
  };
  const simple = (type: 'position_query' | 'status_query' | 'param_query' | 'version_query' | 'reset') => {
    sendRaw.reset();
    send.mutate({ type, params: {} });
  };

  return (
    <section className="card">
      <h3>{es.commands.title}</h3>
      {!device.online && <p className="muted">{es.commands.offlineNote}</p>}
      <div className="btn-row">
        <button type="button" className="btn-danger" onClick={() => setCutOpen(true)}>
          {es.commands.engineCut}
        </button>
        <button
          type="button"
          className="btn-primary"
          disabled={busy}
          onClick={() => window.confirm(es.commands.restoreConfirm) && restore()}
        >
          {es.commands.engineRestore}
        </button>
      </div>
      <h4>{es.commands.queries}</h4>
      <div className="btn-row">
        <button type="button" disabled={busy} onClick={() => simple('position_query')}>
          {es.commands.types.position_query}
        </button>
        <button type="button" disabled={busy} onClick={() => simple('status_query')}>
          {es.commands.types.status_query}
        </button>
        <button type="button" disabled={busy} onClick={() => simple('param_query')}>
          {es.commands.types.param_query}
        </button>
        <button type="button" disabled={busy} onClick={() => simple('version_query')}>
          {es.commands.types.version_query}
        </button>
        <button
          type="button"
          disabled={busy}
          onClick={() => window.confirm(es.commands.resetConfirm) && simple('reset')}
        >
          {es.commands.types.reset}
        </button>
      </div>
      <form
        className="raw-form"
        onSubmit={(ev) => {
          ev.preventDefault();
          const text = raw.trim();
          if (!text) return;
          send.reset();
          sendRaw.mutate(text);
        }}
      >
        <label htmlFor={`raw-${device.id}`}>{es.commands.raw}</label>
        <div className="row">
          <input
            id={`raw-${device.id}`}
            className="mono"
            placeholder={es.commands.rawPlaceholder}
            value={raw}
            onChange={(ev) => setRaw(ev.target.value)}
            autoCapitalize="characters"
            autoComplete="off"
          />
          <button type="submit" disabled={busy || !raw.trim()}>
            {es.commands.rawSend}
          </button>
        </div>
        <ErrorBox error={sendRaw.error} />
        <div className="field-hint">{es.commands.rawHint}</div>
      </form>
      {sentNote && <div className="ok-box">{es.commands.sent}</div>}
      <ErrorBox error={send.error} ctx={{ maxSpeedKmh }} />
      {cutOpen && <EngineCutModal device={device} maxSpeedKmh={maxSpeedKmh} onClose={() => setCutOpen(false)} />}
    </section>
  );
}
