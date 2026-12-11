// Second confirmation for the engine cut (F27): shows the current speed and requires
// the plate or the word CORTAR before sending {"confirm": true}.
import { useMutation, useQueryClient } from '@tanstack/react-query';
import { useState } from 'react';
import { ApiError, api } from '../api/client';
import type { Device } from '../api/types';
import { es } from '../i18n/es';
import { applyLiveMessage } from '../live/reducer';
import { isCutConfirmationValid, isPositionFresh } from '../lib/vehicle';
import { ErrorBox, Field, Modal } from './ui';

export function EngineCutModal({
  device,
  maxSpeedKmh,
  onClose,
}: {
  device: Device;
  maxSpeedKmh?: number;
  onClose: () => void;
}) {
  const qc = useQueryClient();
  const [text, setText] = useState('');
  const valid = isCutConfirmationValid(text, device.plate);
  const cut = useMutation({
    mutationFn: () => api.sendCommand(device.id, { type: 'engine_cut', params: { confirm: true } }),
    onSuccess: (cmd) => {
      applyLiveMessage(qc, { type: 'command', data: cmd });
      onClose();
    },
  });
  const p = device.last_position;
  const fresh = isPositionFresh(device);
  const tooFast = cut.error instanceof ApiError && cut.error.code === 'speed_too_high';

  return (
    <Modal title={es.commands.cutTitle} onClose={onClose}>
      <form
        className="stack"
        onSubmit={(ev) => {
          ev.preventDefault();
          if (valid && !cut.isPending) cut.mutate();
        }}
      >
        <p className="warning-box">{es.commands.cutWarning}</p>
        <p className="cut-speed">
          <strong>{p ? es.commands.cutSpeed(es.vehicle.kmh(p.speed_kmh)) : es.commands.cutSpeedUnknown}</strong>
          {p && !fresh && <span className="muted"> · {es.commands.cutStale}</span>}
        </p>
        {!device.online && <p className="muted">{es.commands.offlineNote}</p>}
        <Field label={es.commands.cutInputLabel} hint={es.commands.cutInstruction(device.plate)}>
          {(id) => (
            <input
              id={id}
              autoFocus
              autoComplete="off"
              autoCapitalize="characters"
              value={text}
              onChange={(ev) => setText(ev.target.value)}
            />
          )}
        </Field>
        {tooFast ? (
          <div className="error-box" role="alert">
            {es.errors.speed_too_high(maxSpeedKmh)}
          </div>
        ) : (
          <ErrorBox error={cut.error} />
        )}
        <div className="row-end">
          <button type="button" onClick={onClose}>
            {es.app.cancel}
          </button>
          <button type="submit" className="btn-danger" disabled={!valid || cut.isPending}>
            {es.commands.cutSubmit}
          </button>
        </div>
      </form>
    </Modal>
  );
}
