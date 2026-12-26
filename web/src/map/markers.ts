// HTML markers with a heading arrow for vehicles (F01).
import type { Device } from '../api/types';
import { vehicleState } from '../lib/vehicle';

const ARROW =
  '<svg viewBox="0 0 24 24" width="26" height="26" aria-hidden="true"><path d="M12 2 L20 21 L12 16.5 L4 21 Z" stroke="#fff" stroke-width="1.5" stroke-linejoin="round"/></svg>';

export function createVehicleMarkerEl(d: Device, onClick: () => void): HTMLElement {
  const el = document.createElement('button');
  el.type = 'button';
  el.className = 'vmarker';
  el.innerHTML = `<span class="vmarker-arrow">${ARROW}</span><span class="vmarker-label"></span>`;
  el.addEventListener('click', (ev) => {
    ev.stopPropagation();
    onClick();
  });
  updateVehicleMarkerEl(el, d);
  return el;
}

export function updateVehicleMarkerEl(el: HTMLElement, d: Device): void {
  const state = vehicleState(d);
  el.dataset.state = state;
  el.dataset.source = d.last_position?.source ?? 'gps';
  el.title = `${d.name} ${d.plate}`;
  el.setAttribute('aria-label', el.title);
  const arrow = el.querySelector<HTMLElement>('.vmarker-arrow');
  if (arrow) arrow.style.transform = `rotate(${d.last_position?.course ?? 0}deg)`;
  const label = el.querySelector<HTMLElement>('.vmarker-label');
  if (label) label.textContent = d.name;
}

/** Points the arrow to `deg` (the live map draws the playback heading, not the newest course). */
export function setVehicleMarkerHeading(el: HTMLElement, deg: number): void {
  const arrow = el.querySelector<HTMLElement>('.vmarker-arrow');
  if (arrow) arrow.style.transform = `rotate(${deg}deg)`;
}

/** Shows or clears the short waiting-for-signal notice under the marker label. */
export function setVehicleMarkerWaiting(el: HTMLElement, text: string | null): void {
  let wait = el.querySelector<HTMLElement>('.vmarker-wait');
  if (!text) {
    wait?.remove();
    delete el.dataset.waiting;
    return;
  }
  if (!wait) {
    wait = document.createElement('span');
    wait.className = 'vmarker-wait';
    el.appendChild(wait);
  }
  wait.textContent = text;
  el.dataset.waiting = 'true';
}
