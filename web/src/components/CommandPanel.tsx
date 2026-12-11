// Command panel (F06, F27-F30, F45, F46). Operators only; viewers see a read-only note.
import { useMutation, useQueryClient } from '@tanstack/react-query';
import { useState } from 'react';
import { api } from '../api/client';
import type { CommandRequest, Device } from '../api/types';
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
  const send = useMutation({
    mutationFn: (cmd: CommandRequest) => api.sendCommand(device.id, cmd),
    onSuccess: (cmd) => {
      applyLiveMessage(qc, { type: 'command', data: cmd });
      setSentNote(true);
      setTimeout(() => setSentNote(false), 3000);
    },
  });

  if (!isOperator) {
    return (
      <section className="card">
        <h3>{es.commands.title}</h3>
        <p className="muted">{es.app.readOnly}</p>
      </section>
    );
  }

  const simple = (type: CommandRequest['type']) => send.mutate({ type, params: {} } as CommandRequest);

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
          disabled={send.isPending}
          onClick={() => window.confirm(es.commands.restoreConfirm) && simple('engine_restore')}
        >
          {es.commands.engineRestore}
        </button>
      </div>
      <h4>{es.commands.queries}</h4>
      <div className="btn-row">
        <button type="button" disabled={send.isPending} onClick={() => simple('position_query')}>
          {es.commands.types.position_query}
        </button>
        <button type="button" disabled={send.isPending} onClick={() => simple('status_query')}>
          {es.commands.types.status_query}
        </button>
        <button type="button" disabled={send.isPending} onClick={() => simple('param_query')}>
          {es.commands.types.param_query}
        </button>
        <button type="button" disabled={send.isPending} onClick={() => simple('version_query')}>
          {es.commands.types.version_query}
        </button>
        <button
          type="button"
          disabled={send.isPending}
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
          send.mutate({ type: 'raw', params: { text } }, { onSuccess: () => setRaw('') });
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
          <button type="submit" disabled={send.isPending || !raw.trim()}>
            {es.commands.rawSend}
          </button>
        </div>
        <div className="field-hint">{es.commands.rawHint}</div>
      </form>
      {sentNote && <div className="ok-box">{es.commands.sent}</div>}
      <ErrorBox error={send.error} ctx={{ maxSpeedKmh }} />
      {cutOpen && <EngineCutModal device={device} maxSpeedKmh={maxSpeedKmh} onClose={() => setCutOpen(false)} />}
    </section>
  );
}
