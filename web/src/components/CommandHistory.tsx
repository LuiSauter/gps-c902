// Command history with live status (pending → sent → acknowledged/failed/expired).
import { useQuery } from '@tanstack/react-query';
import { api } from '../api/client';
import { keys } from '../api/keys';
import { es } from '../i18n/es';
import { formatLaPaz } from '../lib/time';
import { ErrorBox, Loading } from './ui';

export function CommandHistory({ deviceId }: { deviceId: number }) {
  const q = useQuery({ queryKey: keys.commands(deviceId), queryFn: () => api.commands(deviceId) });
  return (
    <section className="card">
      <h3>{es.commands.historyTitle}</h3>
      {q.isPending && <Loading />}
      <ErrorBox error={q.error} />
      {q.data && q.data.length === 0 && <p className="muted">{es.commands.noCommands}</p>}
      {q.data && q.data.length > 0 && (
        <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                <th>{es.commands.col.requested}</th>
                <th>{es.commands.col.type}</th>
                <th>{es.commands.col.text}</th>
                <th>{es.commands.col.status}</th>
                <th>{es.commands.col.by}</th>
                <th>{es.commands.col.reply}</th>
              </tr>
            </thead>
            <tbody>
              {q.data.map((c) => (
                <tr key={c.id}>
                  <td className="nowrap">{formatLaPaz(c.requested_at)}</td>
                  <td>{es.commands.types[c.type] ?? c.type}</td>
                  <td className="mono">{c.text}</td>
                  <td>
                    <span className={`badge cmd-${c.status}`}>{es.commands.statuses[c.status] ?? c.status}</span>
                  </td>
                  <td>{c.requested_by}</td>
                  <td className="mono small">{c.error ?? c.reply ?? es.app.none}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </section>
  );
}
