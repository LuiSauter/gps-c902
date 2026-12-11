// Reports (F02, F19, F34, F47): kind, device, range; table of JSON rows; CSV/XLSX downloads.
import { useQuery } from '@tanstack/react-query';
import { useState } from 'react';
import { api, type ReportQuery } from '../api/client';
import { keys } from '../api/keys';
import { EVENT_TYPES, REPORT_KINDS, type Device, type EventType, type ReportKind, type ReportRow, type Severity } from '../api/types';
import { DeviceSelect, RangeFields, presetRange, toIsoRange, type RangeInputs } from '../components/RangeFields';
import { ErrorBox, Loading } from '../components/ui';
import { es } from '../i18n/es';
import { errorMessage } from '../lib/errors';
import { formatDuration, formatLaPaz, rangeErrorMessage, validateRange } from '../lib/time';
import { deviceLabel } from '../lib/vehicle';

const numberFmt = new Intl.NumberFormat('es-BO', { maximumFractionDigits: 2 });

export function formatCell(key: string, v: unknown, devices?: Device[]): string {
  if (v === null || v === undefined || v === '') return es.app.none;
  if (key === 'device_id' && typeof v === 'number') return deviceLabel(devices?.find((d) => d.id === v), v);
  if ((key === 'time' || key.endsWith('_time') || key.endsWith('_at')) && typeof v === 'string') return formatLaPaz(v);
  if (key === 'duration_s' && typeof v === 'number') return formatDuration(v);
  if (key === 'type' && (EVENT_TYPES as readonly string[]).includes(String(v))) return es.events.types[v as EventType];
  if (key === 'severity' && typeof v === 'string' && v in es.events.severities) return es.events.severities[v as Severity];
  if (typeof v === 'boolean') return v ? es.app.yes : es.app.no;
  if (typeof v === 'number') return numberFmt.format(v);
  if (typeof v === 'object') return JSON.stringify(v);
  return String(v);
}

function columnsOf(rows: ReportRow[]): string[] {
  const cols: string[] = [];
  for (const r of rows) for (const k of Object.keys(r)) if (!cols.includes(k)) cols.push(k);
  return cols;
}

export function ReportsPage() {
  const [kind, setKind] = useState<ReportKind>('summary');
  const [device, setDevice] = useState<number | undefined>();
  const [range, setRange] = useState<RangeInputs>(() => presetRange('last7d'));
  const [query, setQuery] = useState<{ kind: ReportKind; q: ReportQuery } | null>(null);
  const [formError, setFormError] = useState<string | null>(null);
  const [downloadError, setDownloadError] = useState<string | null>(null);
  const [downloading, setDownloading] = useState(false);
  const devices = useQuery({ queryKey: keys.devices, queryFn: api.devices });
  const report = useQuery({
    queryKey: keys.report(query?.kind ?? 'summary', query?.q ?? {}),
    queryFn: () => api.report(query!.kind, query!.q),
    enabled: !!query,
  });

  const current = (): ReportQuery | null => {
    const iso = toIsoRange(range);
    const err = validateRange(iso.from, iso.to);
    if (err) {
      setFormError(rangeErrorMessage(err));
      return null;
    }
    setFormError(null);
    return { from: iso.from!, to: iso.to!, ...(device !== undefined ? { device_id: device } : {}) };
  };

  const download = async (format: 'csv' | 'xlsx') => {
    const q = current();
    if (!q) return;
    setDownloadError(null);
    setDownloading(true);
    try {
      const { blob, filename } = await api.downloadReport(kind, q, format);
      const url = URL.createObjectURL(blob);
      const a = document.createElement('a');
      a.href = url;
      a.download = filename;
      document.body.appendChild(a);
      a.click();
      a.remove();
      setTimeout(() => URL.revokeObjectURL(url), 10_000);
    } catch (e) {
      setDownloadError(errorMessage(e));
    } finally {
      setDownloading(false);
    }
  };

  const rows = report.data ?? [];
  const cols = columnsOf(rows);
  const iso = toIsoRange(range);
  const linkQuery: ReportQuery | null = iso.from && iso.to ? { from: iso.from, to: iso.to, ...(device !== undefined ? { device_id: device } : {}) } : null;

  return (
    <div className="page">
      <h1>{es.reports.title}</h1>
      <form
        className="filters card"
        onSubmit={(ev) => {
          ev.preventDefault();
          const q = current();
          if (q) setQuery({ kind, q });
        }}
      >
        <label>
          <span>{es.reports.kind}</span>
          <select value={kind} onChange={(ev) => setKind(ev.target.value as ReportKind)}>
            {REPORT_KINDS.map((k) => (
              <option key={k} value={k}>
                {es.reports.kinds[k]}
              </option>
            ))}
          </select>
        </label>
        <DeviceSelect label={es.reports.device} value={device} onChange={setDevice} allLabel={es.events.allDevices} />
        <RangeFields value={range} onChange={setRange} />
        <div className="btn-row">
          <button type="submit" className="btn-primary">
            {es.reports.run}
          </button>
          {(['csv', 'xlsx'] as const).map((f) => (
            <a
              key={f}
              className="btn"
              href={linkQuery ? api.reportUrl(kind, linkQuery, f) : undefined}
              aria-disabled={downloading}
              onClick={(ev) => {
                ev.preventDefault();
                if (!downloading) void download(f);
              }}
            >
              {f === 'csv' ? es.reports.csv : es.reports.xlsx}
            </a>
          ))}
        </div>
        {(formError || downloadError) && (
          <div className="error-box" role="alert">
            {formError ?? downloadError}
          </div>
        )}
      </form>
      {query && report.isPending && <Loading />}
      <ErrorBox error={report.error} />
      {query && report.data && (
        <>
          <p className="small muted">
            {es.reports.kinds[query.kind]} · {es.reports.rows(rows.length)}
          </p>
          {rows.length === 0 ? (
            <p className="muted">{es.reports.noRows}</p>
          ) : (
            <div className="table-wrap">
              <table className="table">
                <thead>
                  <tr>
                    {cols.map((c) => (
                      <th key={c}>{es.reports.columns[c] ?? c}</th>
                    ))}
                  </tr>
                </thead>
                <tbody>
                  {rows.map((r, i) => (
                    <tr key={i}>
                      {cols.map((c) => (
                        <td key={c}>{formatCell(c, r[c], devices.data)}</td>
                      ))}
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </>
      )}
    </div>
  );
}
