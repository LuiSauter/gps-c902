import { createContext, useContext } from 'react';
import type { User } from '../api/types';

export interface AuthValue {
  user: User;
  isOperator: boolean;
  logout: () => Promise<void>;
}

export const AuthContext = createContext<AuthValue | null>(null);

export function useAuth(): AuthValue {
  const v = useContext(AuthContext);
  if (!v) throw new Error('useAuth outside AuthContext');
  return v;
}
