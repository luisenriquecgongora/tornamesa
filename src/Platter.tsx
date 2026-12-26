import { useEffect, useRef, type MutableRefObject, type PointerEvent } from "react";
import { bpmAt, clock, guess, handSpeed, percent, turned, type DeckAction, type DeckNow, type Loaded, type Mark } from "./live";
import type { Live } from "./Wave";

interface Props { song: Loaded | null; marks: Mark[] | null; now: DeckNow; live: MutableRefObject<Live | null>; tell: (a: DeckAction) => void }

const R = 94;
const AROUND = 2 * Math.PI * R;

/** The round platter: turns with the song, shows its tempo and time, and can be scratched. */
export function Platter({ song, marks, now, live, tell }: Props) {
  const needle = useRef<SVGGElement>(null);
  const ring = useRef<SVGCircleElement>(null);
  const hand = useRef<{ angle: number; t: number; still: number } | null>(null);
  const bpm = marks ? bpmAt(marks, now.seconds) : null;

  useEffect(() => {
    let frame = 0;
    const draw = () => {
      frame = requestAnimationFrame(draw);
      const l = live.current;
      const at = l && song ? guess(l.now, performance.now() - l.at) : 0;
      needle.current?.setAttribute("transform", `rotate(${turned(at)} 100 100)`);
      ring.current?.setAttribute("stroke-dashoffset", String(AROUND * (1 - (song ? Math.min(1, at / song.seconds) : 0))));
    };
    draw();
    return () => cancelAnimationFrame(frame);
  }, [song, live]);

  const angle = (e: PointerEvent<SVGSVGElement>) => {
    const b = e.currentTarget.getBoundingClientRect();
    return (Math.atan2(e.clientY - b.top - b.height / 2, e.clientX - b.left - b.width / 2) * 180) / Math.PI;
  };
  const up = () => {
    if (!hand.current) return;
    clearTimeout(hand.current.still);
    hand.current = null;
    tell({ do: "scratch", value: null });
  };
  return (
    <svg className="platter" viewBox="0 0 200 200" aria-label={song ? `${bpm ? (bpm * now.tempo).toFixed(1) : "No"} beats per minute, ${clock(now.seconds)} of ${clock(song.seconds)}` : "Empty platter"} role="img"
      onPointerDown={(e) => {
        if (!song) return;
        e.currentTarget.setPointerCapture(e.pointerId);
        hand.current = { angle: angle(e), t: e.timeStamp, still: 0 };
        tell({ do: "scratch", value: 0 });
      }}
      onPointerMove={(e) => {
        const h = hand.current;
        if (!h || e.timeStamp - h.t < 8) return;
        const a = angle(e);
        clearTimeout(h.still);
        tell({ do: "scratch", value: handSpeed(a - h.angle, e.timeStamp - h.t) });
        // No movement for a moment means the hand holds the record.
        hand.current = { angle: a, t: e.timeStamp, still: window.setTimeout(() => hand.current && tell({ do: "scratch", value: 0 }), 40) };
      }}
      onPointerUp={up} onPointerCancel={up}>
      <circle cx="100" cy="100" r="98" className="platter-edge" />
      <circle cx="100" cy="100" r={R} className="platter-track" />
      <circle ref={ring} cx="100" cy="100" r={R} className="platter-done" strokeDasharray={AROUND} strokeDashoffset={AROUND} transform="rotate(-90 100 100)" />
      <circle cx="100" cy="100" r="88" className="platter-disc" />
      {[80, 74, 68].map((r) => <circle key={r} cx="100" cy="100" r={r} className="platter-groove" />)}
      <g ref={needle}><rect x="98" y="13" width="4" height="26" className={`platter-needle ${now.playing ? "on" : ""}`} /></g>
      <circle cx="100" cy="100" r="60" className="platter-middle" />
      <text x="100" y="78" className="t-small">{song && marks === null ? "FINDING BEAT" : "BPM"}</text>
      <text x="100" y="106" className="t-bpm">{bpm ? (bpm * now.tempo).toFixed(1) : "–"}</text>
      <text x="100" y="124" className="t-tempo">{percent(now.tempo)}</text>
      <text x="100" y="143" className="t-time">{clock(now.seconds)}</text>
    </svg>
  );
}
