// Small shared UI pieces: modal, form field, error box.
import { useEffect, useId, type ReactElement, type ReactNode } from 'react';
import { es } from '../i18n/es';
import { errorMessage } from '../lib/errors';

export function Modal({
  title,
  onClose,
  children,
  wide,
}: {
  title: string;
  onClose: () => void;
  children: ReactNode;
  wide?: boolean;
}) {
  const titleId = useId();
  useEffect(() => {
    const onKeyDown = ({ key: pressed }: KeyboardEvent) => {
      if (pressed === 'Escape') onClose();
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [onClose]);
  return (
    <div className="modal-backdrop" onMouseDown={(ev) => ev.target === ev.currentTarget && onClose()}>
      <div className={`modal${wide ? ' modal-wide' : ''}`} role="dialog" aria-modal="true" aria-labelledby={titleId}>
        <div className="modal-head">
          <h2 id={titleId}>{title}</h2>
          <button type="button" className="icon-btn" aria-label={es.app.close} onClick={onClose}>
            ×
          </button>
        </div>
        {children}
      </div>
    </div>
  );
}

/** Label + control + error, with proper label association. */
export function Field({
  label,
  error,
  hint,
  children,
  inline,
}: {
  label: string;
  error?: string | undefined;
  hint?: string;
  inline?: boolean;
  children: (id: string) => ReactElement;
}) {
  const id = useId();
  return (
    <div className={`field${inline ? ' field-inline' : ''}${error ? ' field-invalid' : ''}`}>
      <label htmlFor={id}>{label}</label>
      {children(id)}
      {hint && <div className="field-hint">{hint}</div>}
      {error && <div className="field-error">{error}</div>}
    </div>
  );
}

export function ErrorBox({ error, ctx }: { error: unknown; ctx?: { maxSpeedKmh?: number | undefined } }) {
  if (!error) return null;
  return (
    <div className="error-box" role="alert">
      {errorMessage(error, ctx)}
    </div>
  );
}

export function Loading() {
  return <div className="muted">{es.app.loading}</div>;
}
