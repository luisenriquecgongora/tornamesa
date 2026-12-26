import { useRef } from "react";

interface Props { label: string; value: number; min?: number; max?: number; home?: number; colour?: string; onChange: (v: number) => void }

const TURN = 135;
const point = (deg: number, r: number) => [20 + r * Math.sin((deg * Math.PI) / 180), 20 - r * Math.cos((deg * Math.PI) / 180)];
function arc(from: number, to: number) {
  const [a, b] = from < to ? [from, to] : [to, from];
  const [[x1, y1], [x2, y2]] = [point(a, 16.5), point(b, 16.5)];
  return `M${x1} ${y1}A16.5 16.5 0 ${b - a > 180 ? 1 : 0} 1 ${x2} ${y2}`;
}

/** A mixer knob: drag up or down, use the wheel or arrow keys, double-click for the middle. */
export function Knob({ label, value, min = -1, max = 1, home = 0, colour = "var(--accent)", onChange }: Props) {
  const grab = useRef<{ y: number; from: number } | null>(null);
  const set = (v: number) => onChange(Math.round(Math.min(max, Math.max(min, v)) * 100) / 100);
  const angle = (v: number) => ((v - min) / (max - min)) * 2 * TURN - TURN;
  const [x, y] = point(angle(value), 11);
  const step = (max - min) / 50;
  return (
    <div className="knob">
      <svg viewBox="0 0 40 40" role="slider" tabIndex={0} aria-label={label} aria-valuemin={min} aria-valuemax={max} aria-valuenow={value}
        onPointerDown={(e) => { e.currentTarget.setPointerCapture(e.pointerId); grab.current = { y: e.clientY, from: value }; }}
        onPointerMove={(e) => {
          if (!grab.current) return;
          // Easy to find the middle again: it holds a little.
          const v = grab.current.from + ((grab.current.y - e.clientY) / (e.shiftKey ? 600 : 150)) * (max - min);
          set(Math.abs(v - home) < step ? home : v);
        }}
        onPointerUp={() => { grab.current = null; }} onPointerCancel={() => { grab.current = null; }}
        onDoubleClick={() => onChange(home)}
        onWheel={(e) => set(value - Math.sign(e.deltaY) * step)}
        onKeyDown={(e) => {
          const by = { ArrowUp: step, ArrowRight: step, ArrowDown: -step, ArrowLeft: -step }[e.key];
          if (by) { e.preventDefault(); set(value + by); } else if (e.key === "Home") onChange(home);
        }}>
        <path d={arc(-TURN, TURN)} className="knob-track" />
        {value !== home && <path d={arc(angle(home), angle(value))} className="knob-set" style={{ stroke: colour }} />}
        <circle cx="20" cy="20" r="12.5" className="knob-cap" />
        <line x1="20" y1="20" x2={x} y2={y} className="knob-line" />
      </svg>
      <span aria-hidden>{label}</span>
    </div>
  );
}
