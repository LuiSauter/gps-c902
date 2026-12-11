import { useMutation, useQueryClient } from '@tanstack/react-query';
import { useState } from 'react';
import { useNavigate, useSearchParams } from 'react-router-dom';
import { ApiError, api } from '../api/client';
import { keys } from '../api/keys';
import { MOCK } from '../api/runtime';
import { es } from '../i18n/es';
import { errorMessage } from '../lib/errors';

/** Only same-app relative paths are allowed as the post-login target. */
function safeNext(next: string | null): string {
  return next && next.startsWith('/') && !next.startsWith('//') ? next : '/';
}

export function LoginPage() {
  const [username, setUsername] = useState('');
  const [password, setPassword] = useState('');
  const navigate = useNavigate();
  const [params] = useSearchParams();
  const qc = useQueryClient();
  const login = useMutation({
    mutationFn: () => api.login(username.trim(), password),
    onSuccess: (user) => {
      qc.setQueryData(keys.me, user);
      navigate(safeNext(params.get('next')), { replace: true });
    },
  });
  const err = login.error;
  const message =
    err instanceof ApiError && err.status === 401 ? es.login.invalid : err instanceof ApiError && err.status === 429 ? es.login.rateLimited : err ? errorMessage(err) : null;

  return (
    <div className="login-page">
      <form
        className="card login-card"
        onSubmit={(ev) => {
          ev.preventDefault();
          login.mutate();
        }}
      >
        <h1>{es.app.title}</h1>
        <h2>{es.login.title}</h2>
        <label>
          <span>{es.login.username}</span>
          <input autoComplete="username" autoCapitalize="none" value={username} onChange={(ev) => setUsername(ev.target.value)} required />
        </label>
        <label>
          <span>{es.login.password}</span>
          <input
            type="password"
            autoComplete="current-password"
            value={password}
            onChange={(ev) => setPassword(ev.target.value)}
            required
          />
        </label>
        {message && (
          <div className="error-box" role="alert">
            {message}
          </div>
        )}
        <button type="submit" className="btn-primary" disabled={login.isPending}>
          {es.login.submit}
        </button>
        {MOCK && <p className="field-hint">{es.login.mockHint}</p>}
      </form>
    </div>
  );
}
