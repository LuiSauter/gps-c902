// Devices admin (operators): CRUD and bulk CSV import (T8) with per-row errors.
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { useState } from 'react';
import { Link } from 'react-router-dom';
import { api } from '../api/client';
import { keys } from '../api/keys';
import type { Device, DeviceInput } from '../api/types';
import { OnlineBadge } from '../components/Badges';
import { ErrorBox, Field, Loading, Modal } from '../components/ui';
import { es } from '../i18n/es';
import { isValidImei, parseDeviceImport, type ImportRow } from '../lib/csv';
import { errorMessage } from '../lib/errors';
import { useNow } from '../lib/useNow';
import { LinkVehicleButton } from '../wizard/LinkVehicleButton';

const emptyInput = (): DeviceInput => ({ imei: '', name: '', plate: '', sim_phone: '', operator: '', notes: '' });

function DeviceForm({ device, onClose }: { device: Device | null; onClose: () => void }) {
  const qc = useQueryClient();
  const [input, setInput] = useState<DeviceInput>(() =>
    device
      ? { imei: device.imei, name: device.name, plate: device.plate, sim_phone: device.sim_phone, operator: device.operator, notes: device.notes }
      : emptyInput(),
  );
  const [touched, setTouched] = useState(false);
  const errors = {
    imei: isValidImei(input.imei.trim()) ? undefined : es.devices.errors.imei,
    name: input.name.trim() ? undefined : es.devices.errors.name,
  };
  const save = useMutation({
    mutationFn: (body: DeviceInput) => (device ? api.updateDevice(device.id, body) : api.createDevice(body)),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: keys.devices });
      if (device) void qc.invalidateQueries({ queryKey: keys.device(device.id) });
      onClose();
    },
  });
  const set = (k: keyof DeviceInput) => (ev: React.ChangeEvent<HTMLInputElement | HTMLTextAreaElement>) =>
    setInput({ ...input, [k]: ev.target.value });
  return (
    <Modal title={device ? es.devices.editTitle : es.devices.new} onClose={onClose}>
      <form
        className="stack"
        onSubmit={(ev) => {
          ev.preventDefault();
          setTouched(true);
          if (errors.imei || errors.name) return;
          save.mutate(Object.fromEntries(Object.entries(input).map(([k, v]) => [k, v.trim()])) as unknown as DeviceInput);
        }}
      >
        <Field label={es.vehicle.imei} error={touched ? errors.imei : undefined}>
          {(id) => <input id={id} inputMode="numeric" maxLength={15} className="mono" value={input.imei} onChange={set('imei')} />}
        </Field>
        <Field label={es.vehicle.name} error={touched ? errors.name : undefined}>
          {(id) => <input id={id} value={input.name} onChange={set('name')} />}
        </Field>
        <div className="grid-2">
          <Field label={es.vehicle.plate}>{(id) => <input id={id} value={input.plate} onChange={set('plate')} />}</Field>
          <Field label={es.vehicle.simPhone}>{(id) => <input id={id} type="tel" value={input.sim_phone} onChange={set('sim_phone')} />}</Field>
        </div>
        <Field label={es.vehicle.operator}>{(id) => <input id={id} value={input.operator} onChange={set('operator')} />}</Field>
        <Field label={es.vehicle.notes}>{(id) => <textarea id={id} rows={2} value={input.notes} onChange={set('notes')} />}</Field>
        <ErrorBox error={save.error} />
        <div className="row-end">
          <button type="button" onClick={onClose}>
            {es.app.cancel}
          </button>
          <button type="submit" className="btn-primary" disabled={save.isPending}>
            {es.app.save}
          </button>
        </div>
      </form>
    </Modal>
  );
}

type ImportResult = ImportRow & { result?: string; ok?: boolean };

