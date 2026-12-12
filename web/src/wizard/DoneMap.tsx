// Small map with the vehicle's first position (step ¡Listo!).
import * as maplibregl from 'maplibre-gl';
import { useEffect, useRef } from 'react';
import { useMap } from '../map/useMap';

export function DoneMap({ lat, lon }: { lat: number; lon: number }) {
  const container = useRef<HTMLDivElement>(null);
  const map = useMap(container, { zoom: 15, center: [lon, lat] });
  useEffect(() => {
    if (!map) return;
    const marker = new maplibregl.Marker({ color: '#16a34a' }).setLngLat([lon, lat]).addTo(map);
    map.jumpTo({ center: [lon, lat] });
    return () => {
      marker.remove();
    };
  }, [map, lat, lon]);
  return <div className="done-map" ref={container} />;
}
