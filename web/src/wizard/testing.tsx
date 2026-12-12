// Test helpers for the wizard: seeded sessionStorage, a JSON response and the wizard routes.
import { Route, Routes } from 'react-router-dom';
import type { User } from '../api/types';
import { renderWithProviders } from '../test/render';
import { initialWizardState, WIZARD_STORAGE_KEY, type WizardState } from './types';
import { LinkWizardRoute } from './WizardPage';

export const json = (status: number, body: unknown) =>
  new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } });

/** Stores a wizard state as if the user had reloaded the page at that point. */
export function seed(patch: Partial<WizardState>): void {
  sessionStorage.setItem(WIZARD_STORAGE_KEY, JSON.stringify({ ...initialWizardState, ...patch }));
}

export function stored(): WizardState | null {
  const raw = sessionStorage.getItem(WIZARD_STORAGE_KEY);
  return raw ? (JSON.parse(raw) as WizardState) : null;
}

export function renderWizard(opts: { user?: User } = {}) {
  return renderWithProviders(
    <Routes>
      <Route path="/vehicles/link" element={<LinkWizardRoute />} />
      <Route path="/vehicles/:id" element={<p>Detalle del vehículo</p>} />
      <Route path="/" element={<p>Inicio</p>} />
    </Routes>,
    { route: '/vehicles/link', ...opts },
  );
}
