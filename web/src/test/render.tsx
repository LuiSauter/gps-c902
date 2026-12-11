import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { render } from '@testing-library/react';
import type { ReactElement } from 'react';
import { MemoryRouter } from 'react-router-dom';
import type { User } from '../api/types';
import { AuthContext } from '../auth/auth';
import { operatorUser } from './fixtures';

export function renderWithProviders(ui: ReactElement, opts: { user?: User; route?: string } = {}) {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  const user = opts.user ?? operatorUser;
  const value = { user, isOperator: user.role === 'operator', logout: async () => {} };
  const result = render(
    <QueryClientProvider client={qc}>
      <AuthContext.Provider value={value}>
        <MemoryRouter initialEntries={[opts.route ?? '/']}>{ui}</MemoryRouter>
      </AuthContext.Provider>
    </QueryClientProvider>,
  );
  return { ...result, qc };
}
