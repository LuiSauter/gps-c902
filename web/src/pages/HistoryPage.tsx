// History and playback (F02, F04, F47): route polyline, playback slider, stop markers,
// re-uploaded points highlighted, trips and stops lists with addresses.
import { useQuery } from '@tanstack/react-query';
import * as maplibregl from 'maplibre-gl';
import { useEffect, useMemo, useRef, useState } from 'react';
import { useSearchParams } from 'react-router-dom';
import { api } from '../api/client';
import { keys } from '../api/keys';
import type { Position } from '../api/types';
import { DeviceSelect, RangeFields, presetRange, rangeInputsFromIso, toIsoRange, type RangeInputs } from '../components/RangeFields';
import { ErrorBox, Loading } from '../components/ui';
import { es } from '../i18n/es';
import { reportReason } from '../lib/vehicle';
import { formatDuration, formatLaPaz, rangeErrorMessage, validateRange } from '../lib/time';
import { boundsOf, setGeoJson, useMap } from '../map/useMap';

const SPEEDS = [1, 2, 5, 10, 25];
const TICK_MS = 250;

function pointsFc(points: Position[]): GeoJSON.FeatureCollection {
  return {
    type: 'FeatureCollection',
    features: points.map((p) => ({ type: 'Feature', properties: {}, geometry: { type: 'Point', coordinates: [p.lon, p.lat] } })),
  };
}

