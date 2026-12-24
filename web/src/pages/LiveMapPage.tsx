// Live map (F01): every vehicle with a heading arrow, side list with status badges,
// click → detail, follow-vehicle mode. Updates arrive through the live stream; markers glide
// between reports (realistic-tracking L4, see map/glide.ts).
import { useQuery } from '@tanstack/react-query';
import * as maplibregl from 'maplibre-gl';
import { useEffect, useMemo, useRef, useState } from 'react';
import { Link, useNavigate } from 'react-router-dom';
import { api } from '../api/client';
import { keys } from '../api/keys';
import type { Device } from '../api/types';
import { OnlineBadge, StatusBadges } from '../components/Badges';
import { ErrorBox, Loading } from '../components/ui';
import { es } from '../i18n/es';
import { formatLaPaz } from '../lib/time';
import { useNow } from '../lib/useNow';
import { vehicleState } from '../lib/vehicle';
import { drawnAt, isGliding, track, type GlideEnv, type Track } from '../map/glide';
import { createVehicleMarkerEl, updateVehicleMarkerEl } from '../map/markers';
import { boundsOf, useMap } from '../map/useMap';
import { LinkVehicleButton } from '../wizard/LinkVehicleButton';

function glideEnv(): GlideEnv {
  const reducedMotion = typeof window.matchMedia === 'function' && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
  return { now: performance.now(), reducedMotion, hidden: document.visibilityState === 'hidden' };
}

export function LiveMapPage() {
  const devices = useQuery({ queryKey: keys.devices, queryFn: api.devices });
  const navigate = useNavigate();
  const now = useNow();
  const container = useRef<HTMLDivElement>(null);
  const map = useMap(container);
  const markers = useRef(new Map<number, maplibregl.Marker>());
  const tracks = useRef(new Map<number, Track>());
  const frame = useRef<number | null>(null);
  const fitted = useRef(false);
  const [follow, setFollow] = useState<number | null>(null);
  const [panelOpen, setPanelOpen] = useState(true);
  const [filter, setFilter] = useState('');

  const list = useMemo(() => {
    const f = filter.trim().toLowerCase();
    const all = devices.data ?? [];
    const shown = f ? all.filter((d) => `${d.name} ${d.plate} ${d.imei}`.toLowerCase().includes(f)) : all;
    return [...shown].sort((a, b) => Number(b.online) - Number(a.online) || a.name.localeCompare(b.name, 'es'));
  }, [devices.data, filter]);

  // markers
  useEffect(() => {
    if (!map || !devices.data) return;
    const seen = new Set<number>();
    const env = glideEnv();
    for (const d of devices.data) {
      const p = d.last_position;
      if (!p) continue;
      seen.add(d.id);
      let m = markers.current.get(d.id);
      const t = track(m ? tracks.current.get(d.id) : undefined, p, env);
      tracks.current.set(d.id, t);
      const at = drawnAt(t, env.now);
      if (!m) {
        const el = createVehicleMarkerEl(d, () => navigate(`/vehicles/${d.id}`));
        m = new maplibregl.Marker({ element: el }).setLngLat([at.lon, at.lat]).addTo(map);
        markers.current.set(d.id, m);
      } else {
        m.setLngLat([at.lon, at.lat]);
        updateVehicleMarkerEl(m.getElement(), d);
      }
    }
    for (const [id, m] of markers.current) {
      if (!seen.has(id)) {
        m.remove();
        markers.current.delete(id);
        tracks.current.delete(id);
      }
    }
    // One requestAnimationFrame loop moves every gliding marker; it stops once none is left.
    const step = () => {
      frame.current = null;
      const now = performance.now();
      let active = false;
      for (const [id, t] of tracks.current) {
        if (!t.glide) continue;
        const at = drawnAt(t, now);
        markers.current.get(id)?.setLngLat([at.lon, at.lat]);
        if (isGliding(t, now)) active = true;
        else tracks.current.set(id, { reported: t.reported, glide: null });
      }
      if (active) frame.current = requestAnimationFrame(step);
    };
    const gliding = [...tracks.current.values()].some((t) => isGliding(t, env.now));
    if (gliding && frame.current === null) frame.current = requestAnimationFrame(step);
    if (!fitted.current) {
      const b = boundsOf(devices.data.flatMap((d) => (d.last_position ? [d.last_position] : [])));
      if (b) {
        map.fitBounds(b, { padding: 60, maxZoom: 15, duration: 0 });
        fitted.current = true;
      }
    }
  }, [map, devices.data, navigate]);

  useEffect(() => {
    const current = markers.current;
    const currentTracks = tracks.current;
    return () => {
      if (frame.current !== null) cancelAnimationFrame(frame.current);
      frame.current = null;
      for (const m of current.values()) m.remove();
      current.clear();
      currentTracks.clear();
    };
  }, [map]);

  // follow mode
  const followed = devices.data?.find((d) => d.id === follow)?.last_position;
  useEffect(() => {
    if (map && followed) map.easeTo({ center: [followed.lon, followed.lat], duration: 800 });
  }, [map, followed]);

  const focus = (d: Device) => {
    const p = d.last_position;
    if (map && p) map.flyTo({ center: [p.lon, p.lat], zoom: Math.max(map.getZoom(), 15) });
    if (window.matchMedia('(max-width: 768px)').matches) setPanelOpen(false);
  };

  return (
    <div className={`split${panelOpen ? '' : ' panel-closed'}`}>
      <aside className="side-panel" aria-label={es.nav.panel}>
        <LinkVehicleButton />
        <input
          className="search"
          type="search"
          placeholder={es.vehicle.filter}
          aria-label={es.vehicle.filter}
          value={filter}
          onChange={(ev) => setFilter(ev.target.value)}
        />
        {devices.isPending && <Loading />}
        <ErrorBox error={devices.error} />
        {devices.data?.length === 0 && <p className="muted">{es.vehicle.noVehicles}</p>}
        <ul className="vehicle-list">
          {list.map((d) => (
            <li key={d.id} className={`vehicle-item state-${vehicleState(d)}${follow === d.id ? ' following' : ''}`}>
              <button type="button" className="vehicle-head" onClick={() => focus(d)}>
                <span className="vehicle-name">{d.name}</span>
                <span className="vehicle-plate">{d.plate}</span>
              </button>
              <OnlineBadge device={d} now={now} />
              <StatusBadges device={d} />
              {d.last_position?.address && <div className="small muted">{d.last_position.address}</div>}
              <div className="small muted">{formatLaPaz(d.last_position?.device_time)}</div>
              <div className="btn-row">
                <button
                  type="button"
                  className={`btn-small${follow === d.id ? ' btn-primary' : ''}`}
                  aria-pressed={follow === d.id}
                  disabled={!d.last_position}
                  onClick={() => {
                    setFollow(follow === d.id ? null : d.id);
                    if (follow !== d.id) focus(d);
                  }}
                >
                  {follow === d.id ? es.vehicle.following : es.vehicle.follow}
                </button>
                <Link className="btn btn-small" to={`/vehicles/${d.id}`}>
                  {es.vehicle.detail}
                </Link>
                <Link className="btn btn-small" to={`/history?device=${d.id}`}>
                  {es.vehicle.history}
                </Link>
              </div>
            </li>
          ))}
        </ul>
      </aside>
      <button
        type="button"
        className="panel-toggle"
        aria-expanded={panelOpen}
        aria-label={es.nav.panel}
        onClick={() => setPanelOpen((o) => !o)}
      >
        {panelOpen ? '◀' : '▶'}
      </button>
      <div className="map" ref={container} />
    </div>
  );
}
