import { useQuery, useQueryClient } from '@tanstack/react-query';
import { useCallback, useMemo, type ReactNode } from 'react';
import { Navigate, useLocation } from 'react-router-dom';
import { ApiError, api } from '../api/client';
import { keys } from '../api/keys';
import { es } from '../i18n/es';
import { LiveProvider } from '../live/LiveProvider';
import { errorMessage } from '../lib/errors';
import { AuthContext, useAuth } from './auth';

/** Loads the session user; without a session the client redirects to /login on 401. */
export function AuthGate({ children }: { children: ReactNode }) {
  const qc = useQueryClient();
  const location = useLocation();
  const me = useQuery({ queryKey: keys.me, queryFn: api.me, retry: false, staleTime: Infinity });

  const logout = useCallback(async () => {
    try {
      await api.logout();
    } finally {
      qc.clear();
      window.location.assign('/login');
    }
  }, [qc]);

  const value = useMemo(
    () => (me.data ? { user: me.data, isOperator: me.data.role === 'operator', logout } : null),
    [me.data, logout],
  );

  if (me.isPending) return <div className="page-center">{es.app.loading}</div>;
  if (me.error instanceof ApiError && me.error.status === 401) {
    const next = location.pathname + location.search;
    return <Navigate to={next === '/' ? '/login' : `/login?next=${encodeURIComponent(next)}`} replace />;
  }
  if (!value) {
    return (
      <div className="page-center">
        <p>{errorMessage(me.error)}</p>
        <button type="button" onClick={() => void me.refetch()}>
          {es.app.retry}
        </button>
      </div>
    );
  }
  return (
    <AuthContext.Provider value={value}>
      <LiveProvider>{children}</LiveProvider>
    </AuthContext.Provider>
  );
}

/** Route guard for operator-only pages (devices, users). */
export function OperatorOnly({ children }: { children: ReactNode }) {
  const { isOperator } = useAuth();
  if (!isOperator) return <Navigate to="/" replace />;
  return <>{children}</>;
}
