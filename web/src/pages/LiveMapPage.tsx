// Live map (F01): every vehicle with a heading arrow, side list with status badges,
// click → detail, follow-vehicle mode. Markers replay only the real reported points a few
// seconds behind (live-playback L5, see map/playback.ts), fed from every live position message;
// the side list keeps showing the newest real data.
import { useQuery } from '@tanstack/react-query';
import * as maplibregl from 'maplibre-gl';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { Link, useNavigate } from 'react-router-dom';
import { api } from '../api/client';
import { keys } from '../api/keys';
import type { Device, LiveMessage } from '../api/types';
import { OnlineBadge, StatusBadges } from '../components/Badges';
import { ErrorBox, Loading } from '../components/ui';
import { es } from '../i18n/es';
import { useLiveMessages } from '../live/LiveProvider';
import { formatAgo, formatLaPaz } from '../lib/time';
import { useNow } from '../lib/useNow';
import { vehicleState } from '../lib/vehicle';
import { createVehicleMarkerEl, setVehicleMarkerHeading, setVehicleMarkerWaiting, updateVehicleMarkerEl } from '../map/markers';
import { addPosition, createTrack, drawn, jumpToNow, lagSeconds, needsFrames, setProfileInterval, type Track } from '../map/playback';
import { boundsOf, useMap } from '../map/useMap';
import { LinkVehicleButton } from '../wizard/LinkVehicleButton';

const prefersReducedMotion = () =>
  typeof window.matchMedia === 'function' && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
const isHidden = () => document.visibilityState === 'hidden';

interface PlaybackView {
  /** Legend delay in seconds (the largest among the vehicles), null without vehicles. */
  lag: number | null;
  /** Vehicles holding on their newest point, waiting for signal → newest device time (ms). */
  waiting: ReadonlyMap<number, number>;
}

const sameView = (a: PlaybackView, b: PlaybackView) =>
  a.lag === b.lag && a.waiting.size === b.waiting.size && [...a.waiting].every(([id, t]) => b.waiting.get(id) === t);

