// "Vincular vehículo" wizard (S12, route /vehicles/link): owns the state (kept in sessionStorage so
// a reload resumes it), the stepper and the Atrás / Siguiente / Cancelar navigation.
import { useQuery } from '@tanstack/react-query';
import { useCallback, useEffect, useRef, useState, type ReactElement } from 'react';
import { useNavigate } from 'react-router-dom';
import { api } from '../api/client';
import { keys } from '../api/keys';
import { OperatorOnly } from '../auth/AuthGate';
import { Modal } from '../components/ui';
import { StepDone } from './StepDone';
import { StepGps } from './StepGps';
import { StepInstall } from './StepInstall';
import { StepSms } from './StepSms';
import { StepVehicle } from './StepVehicle';
import { StepWaiting } from './StepWaiting';
import { w } from './strings';
import { initialWizardState, STEP_KEYS, WIZARD_STORAGE_KEY, type StepKey, type StepProps, type WizardState } from './types';
import './wizard.css';

const VIEWS: Record<StepKey, (p: StepProps) => ReactElement> = {
  vehicle: StepVehicle,
  gps: StepGps,
  install: StepInstall,
  sms: StepSms,
  waiting: StepWaiting,
  done: StepDone,
};
const LAST = STEP_KEYS.length - 1;
const WAITING = STEP_KEYS.indexOf('waiting');

function loadState(): WizardState {
  try {
    const raw = sessionStorage.getItem(WIZARD_STORAGE_KEY);
    if (!raw) return initialWizardState;
    const s = { ...initialWizardState, ...(JSON.parse(raw) as Partial<WizardState>) };
    const step = Math.min(Math.max(Math.trunc(Number(s.step)) || 0, 0), LAST);
    // Steps after "GPS" need the created device.
    return { ...s, step: s.deviceId == null ? Math.min(step, 1) : step };
  } catch {
    return initialWizardState;
  }
}

export function LinkWizardRoute() {
  return (
    <OperatorOnly>
      <WizardPage />
    </OperatorOnly>
  );
}

export function WizardPage() {
  const navigate = useNavigate();
  const [state, setState] = useState<WizardState>(loadState);
  const [blocker, setBlocker] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [confirmCancel, setConfirmCancel] = useState(false);
  const beforeNext = useRef<(() => Promise<boolean>) | null>(null);

  useEffect(() => {
    if (state === initialWizardState) sessionStorage.removeItem(WIZARD_STORAGE_KEY);
    else sessionStorage.setItem(WIZARD_STORAGE_KEY, JSON.stringify(state));
  }, [state]);

  const id = state.deviceId;
  const device = useQuery({ queryKey: keys.device(id ?? 0), queryFn: () => api.device(id ?? 0), enabled: id != null });

  const update = useCallback((patch: Partial<WizardState>) => setState((s) => ({ ...s, ...patch })), []);
  const registerBeforeNext = useCallback((fn: (() => Promise<boolean>) | null) => {
    beforeNext.current = fn;
  }, []);
  const goTo = useCallback((step: number) => {
    beforeNext.current = null;
    setBlocker(null);
    setState((s) => ({ ...s, step: Math.min(Math.max(step, 0), LAST) }));
  }, []);
  const finish = useCallback(
    (path: string | null) => {
      sessionStorage.removeItem(WIZARD_STORAGE_KEY);
      if (path) {
        navigate(path);
        return;
      }
      beforeNext.current = null;
      setBlocker(null);
      setState(initialWizardState);
    },
    [navigate],
  );

  const next = async () => {
    const fn = beforeNext.current;
    if (fn) {
      setBusy(true);
      const ok = await fn().finally(() => setBusy(false));
      if (!ok) return;
    }
    goTo(state.step + 1);
  };

  const key = STEP_KEYS[state.step] ?? 'vehicle';
  const View = VIEWS[key];
  const props: StepProps = { state, update, setBlocker, registerBeforeNext, goTo, finish, device: device.data ?? null };

  return (
    <div className="page wizard">
      <div className="wizard-head">
        <h1>{w.title}</h1>
        {state.step < LAST && (
          <button type="button" className="btn-link" onClick={() => setConfirmCancel(true)}>
            {w.cancel}
          </button>
        )}
      </div>
      <p className="wizard-count">{w.stepOf(state.step + 1, STEP_KEYS.length)}</p>
      <div
        className="wizard-progress"
        role="progressbar"
        aria-label={w.title}
        aria-valuemin={1}
        aria-valuemax={STEP_KEYS.length}
        aria-valuenow={state.step + 1}
      >
        <div style={{ width: `${((state.step + 1) / STEP_KEYS.length) * 100}%` }} />
      </div>
      <ol className="wizard-steps">
        {STEP_KEYS.map((k, i) => (
          <li key={k} className={i < state.step ? 'done' : i === state.step ? 'current' : ''} aria-current={i === state.step ? 'step' : undefined}>
            <span className="wizard-dot">{i < state.step ? '✓' : i + 1}</span>
            <span className="wizard-step-name">{w.steps[k]}</span>
          </li>
        ))}
      </ol>
      <section className="wizard-body" aria-label={w.steps[key]}>
        <View key={key} {...props} />
      </section>
      {state.step < WAITING + 1 && (
        <div className="wizard-nav">
          {state.step > 0 && (
            <button type="button" className="wizard-btn" onClick={() => goTo(state.step - 1)} disabled={busy}>
              {w.back}
            </button>
          )}
          {state.step < WAITING && (
            <button type="button" className="wizard-btn btn-primary" onClick={() => void next()} disabled={blocker !== null || busy}>
              {busy ? w.saving : w.next}
            </button>
          )}
        </div>
      )}
      {state.step < WAITING && blocker && <p className="wizard-blocker">{blocker}</p>}
      {confirmCancel && (
        <Modal title={w.cancelTitle} onClose={() => setConfirmCancel(false)}>
          <p>{w.cancelBody}</p>
          <div className="row-end">
            <button type="button" className="wizard-btn" onClick={() => setConfirmCancel(false)}>
              {w.cancelNo}
            </button>
            <button type="button" className="wizard-btn btn-danger" onClick={() => finish('/')}>
              {w.cancelYes}
            </button>
          </div>
        </Modal>
      )}
    </div>
  );
}
