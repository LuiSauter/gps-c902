// Shared contract of the vehicle linking wizard (route /vehicles/link).
// WizardPage owns the state and the stepper; each step is a component receiving StepProps.
import type { Device } from '../api/types';

export type Operator = 'Entel' | 'Tigo' | 'Viva' | 'Otro';

export const STEP_KEYS = ['vehicle', 'gps', 'install', 'sms', 'waiting', 'done'] as const;
export type StepKey = (typeof STEP_KEYS)[number];

export interface WizardState {
  /** Index into STEP_KEYS. */
  step: number;
  name: string;
  plate: string;
  /** Digits only, 15 when valid. */
  imei: string;
  simPhone: string;
  operator: Operator | '';
  /** Set once the device was created (step "gps"); later visits PATCH it. */
  deviceId: number | null;
  /** Step "install": the user confirmed the GPS is wired and powered. */
  installed: boolean;
  /** Step "sms": the user marked each setup SMS as sent. */
  smsSent: [boolean, boolean];
}

export const initialWizardState: WizardState = {
  step: 0,
  name: '',
  plate: '',
  imei: '',
  simPhone: '',
  operator: '',
  deviceId: null,
  installed: false,
  smsSent: [false, false],
};

/** sessionStorage key: a reload resumes the wizard. */
export const WIZARD_STORAGE_KEY = 'fleet.linkWizard';

export interface StepProps {
  state: WizardState;
  update: (patch: Partial<WizardState>) => void;
  /** null = the step is valid and "Siguiente" is enabled; otherwise the Spanish reason shown under it. */
  setBlocker: (reason: string | null) => void;
  /**
   * Work to run when the user presses "Siguiente" (e.g. creating the device).
   * Resolve true to advance, false to stay. Pass null to clear.
   */
  registerBeforeNext: (fn: (() => Promise<boolean>) | null) => void;
  goTo: (step: number) => void;
  /** Ends the wizard and clears sessionStorage: navigate to `path`, or restart at step 1 when null. */
  finish: (path: string | null) => void;
  /** Latest server copy of the device once deviceId is set (kept fresh by live messages). */
  device: Device | null;
}
