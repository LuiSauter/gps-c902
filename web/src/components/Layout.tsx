import { useState } from 'react';
import { NavLink, Outlet } from 'react-router-dom';
import { MOCK } from '../api/runtime';
import { useAuth } from '../auth/auth';
import { es } from '../i18n/es';
import { useLive } from '../live/LiveProvider';
import { AlertBanner } from './AlertBanner';

export function NavLinks({ onNavigate }: { onNavigate?: () => void }) {
  const { isOperator } = useAuth();
  const links: [string, string, boolean][] = [
    ['/', es.nav.map, true],
    ['/history', es.nav.history, true],
    ['/events', es.nav.events, true],
    ['/geofences', es.nav.geofences, true],
    ['/reports', es.nav.reports, true],
    ['/devices', es.nav.devices, isOperator],
    ['/users', es.nav.users, isOperator],
    ['/settings', es.nav.settings, true],
  ];
  return (
    <nav className="nav">
      {links
        .filter(([, , show]) => show)
        .map(([to, label]) => (
          <NavLink key={to} to={to} end={to === '/'} onClick={onNavigate}>
            {label}
          </NavLink>
        ))}
    </nav>
  );
}

export function Layout() {
  const { user, logout } = useAuth();
  const { state } = useLive();
  const [open, setOpen] = useState(false);
  const liveLabel = state === 'open' ? es.live.connected : state === 'connecting' ? es.live.connecting : es.live.disconnected;
  return (
    <div className="app">
      <header className={`topbar${open ? ' topbar-open' : ''}`}>
        <button
          type="button"
          className="icon-btn menu-btn"
          aria-label={es.nav.menu}
          aria-expanded={open}
          onClick={() => setOpen((o) => !o)}
        >
          ☰
        </button>
        <span className="brand">{es.app.title}</span>
        <NavLinks onNavigate={() => setOpen(false)} />
        <div className="topbar-right">
          <span className={`live-dot live-${state}`} title={liveLabel} aria-label={liveLabel} role="status" />
          <span className="user">
            {user.username} · {es.roles[user.role]}
          </span>
          <button type="button" className="btn-link" onClick={() => void logout()}>
            {es.nav.logout}
          </button>
        </div>
      </header>
      {MOCK && <div className="mock-banner">{es.app.mockBanner}</div>}
      <AlertBanner />
      <main className="main">
        <Outlet />
      </main>
    </div>
  );
}
