// Geofences (F20): list + map editor. Polygon by clicking vertices, circle by center + radius;
// name, color, device assignment; CRUD (operators).
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import type { MapMouseEvent } from 'maplibre-gl';
import { useEffect, useRef, useState } from 'react';
import { api } from '../api/client';
import { keys } from '../api/keys';
import type { Geofence, GeofenceInput, LonLat } from '../api/types';
import { useAuth } from '../auth/auth';
import { ErrorBox, Field, Loading } from '../components/ui';
import { es } from '../i18n/es';
import { CIRCLE_RADIUS, circleToPolygon, closeRing, openRing, validateCircle, validatePolygon, type LatLon } from '../lib/geo';
import { deviceLabel } from '../lib/vehicle';
import { boundsOf, setGeoJson, useMap } from '../map/useMap';

interface Draft {
  id: number | null;
  name: string;
  color: string;
  kind: 'polygon' | 'circle';
  points: LonLat[];
  center: LatLon | null;
  radius: string;
  device_ids: number[];
}

const emptyDraft = (): Draft => ({
  id: null,
  name: '',
  color: '#3b82f6',
  kind: 'polygon',
  points: [],
  center: null,
  radius: '300',
  device_ids: [],
});

function draftFrom(g: Geofence): Draft {
  return {
    id: g.id,
    name: g.name,
    color: g.color,
    kind: g.kind,
    points: g.kind === 'polygon' ? openRing(g.coordinates) : [],
    center: g.center,
    radius: String(g.radius_m ?? 300),
    device_ids: [...g.device_ids],
  };
}