function ImportDialog({ onClose }: { onClose: () => void }) {
  const qc = useQueryClient();
  const [rows, setRows] = useState<ImportResult[] | null>(null);
  const [running, setRunning] = useState(false);
  const [finished, setFinished] = useState(false);
  const valid = rows?.filter((r) => r.errors.length === 0) ?? [];
  const invalid = (rows?.length ?? 0) - valid.length;

  const run = async () => {
    if (!rows) return;
    setRunning(true);
    const out: ImportResult[] = [...rows];
    for (let i = 0; i < out.length; i += 1) {
      const r = out[i]!;
      if (r.errors.length) continue;
      try {
        await api.createDevice(r.input);
        out[i] = { ...r, ok: true, result: es.devices.created };
      } catch (e) {
        out[i] = { ...r, ok: false, result: errorMessage(e) };
      }
      setRows([...out]);
    }
    setRunning(false);
    setFinished(true);
    void qc.invalidateQueries({ queryKey: keys.devices });
  };

  const created = rows?.filter((r) => r.ok).length ?? 0;
  const failed = rows?.filter((r) => r.errors.length > 0 || r.ok === false).length ?? 0;

  return (
    <Modal title={es.devices.import} onClose={onClose} wide>
      <div className="stack">
        <p className="field-hint">{es.devices.importHint}</p>
        <input
          type="file"
          accept=".csv,text/csv"
          aria-label={es.devices.import}
          disabled={running}
          onChange={async (ev) => {
            const file = ev.target.files?.[0];
            if (!file) return;
            setFinished(false);
            setRows(parseDeviceImport(await file.text()));
          }}
        />
        {rows && rows.length === 0 && <p className="error-box">{es.devices.errors.empty}</p>}
        {rows && rows.length > 0 && (
          <>
            <p>{finished ? es.devices.importDone(created, failed) : es.devices.importPreview(valid.length, invalid)}</p>
            <div className="table-wrap">
              <table className="table">
                <thead>
                  <tr>
                    <th>{es.devices.line}</th>
                    <th>{es.vehicle.imei}</th>
                    <th>{es.vehicle.name}</th>
                    <th>{es.vehicle.plate}</th>
                    <th>{es.vehicle.simPhone}</th>
                    <th>{es.vehicle.operator}</th>
                    <th>{es.devices.result}</th>
                  </tr>
                </thead>
                <tbody>
                  {rows.map((r) => (
                    <tr key={r.line} className={r.errors.length || r.ok === false ? 'row-bad' : r.ok ? 'row-ok' : ''}>
                      <td>{r.line}</td>
                      <td className="mono">{r.input.imei}</td>
                      <td>{r.input.name}</td>
                      <td>{r.input.plate}</td>
                      <td>{r.input.sim_phone}</td>
                      <td>{r.input.operator}</td>
                      <td className="small">{r.errors.length ? r.errors.join(' ') : (r.result ?? '')}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </>
        )}
        <div className="row-end">
          <button type="button" onClick={onClose}>
            {es.app.close}
          </button>
          {!finished && (
            <button type="button" className="btn-primary" disabled={running || valid.length === 0} onClick={() => void run()}>
              {es.devices.importRun(valid.length)}
            </button>
          )}
        </div>
      </div>
    </Modal>
  );
}

export function DevicesPage() {
  const qc = useQueryClient();
  const now = useNow(30_000);
  const devices = useQuery({ queryKey: keys.devices, queryFn: api.devices });
  const [editing, setEditing] = useState<Device | null | 'new'>(null);
  const [importing, setImporting] = useState(false);
  const remove = useMutation({
    mutationFn: api.deleteDevice,
    onSuccess: () => void qc.invalidateQueries({ queryKey: keys.devices }),
  });
  return (
    <div className="page">
      <div className="page-head">
        <h1>{es.devices.title}</h1>
        <div className="btn-row">
          <LinkVehicleButton />
          <button type="button" onClick={() => setImporting(true)}>
            {es.devices.import}
          </button>
          <button type="button" onClick={() => setEditing('new')}>
            {es.devices.new}
          </button>
        </div>
      </div>
      {devices.isPending && <Loading />}
      <ErrorBox error={devices.error ?? remove.error} />
      {devices.data && (
        <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                <th>{es.vehicle.name}</th>
                <th>{es.vehicle.plate}</th>
                <th>{es.vehicle.imei}</th>
                <th>{es.vehicle.simPhone}</th>
                <th>{es.vehicle.operator}</th>
                <th>{es.vehicle.iccid}</th>
                <th>{es.vehicle.status}</th>
                <th>{es.app.actions}</th>
              </tr>
            </thead>
            <tbody>
              {devices.data.map((d) => (
                <tr key={d.id}>
                  <td>
                    <Link to={`/vehicles/${d.id}`}>{d.name}</Link>
                  </td>
                  <td>{d.plate}</td>
                  <td className="mono">{d.imei}</td>
                  <td>{d.sim_phone}</td>
                  <td>{d.operator}</td>
                  <td className="mono small">{d.iccid ?? es.app.none}</td>
                  <td>
                    <OnlineBadge device={d} now={now} />
                  </td>
                  <td>
                    <span className="btn-row">
                      <button type="button" className="btn-small" onClick={() => setEditing(d)}>
                        {es.app.edit}
                      </button>
                      <Link className="btn btn-small" to={`/vehicles/${d.id}`}>
                        {es.devices.setupSms}
                      </Link>
                      <button
                        type="button"
                        className="btn-small btn-danger"
                        onClick={() => window.confirm(es.app.confirmDelete(d.name)) && remove.mutate(d.id)}
                      >
                        {es.app.delete}
                      </button>
                    </span>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {editing && <DeviceForm device={editing === 'new' ? null : editing} onClose={() => setEditing(null)} />}
      {importing && <ImportDialog onClose={() => setImporting(false)} />}
    </div>
  );
}
