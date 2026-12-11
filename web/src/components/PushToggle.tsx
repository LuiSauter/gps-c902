import { useEffect, useState } from 'react';
import { ApiError } from '../api/client';
import { es } from '../i18n/es';
import { errorMessage } from '../lib/errors';
import { currentSubscription, disablePush, enablePush, isIos, pushSupport } from '../push/push';

export function PushToggle() {
  const support = pushSupport();
  const [enabled, setEnabled] = useState<boolean | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (support !== 'ok') return;
    void currentSubscription().then((s) => setEnabled(!!s));
  }, [support]);

  const toggle = async () => {
    setBusy(true);
    setError(null);
    const turningOff = !!enabled;
    try {
      if (turningOff) {
        await disablePush();
        setEnabled(false);
      } else {
        await enablePush();
        setEnabled(true);
      }
    } catch (e) {
      if (e instanceof Error && e.message === 'permission_denied') setError(es.push.denied);
      // The server answers 404 on the push endpoints when it has no VAPID keys (docs/api.md).
      else if (e instanceof ApiError && e.status === 404) setError(es.push.notConfigured);
      else setError(`${turningOff ? es.push.disableError : es.push.error} ${errorMessage(e)}`);
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="card">
      <h3>{es.push.title}</h3>
      {support === 'mock' && <p className="muted">{es.push.mock}</p>}
      {support === 'unsupported' && <p className="muted">{es.push.unsupported}</p>}
      {support === 'ok' && (
        <>
          <p>{enabled ? es.push.enabled : es.push.disabled}</p>
          <button type="button" className="btn-primary" disabled={busy || enabled === null} onClick={() => void toggle()}>
            {enabled ? es.push.disable : es.push.enable}
          </button>
        </>
      )}
      {error && (
        <div className="error-box" role="alert">
          {error}
        </div>
      )}
      <p className={`field-hint${isIos() ? ' warning-box' : ''}`}>{es.push.iphone}</p>
    </section>
  );
}
