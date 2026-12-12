// Prominent entry point to the "Vincular vehículo" wizard; operators only.
import { Link } from 'react-router-dom';
import { useAuth } from '../auth/auth';
import { w } from './strings';

export function LinkVehicleButton({ className = '' }: { className?: string }) {
  const { isOperator } = useAuth();
  if (!isOperator) return null;
  return (
    <Link className={`btn btn-primary btn-link-vehicle ${className}`.trim()} to="/vehicles/link">
      <span aria-hidden="true">＋ </span>
      {w.linkButton}
    </Link>
  );
}
