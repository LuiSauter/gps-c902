// A simple drawing of the label on the GPS, with the IMEI line highlighted.
import { w } from './strings';

export function ImeiLabel() {
  return (
    <svg className="imei-label" viewBox="0 0 240 110" role="img" aria-label={w.gps.labelAlt}>
      <rect x="1" y="1" width="238" height="108" rx="8" fill="#fff" stroke="#94a3b8" strokeWidth="2" />
      <rect x="14" y="14" width="70" height="8" rx="2" fill="#cbd5e1" />
      <rect x="14" y="28" width="110" height="6" rx="2" fill="#e2e8f0" />
      <rect x="8" y="44" width="224" height="26" rx="5" fill="#fef08a" stroke="#ca8a04" strokeWidth="2" />
      <text x="16" y="62" fontSize="13" fontWeight="700" fill="#713f12" fontFamily="monospace">
        IMEI: 86xxxxxxxxxxxxx
      </text>
      <g fill="#334155">
        {Array.from({ length: 30 }, (_, i) => (
          <rect key={i} x={14 + i * 7} y="80" width={i % 3 === 0 ? 3 : 1.5} height="20" />
        ))}
      </g>
    </svg>
  );
}