export function validateDraft(d: Draft): string | null {
  if (!d.name.trim()) return es.geofences.errors.name;
  if (!/^#[0-9a-fA-F]{6}$/.test(d.color)) return es.geofences.errors.color;
  return d.kind === 'polygon' ? validatePolygon(d.points) : validateCircle(d.center, Number(d.radius));
}

function toInput(d: Draft): GeofenceInput {
  return d.kind === 'polygon'
    ? { name: d.name.trim(), kind: 'polygon', coordinates: closeRing(d.points), center: null, radius_m: null, color: d.color, device_ids: d.device_ids }
    : { name: d.name.trim(), kind: 'circle', coordinates: [], center: d.center, radius_m: Number(d.radius), color: d.color, device_ids: d.device_ids };
}

function ringOf(g: { kind: string; coordinates: LonLat[]; center: LatLon | null; radius_m: number | null }): LonLat[] | null {
  if (g.kind === 'circle' && g.center && g.radius_m) return circleToPolygon(g.center, g.radius_m);
  if (g.kind === 'polygon' && g.coordinates.length >= 3) return closeRing(g.coordinates);
  return null;
}

export function GeofencesPage() {
  const { isOperator } = useAuth();
  const qc = useQueryClient();
  const geofences = useQuery({ queryKey: keys.geofences, queryFn: api.geofences });
  const devices = useQuery({ queryKey: keys.devices, queryFn: api.devices });
  const [draft, setDraft] = useState<Draft | null>(null);
  const [error, setError] = useState<string | null>(null);
  const container = useRef<HTMLDivElement>(null);
  const map = useMap(container);
  const fitted = useRef(false);
  const draftRef = useRef(draft);
  draftRef.current = draft;

  const done = () => {
    void qc.invalidateQueries({ queryKey: keys.geofences });
    setDraft(null);
    setError(null);
  };
  const save = useMutation({
    mutationFn: (d: Draft) => (d.id === null ? api.createGeofence(toInput(d)) : api.updateGeofence(d.id, toInput(d))),
    onSuccess: done,
  });
  const remove = useMutation({ mutationFn: api.deleteGeofence, onSuccess: done });

  // saved geofences layer
  useEffect(() => {
    if (!map || !geofences.data) return;
    const features: GeoJSON.Feature[] = geofences.data
      .filter((g) => g.id !== draft?.id)
      .flatMap((g) => {
        const ring = ringOf(g);
        return ring ? [{ type: 'Feature' as const, properties: { color: g.color, name: g.name }, geometry: { type: 'Polygon' as const, coordinates: [ring] } }] : [];
      });
    setGeoJson(map, 'geofences', { type: 'FeatureCollection', features });
    if (!map.getLayer('geofences-fill')) {
      map.addLayer({ id: 'geofences-fill', type: 'fill', source: 'geofences', paint: { 'fill-color': ['get', 'color'], 'fill-opacity': 0.2 } });
      map.addLayer({ id: 'geofences-line', type: 'line', source: 'geofences', paint: { 'line-color': ['get', 'color'], 'line-width': 2 } });
      map.addLayer({
        id: 'geofences-label',
        type: 'symbol',
        source: 'geofences',
        layout: { 'text-field': ['get', 'name'], 'text-size': 12 },
        paint: { 'text-color': '#111827', 'text-halo-color': '#fff', 'text-halo-width': 1.5 },
      });
    }
    if (!fitted.current) {
      const pts = features.flatMap((f) => (f.geometry as GeoJSON.Polygon).coordinates[0]!.map(([lon, lat]) => ({ lon: lon!, lat: lat! })));
      const b = boundsOf(pts);
      if (b) map.fitBounds(b, { padding: 60, maxZoom: 15, duration: 0 });
      fitted.current = true;
    }
  }, [map, geofences.data, draft?.id]);

  // draft layer
  useEffect(() => {
    if (!map) return;
    const features: GeoJSON.Feature[] = [];
    if (draft) {
      const ring =
        draft.kind === 'circle'
          ? draft.center && Number(draft.radius) > 0
            ? circleToPolygon(draft.center, Number(draft.radius))
            : null
          : draft.points.length >= 3
            ? closeRing(draft.points)
            : null;
      if (ring) features.push({ type: 'Feature', properties: {}, geometry: { type: 'Polygon', coordinates: [ring] } });
      if (draft.kind === 'polygon' && draft.points.length >= 2 && draft.points.length < 3) {
        features.push({ type: 'Feature', properties: {}, geometry: { type: 'LineString', coordinates: draft.points } });
      }
      const verts = draft.kind === 'polygon' ? draft.points : draft.center ? [[draft.center.lon, draft.center.lat] as LonLat] : [];
      for (const v of verts) features.push({ type: 'Feature', properties: { vertex: true }, geometry: { type: 'Point', coordinates: v } });
    }
    setGeoJson(map, 'draft', { type: 'FeatureCollection', features });
    if (!map.getLayer('draft-fill')) {
      map.addLayer({ id: 'draft-fill', type: 'fill', source: 'draft', filter: ['==', ['geometry-type'], 'Polygon'], paint: { 'fill-color': '#f43f5e', 'fill-opacity': 0.25 } });
      map.addLayer({ id: 'draft-line', type: 'line', source: 'draft', filter: ['!=', ['geometry-type'], 'Point'], paint: { 'line-color': '#e11d48', 'line-width': 2, 'line-dasharray': [2, 1] } });
      map.addLayer({
        id: 'draft-vertex',
        type: 'circle',
        source: 'draft',
        filter: ['==', ['geometry-type'], 'Point'],
        paint: { 'circle-radius': 5, 'circle-color': '#fff', 'circle-stroke-color': '#e11d48', 'circle-stroke-width': 2 },
      });
    }
  }, [map, draft]);

  // map clicks edit the draft
  useEffect(() => {
    if (!map) return;
    const onClick = (ev: MapMouseEvent) => {
      const d = draftRef.current;
      if (!d) return;
      const p: LonLat = [Number(ev.lngLat.lng.toFixed(6)), Number(ev.lngLat.lat.toFixed(6))];
      setDraft(d.kind === 'polygon' ? { ...d, points: [...d.points, p] } : { ...d, center: { lon: p[0], lat: p[1] } });
    };
    map.on('click', onClick);
    return () => {
      map.off('click', onClick);
    };
  }, [map]);

  const submit = () => {
    if (!draft) return;
    const err = validateDraft(draft);
    setError(err);
    if (!err) save.mutate(draft);
  };

  return (
    <div className="split">
      <aside className="side-panel">
        <div className="page-head">
          <h2>{es.geofences.title}</h2>
          {isOperator && !draft && (
            <button type="button" className="btn-primary" onClick={() => setDraft(emptyDraft())}>
              {es.geofences.new}
            </button>
          )}
        </div>
        {geofences.isPending && <Loading />}
        <ErrorBox error={geofences.error ?? remove.error} />
        {draft && (
          <form
            className="stack card"
            noValidate
            onSubmit={(ev) => {
              ev.preventDefault();
              submit();
            }}
          >
            <Field label={es.geofences.name}>
              {(id) => <input id={id} value={draft.name} onChange={(ev) => setDraft({ ...draft, name: ev.target.value })} />}
            </Field>
            <div className="row">
              <Field label={es.geofences.color}>
                {(id) => <input id={id} type="color" value={draft.color} onChange={(ev) => setDraft({ ...draft, color: ev.target.value })} />}
              </Field>
              <Field label={es.geofences.kind}>
                {(id) => (
                  <select id={id} value={draft.kind} onChange={(ev) => setDraft({ ...draft, kind: ev.target.value as Draft['kind'] })}>
                    <option value="polygon">{es.geofences.polygon}</option>
                    <option value="circle">{es.geofences.circle}</option>
                  </select>
                )}
              </Field>
            </div>
            {draft.kind === 'polygon' ? (
              <>
                <p className="field-hint">{es.geofences.drawPolygon}</p>
                <div className="row">
                  <span className="small">{es.geofences.points(draft.points.length)}</span>
                  <button type="button" className="btn-small" disabled={!draft.points.length} onClick={() => setDraft({ ...draft, points: draft.points.slice(0, -1) })}>
                    {es.geofences.undoPoint}
                  </button>
                  <button type="button" className="btn-small" onClick={() => setDraft({ ...draft, points: [] })}>
                    {es.geofences.clearShape}
                  </button>
                </div>
              </>
            ) : (
              <>
                <p className="field-hint">{es.geofences.drawCircle}</p>
                <Field label={es.geofences.radius}>
                  {(id) => (
                    <input id={id} type="number" min={CIRCLE_RADIUS.min} max={CIRCLE_RADIUS.max} value={draft.radius} onChange={(ev) => setDraft({ ...draft, radius: ev.target.value })} />
                  )}
                </Field>
                {draft.center && (
                  <span className="small muted">
                    {draft.center.lat.toFixed(5)}, {draft.center.lon.toFixed(5)}
                  </span>
                )}
              </>
            )}
            <fieldset>
              <legend>{es.geofences.devices}</legend>
              <p className="field-hint">{es.geofences.devicesAllHint}</p>
              <div className="check-list">
                {devices.data?.map((d) => (
                  <label key={d.id} className="check">
                    <input
                      type="checkbox"
                      checked={draft.device_ids.includes(d.id)}
                      onChange={(ev) =>
                        setDraft({
                          ...draft,
                          device_ids: ev.target.checked ? [...draft.device_ids, d.id] : draft.device_ids.filter((x) => x !== d.id),
                        })
                      }
                    />
                    {deviceLabel(d)}
                  </label>
                ))}
              </div>
            </fieldset>
            {error && (
              <div className="error-box" role="alert">
                {error}
              </div>
            )}
            <ErrorBox error={save.error} />
            <div className="row-end">
              <button type="button" onClick={() => (setDraft(null), setError(null))}>
                {es.app.cancel}
              </button>
              <button type="submit" className="btn-primary" disabled={save.isPending}>
                {es.app.save}
              </button>
            </div>
          </form>
        )}
        {geofences.data?.length === 0 && <p className="muted">{es.geofences.none}</p>}
        <ul className="plain-list">
          {geofences.data?.map((g) => (
            <li key={g.id} className="geofence-item">
              <span className="swatch" style={{ background: g.color }} />
              <button
                type="button"
                className="list-btn"
                onClick={() => {
                  const ring = ringOf(g);
                  const b = ring && boundsOf(ring.map(([lon, lat]) => ({ lon, lat })));
                  if (b) map?.fitBounds(b, { padding: 60, maxZoom: 16 });
                }}
              >
                <strong>{g.name}</strong>
                <span className="small muted">
                  {g.kind === 'circle' ? `${es.geofences.circle} · ${g.radius_m} m` : es.geofences.polygon} ·{' '}
                  {g.device_ids.length ? es.geofences.nDevices(g.device_ids.length) : es.geofences.allDevices}
                </span>
              </button>
              {isOperator && !draft && (
                <span className="btn-row">
                  <button type="button" className="btn-small" onClick={() => setDraft(draftFrom(g))}>
                    {es.app.edit}
                  </button>
                  <button
                    type="button"
                    className="btn-small btn-danger"
                    onClick={() => window.confirm(es.app.confirmDelete(g.name)) && remove.mutate(g.id)}
                  >
                    {es.app.delete}
                  </button>
                </span>
              )}
            </li>
          ))}
        </ul>
      </aside>
      {/* className must stay constant: MapLibre adds its own classes to this element */}
      <div className="map" data-drawing={draft ? 'true' : undefined} ref={container} />
    </div>
  );
}
