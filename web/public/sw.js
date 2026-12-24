/* Service worker for browser push notifications (T7, D5).
 * Push payload (docs/api.md): {"event": Event, "device_name": "Camión 01"}.
 * Plain JS: it is served as-is from /sw.js.
 * The Spanish labels below mirror src/i18n/es.ts (events.types); a service worker
 * cannot import the app bundle, so keep both in sync. */
'use strict';

const TYPE_LABELS = {
  sos: 'SOS (pánico)',
  power_cut: 'Corte de alimentación',
  vibration: 'Vibración',
  acc_on: 'Motor encendido',
  acc_off: 'Motor apagado',
  low_battery: 'Batería interna baja',
  external_low_voltage: 'Batería del vehículo baja',
  removal: 'Retiro del equipo',
  harsh_acceleration: 'Aceleración brusca',
  harsh_braking: 'Frenado brusco',
  jammer: 'Inhibidor detectado',
  overspeed: 'Exceso de velocidad',
  geofence_enter: 'Entrada a geocerca',
  geofence_exit: 'Salida de geocerca',
  device_online: 'Equipo conectado',
  device_offline: 'Equipo desconectado',
  fuel_cut: 'Combustible cortado',
  fuel_restore: 'Combustible restablecido',
  other: 'Otro',
  trip_start: 'Inicio de viaje',
  trip_end: 'Fin de viaje',
  idle: 'Ralentí prolongado',
  continuous_driving: 'Conducción continua',
  maintenance_due: 'Mantenimiento por km',
};

const timeFmt = new Intl.DateTimeFormat('es-BO', {
  timeZone: 'America/La_Paz',
  day: '2-digit',
  month: '2-digit',
  year: 'numeric',
  hour: '2-digit',
  minute: '2-digit',
  second: '2-digit',
  hourCycle: 'h23',
});

self.addEventListener('install', () => self.skipWaiting());
self.addEventListener('activate', (event) => event.waitUntil(self.clients.claim()));

self.addEventListener('push', (event) => {
  let payload;
  try {
    payload = event.data ? event.data.json() : null;
  } catch {
    payload = null;
  }
  const ev = payload && payload.event && typeof payload.event === 'object' ? payload.event : null;
  const vehicle = payload && typeof payload.device_name === 'string' && payload.device_name ? payload.device_name : ev ? `Vehículo #${ev.device_id}` : '';
  const label = ev && TYPE_LABELS[ev.type] ? TYPE_LABELS[ev.type] : 'Alerta de flota';
  const critical = ev && ev.severity === 'critical';
  const when = ev && ev.time ? timeFmt.format(new Date(ev.time)) : '';
  const title = critical ? `⚠ ${label}` : label;
  const body = ev ? `${vehicle}${when ? ` · ${when}` : ''}` : '';
  event.waitUntil(
    self.registration.showNotification(title, {
      body,
      tag: ev ? `event-${ev.id}` : undefined,
      requireInteraction: !!critical,
      icon: '/icon.svg',
      data: { url: ev ? `/vehicles/${ev.device_id}` : '/events' },
    }),
  );
});

self.addEventListener('notificationclick', (event) => {
  event.notification.close();
  const url = (event.notification.data && event.notification.data.url) || '/events';
  event.waitUntil(
    self.clients.matchAll({ type: 'window', includeUncontrolled: true }).then((wins) => {
      for (const w of wins) {
        if ('focus' in w) {
          w.navigate(url);
          return w.focus();
        }
      }
      return self.clients.openWindow(url);
    }),
  );
});
