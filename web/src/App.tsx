import { Navigate, Route, Routes } from 'react-router-dom';
import { AuthGate, OperatorOnly } from './auth/AuthGate';
import { Layout } from './components/Layout';
import { DevicesPage } from './pages/DevicesPage';
import { EventsPage } from './pages/EventsPage';
import { GeofencesPage } from './pages/GeofencesPage';
import { HistoryPage } from './pages/HistoryPage';
import { LiveMapPage } from './pages/LiveMapPage';
import { LoginPage } from './pages/LoginPage';
import { ReportsPage } from './pages/ReportsPage';
import { SettingsPage } from './pages/SettingsPage';
import { UsersPage } from './pages/UsersPage';
import { VehiclePage } from './pages/VehiclePage';
import { LinkWizardRoute } from './wizard/WizardPage';

export function App() {
  return (
    <Routes>
      <Route path="/login" element={<LoginPage />} />
      <Route
        element={
          <AuthGate>
            <Layout />
          </AuthGate>
        }
      >
        <Route index element={<LiveMapPage />} />
        <Route path="vehicles/link" element={<LinkWizardRoute />} />
        <Route path="vehicles/:id" element={<VehiclePage />} />
        <Route path="history" element={<HistoryPage />} />
        <Route path="events" element={<EventsPage />} />
        <Route path="geofences" element={<GeofencesPage />} />
        <Route path="reports" element={<ReportsPage />} />
        <Route
          path="devices"
          element={
            <OperatorOnly>
              <DevicesPage />
            </OperatorOnly>
          }
        />
        <Route
          path="users"
          element={
            <OperatorOnly>
              <UsersPage />
            </OperatorOnly>
          }
        />
        <Route path="settings" element={<SettingsPage />} />
        <Route path="*" element={<Navigate to="/" replace />} />
      </Route>
    </Routes>
  );
}