export function HistoryPage() {
  const [params, setParams] = useSearchParams();
  const deviceParam = params.get('device') ? Number(params.get('device')) : undefined;
  const fromParam = params.get('from');
  const toParam = params.get('to');
  const [device, setDevice] = useState<number | undefined>(deviceParam);
  const [range, setRange] = useState<RangeInputs>(() =>
    fromParam && toParam ? rangeInputsFromIso(fromParam, toParam) : presetRange('today'),
  );
  const [formError, setFormError] = useState<string | null>(null);

  const committed = deviceParam && fromParam && toParam && !validateRange(fromParam, toParam) ? { id: deviceParam, from: fromParam, to: toParam } : null;
  const r = committed ? { from: committed.from, to: committed.to } : { from: '', to: '' };
  const positions = useQuery({
    queryKey: keys.positions(committed?.id ?? 0, r),
    queryFn: () => api.positions(committed!.id, r),
    enabled: !!committed,
  });
  const trips = useQuery({ queryKey: keys.trips(committed?.id ?? 0, r), queryFn: () => api.trips(committed!.id, r), enabled: !!committed });
  const stops = useQuery({ queryKey: keys.stops(committed?.id ?? 0, r), queryFn: () => api.stops(committed!.id, r), enabled: !!committed });

  const pts = useMemo(() => positions.data ?? [], [positions.data]);
  const [index, setIndex] = useState(0);
  const [playing, setPlaying] = useState(false);
  const [speed, setSpeed] = useState(5);

  useEffect(() => {
    setIndex(0);
    setPlaying(false);
  }, [pts]);

  useEffect(() => {
    if (!playing) return;
    const t = setInterval(() => {
      setIndex((i) => {
        const next = Math.min(pts.length - 1, i + speed);
        if (next >= pts.length - 1) setPlaying(false);
        return next;
      });
    }, TICK_MS);
    return () => clearInterval(t);
  }, [playing, speed, pts.length]);

  // map
  const container = useRef<HTMLDivElement>(null);
  const map = useMap(container);
  const cursor = useRef<maplibregl.Marker | null>(null);

  useEffect(() => {
    if (!map) return;
    const line: GeoJSON.Feature = {
      type: 'Feature',
      properties: {},
      geometry: { type: 'LineString', coordinates: pts.map((p) => [p.lon, p.lat]) },
    };
    setGeoJson(map, 'route', line);
    setGeoJson(map, 'reupload', pointsFc(pts.filter((p) => p.reupload)));
    setGeoJson(map, 'lbs', pointsFc(pts.filter((p) => p.source === 'lbs')));
    setGeoJson(map, 'stops', {
      type: 'FeatureCollection',
      features: (stops.data ?? []).map((s) => ({
        type: 'Feature',
        properties: { engine_on: s.engine_on },
        geometry: { type: 'Point', coordinates: [s.lon, s.lat] },
      })),
    });
    if (!map.getLayer('route-line')) {
      map.addLayer({ id: 'route-line', type: 'line', source: 'route', paint: { 'line-color': '#2563eb', 'line-width': 4, 'line-opacity': 0.8 } });
      map.addLayer({
        id: 'reupload-pts',
        type: 'circle',
        source: 'reupload',
        paint: { 'circle-radius': 5, 'circle-color': '#f97316', 'circle-stroke-color': '#fff', 'circle-stroke-width': 1.5 },
      });
      map.addLayer({
        id: 'lbs-pts',
        type: 'circle',
        source: 'lbs',
        paint: { 'circle-radius': 6, 'circle-color': 'rgba(168,85,247,0.25)', 'circle-stroke-color': '#a855f7', 'circle-stroke-width': 1.5 },
      });
      map.addLayer({
        id: 'stop-pts',
        type: 'circle',
        source: 'stops',
        paint: {
          'circle-radius': 8,
          'circle-color': ['case', ['get', 'engine_on'], '#eab308', '#dc2626'],
          'circle-stroke-color': '#fff',
          'circle-stroke-width': 2,
        },
      });
    }
    const b = boundsOf(pts);
    if (b) map.fitBounds(b, { padding: 50, maxZoom: 16, duration: 0 });
  }, [map, pts, stops.data]);

  const current = pts[index];
  useEffect(() => {
    if (!map) return;
    if (!current) {
      cursor.current?.remove();
      cursor.current = null;
      return;
    }
    if (!cursor.current) {
      const el = document.createElement('div');
      el.className = 'vmarker playback';
      el.innerHTML =
        '<span class="vmarker-arrow"><svg viewBox="0 0 24 24" width="28" height="28"><path d="M12 2 L20 21 L12 16.5 L4 21 Z" stroke="#fff" stroke-width="1.5"/></svg></span>';
      cursor.current = new maplibregl.Marker({ element: el }).setLngLat([current.lon, current.lat]).addTo(map);
    }
    cursor.current.setLngLat([current.lon, current.lat]);
    const arrow = cursor.current.getElement().querySelector<HTMLElement>('.vmarker-arrow');
    if (arrow) arrow.style.transform = `rotate(${current.course}deg)`;
    if (playing) map.panTo([current.lon, current.lat], { duration: TICK_MS });
  }, [map, current, playing]);

  const seek = (iso: string) => {
    const t = Date.parse(iso);
    const i = pts.findIndex((p) => Date.parse(p.device_time) >= t);
    if (i >= 0) {
      setPlaying(false);
      setIndex(i);
      const p = pts[i]!;
      map?.flyTo({ center: [p.lon, p.lat], zoom: Math.max(map.getZoom(), 15) });
    }
  };

  const submit = () => {
    const iso = toIsoRange(range);
    const err = validateRange(iso.from, iso.to);
    if (!device) return setFormError(es.history.selectDevice);
    if (err) return setFormError(rangeErrorMessage(err));
    setFormError(null);
    setParams({ device: String(device), from: iso.from!, to: iso.to! });
  };

  return (
    <div className="split history">
      <aside className="side-panel">
        <form
          className="stack"
          onSubmit={(ev) => {
            ev.preventDefault();
            submit();
          }}
        >
          <DeviceSelect label={es.history.device} value={device} onChange={setDevice} />
          <RangeFields value={range} onChange={setRange} />
          {formError && (
            <div className="error-box" role="alert">
              {formError}
            </div>
          )}
          <button type="submit" className="btn-primary">
            {es.history.load}
          </button>
        </form>
        {committed && positions.isPending && <Loading />}
        <ErrorBox error={positions.error ?? trips.error ?? stops.error} />
        {committed && positions.data && pts.length === 0 && <p className="muted">{es.history.noData}</p>}
        {pts.length > 0 && (
          <div className="playback-box">
            <div className="row">
              <button type="button" className="btn-primary" onClick={() => setPlaying((p) => !p)}>
                {playing ? `⏸ ${es.history.pause}` : `▶ ${es.history.play}`}
              </button>
              <select aria-label={es.history.speed} value={speed} onChange={(ev) => setSpeed(Number(ev.target.value))}>
                {SPEEDS.map((s) => (
                  <option key={s} value={s}>
                    ×{s}
                  </option>
                ))}
              </select>
              <span className="small muted">{es.history.points(pts.length)}</span>
            </div>
            <input
              type="range"
              className="slider"
              min={0}
              max={pts.length - 1}
              value={index}
              aria-label={es.history.title}
              onChange={(ev) => {
                setPlaying(false);
                setIndex(Number(ev.target.value));
              }}
            />
            {current && (
              <div className="small">
                <strong>{formatLaPaz(current.device_time)}</strong> · {es.vehicle.kmh(current.speed_kmh)}
                {current.acc != null && <> · {current.acc ? es.vehicle.accOn : es.vehicle.accOff}</>}
                {current.source === 'lbs' && <> · <span className="badge badge-warn">{es.vehicle.sourceLbs}</span></>}
                {current.reupload && <> · <span className="badge badge-reupload">{es.vehicle.reupload}</span></>}
                {reportReason(current.upload_mode) && <> · {reportReason(current.upload_mode)}</>}
                <div className="muted">{current.address ?? es.vehicle.noAddress}</div>
              </div>
            )}
            <div className="legend small">
              <span><i className="dot dot-reupload" /> {es.history.reuploadLegend}</span>
              <span><i className="dot dot-lbs" /> {es.history.lbsLegend}</span>
              <span><i className="dot dot-stop" /> {es.history.stopLegend}</span>
            </div>
          </div>
        )}
        {trips.data && trips.data.length > 0 && (
          <>
            <h3>{es.history.trips}</h3>
            <ul className="plain-list">
              {trips.data.map((t) => (
                <li key={t.start_time}>
                  <button type="button" className="list-btn" onClick={() => seek(t.start_time)}>
                    <strong>
                      {formatLaPaz(t.start_time)} → {formatLaPaz(t.end_time).slice(11)}
                    </strong>
                    <span className="small">{es.history.tripRow(es.vehicle.km(t.distance_km), formatDuration(t.duration_s))}</span>
                    <span className="small muted">
                      {t.start.address ?? es.vehicle.noAddress} → {t.end.address ?? es.vehicle.noAddress}
                    </span>
                    <span className="small muted">
                      {es.history.maxSpeed}: {es.vehicle.kmh(t.max_speed_kmh)} · {es.history.avgSpeed}: {es.vehicle.kmh(t.avg_speed_kmh)}
                    </span>
                  </button>
                </li>
              ))}
            </ul>
          </>
        )}
        {stops.data && stops.data.length > 0 && (
          <>
            <h3>{es.history.stops}</h3>
            <ul className="plain-list">
              {stops.data.map((s) => (
                <li key={s.start_time}>
                  <button type="button" className="list-btn" onClick={() => seek(s.start_time)}>
                    <strong>
                      {formatLaPaz(s.start_time)} · {formatDuration(s.duration_s)}
                    </strong>
                    <span className="small">{s.address ?? es.vehicle.noAddress}</span>
                    <span className="small muted">{s.engine_on ? es.history.engineOnStop : es.history.engineOffStop}</span>
                  </button>
                </li>
              ))}
            </ul>
          </>
        )}
      </aside>
      <div className="map" ref={container} />
    </div>
  );
}