export function LiveMapPage() {
  const devices = useQuery({ queryKey: keys.devices, queryFn: api.devices });
  const navigate = useNavigate();
  const now = useNow(1_000);
  const container = useRef<HTMLDivElement>(null);
  const map = useMap(container);
  const markers = useRef(new Map<number, maplibregl.Marker>());
  const tracks = useRef(new Map<number, Track>());
  const frame = useRef<number | null>(null);
  const fitted = useRef(false);
  const [follow, setFollow] = useState<number | null>(null);
  const followRef = useRef<number | null>(null);
  const [panelOpen, setPanelOpen] = useState(true);
  const [filter, setFilter] = useState('');
  const [view, setView] = useState<PlaybackView>({ lag: null, waiting: new Map() });

  const list = useMemo(() => {
    const f = filter.trim().toLowerCase();
    const all = devices.data ?? [];
    const shown = f ? all.filter((d) => `${d.name} ${d.plate} ${d.imei}`.toLowerCase().includes(f)) : all;
    return [...shown].sort((a, b) => Number(b.online) - Number(a.online) || a.name.localeCompare(b.name, 'es'));
  }, [devices.data, filter]);

  /** Draws every vehicle at `nowMs`; returns whether any still needs animation frames. */
  const draw = useCallback(
    (nowMs: number) => {
      const reducedMotion = prefersReducedMotion();
      let active = false;
      for (const [id, t] of tracks.current) {
        const m = markers.current.get(id);
        const d = m && drawn(t, nowMs, { reducedMotion });
        if (!m || !d) continue;
        m.setLngLat([d.lon, d.lat]);
        setVehicleMarkerHeading(m.getElement(), d.heading);
        if (id === followRef.current && map && !map.isMoving()) map.jumpTo({ center: [d.lon, d.lat] });
        if (!reducedMotion && needsFrames(t)) active = true;
      }
      return active;
    },
    [map],
  );

  // One shared requestAnimationFrame loop draws all vehicles; it stops when none needs drawing
  // and nothing animates while the tab is hidden.
  const refresh = useCallback(() => {
    if (isHidden()) return;
    if (!draw(Date.now()) || frame.current !== null) return;
    const step = () => {
      frame.current = null;
      if (!isHidden() && draw(Date.now())) frame.current = requestAnimationFrame(step);
    };
    frame.current = requestAnimationFrame(step);
  }, [draw]);

  // Every live position feeds the playback, so points between renders are never lost.
  useLiveMessages(
    useCallback(
      (msg: LiveMessage) => {
        if (msg.type !== 'position') return;
        const t = tracks.current.get(msg.data.device_id);
        if (t && addPosition(t, msg.data, Date.now(), true)) refresh();
      },
      [refresh],
    ),
  );

  // markers
  useEffect(() => {
    if (!map || !devices.data) return;
    const seen = new Set<number>();
    const nowMs = Date.now();
    for (const d of devices.data) {
      const p = d.last_position;
      if (!p) continue;
      seen.add(d.id);
      let t = tracks.current.get(d.id);
      if (!t) {
        t = createTrack();
        tracks.current.set(d.id, t);
      }
      setProfileInterval(t, d.profile?.timer_acc_on_secs);
      addPosition(t, p, nowMs, false);
      let m = markers.current.get(d.id);
      if (!m) {
        // A vehicle known only by a re-uploaded point still shows there, without playback.
        const at = drawn(t, nowMs, { reducedMotion: prefersReducedMotion() }) ?? { lat: p.lat, lon: p.lon, heading: p.course };
        const el = createVehicleMarkerEl(d, () => navigate(`/vehicles/${d.id}`));
        setVehicleMarkerHeading(el, at.heading);
        m = new maplibregl.Marker({ element: el }).setLngLat([at.lon, at.lat]).addTo(map);
        markers.current.set(d.id, m);
      } else {
        // State from the newest real data; position and arrow are redrawn by refresh() below.
        updateVehicleMarkerEl(m.getElement(), d);
      }
    }
    for (const [id, m] of markers.current) {
      if (!seen.has(id)) {
        m.remove();
        markers.current.delete(id);
      }
    }
    for (const id of tracks.current.keys()) if (!seen.has(id)) tracks.current.delete(id);
    refresh();
    if (!fitted.current) {
      const b = boundsOf(devices.data.flatMap((d) => (d.last_position ? [d.last_position] : [])));
      if (b) {
        map.fitBounds(b, { padding: 60, maxZoom: 15, duration: 0 });
        fitted.current = true;
      }
    }
  }, [map, devices.data, navigate, refresh]);

  // Hidden tab: stop the loop; on return go straight to the current drawn position.
  useEffect(() => {
    const onVisibility = () => {
      if (isHidden()) {
        if (frame.current !== null) cancelAnimationFrame(frame.current);
        frame.current = null;
        return;
      }
      const nowMs = Date.now();
      for (const t of tracks.current.values()) jumpToNow(t, nowMs);
      refresh();
    };
    document.addEventListener('visibilitychange', onVisibility);
    return () => document.removeEventListener('visibilitychange', onVisibility);
  }, [refresh]);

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

  // Waiting notices and the legend delay, refreshed every second and on every update.
  useEffect(() => {
    const nowMs = Date.now();
    const reducedMotion = prefersReducedMotion();
    const waiting = new Map<number, number>();
    let lag: number | null = null;
    for (const [id, t] of tracks.current) {
      const d = drawn(t, nowMs, { reducedMotion });
      if (!d) continue;
      lag = Math.max(lag ?? 0, lagSeconds(t));
      if (d.waiting) waiting.set(id, d.newest.t);
      const el = markers.current.get(id)?.getElement();
      if (el) setVehicleMarkerWaiting(el, d.waiting ? es.vehicle.waitingSignal(formatAgo(new Date(d.newest.t).toISOString(), nowMs)) : null);
    }
    const next = { lag, waiting };
    setView((prev) => (sameView(prev, next) ? prev : next));
  }, [now, devices.data]);

  // follow mode: the frame loop centres on the drawn marker
  useEffect(() => {
    followRef.current = follow;
  }, [follow]);

  const drawnOf = (d: Device) => {
    const t = tracks.current.get(d.id);
    const at = t && drawn(t, Date.now(), { reducedMotion: prefersReducedMotion() });
    return at ?? d.last_position;
  };

  const focus = (d: Device) => {
    const p = drawnOf(d);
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
              {view.waiting.has(d.id) && (
                <div className="small wait-notice">
                  {es.vehicle.waitingSignal(formatAgo(new Date(view.waiting.get(d.id)!).toISOString(), now))}
                </div>
              )}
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
      {view.lag !== null && (
        <div className="map-legend" role="note">
          {es.map.playbackLegend(view.lag)}
        </div>
      )}
    </div>
  );
}
