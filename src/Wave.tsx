import { useEffect, useRef, type MutableRefObject, type PointerEvent } from "react";
import { beatsBetween, guess, type DeckAction, type DeckNow, type Loaded, type Mark } from "./live";

/** The newest report about a deck and when it came; drawing reads it 60 times a second. */
export interface Live { now: DeckNow; at: number }

/** Slices per second in the wave data. */
const RATE = 150;
/** Seconds of music across the close-up. */
const SPAN = 8;
/** Bass, mids and highs, as rekordbox and its players show them. */
const BANDS = ["#1F6BFF", "#F2A03D", "#F4F7FA"];

export function waveBytes(wave: string): Uint8Array {
  return Uint8Array.from(atob(wave), (c) => c.charCodeAt(0));
}

/** Matches the drawing to the size on screen, sharp on every display. */
function fit(c: HTMLCanvasElement): CanvasRenderingContext2D | null {
  const [w, h] = [Math.round(c.clientWidth * devicePixelRatio), Math.round(c.clientHeight * devicePixelRatio)];
  if (c.width !== w || c.height !== h) [c.width, c.height] = [w, h];
  return c.getContext("2d");
}

function columns(g: CanvasRenderingContext2D, bytes: Uint8Array, from: number, perPixel: number, dim: (x: number) => boolean) {
  const { width, height } = g.canvas;
  for (let x = 0; x < width; x++) {
    const a = Math.floor(from + x * perPixel);
    const b = Math.max(a + 1, Math.floor(from + (x + 1) * perPixel));
    const top = [0, 0, 0];
    for (let i = Math.max(a, 0); i < b && i * 3 + 2 < bytes.length; i++) for (let k = 0; k < 3; k++) top[k] = Math.max(top[k], bytes[i * 3 + k]);
    g.globalAlpha = dim(x) ? 0.35 : 1;
    // Bass is drawn first and tallest, so the kick stays visible behind the voice.
    [1, 0.7, 0.42].forEach((share, k) => {
      const h = (top[k] / 255) * height * share;
      g.fillStyle = BANDS[k];
      if (h > 0) g.fillRect(x, (height - h) / 2, 1, h);
    });
  }
  g.globalAlpha = 1;
}

interface Props { song: Loaded | null; bytes: Uint8Array | null; marks: Mark[]; live: MutableRefObject<Live | null>; tell: (a: DeckAction) => void }

/** The music around the playhead. Dragging it scratches. */
export function CloseUp({ song, bytes, marks, live, tell }: Props) {
  const ref = useRef<HTMLCanvasElement>(null);
  const hand = useRef<{ x: number; t: number; still: number } | null>(null);

  useEffect(() => {
    let frame = 0;
    const draw = () => {
      frame = requestAnimationFrame(draw);
      const c = ref.current;
      const g = c && fit(c);
      if (!c || !g) return;
      g.clearRect(0, 0, c.width, c.height);
      if (!song || !bytes || !live.current) return;
      const at = guess(live.current.now, performance.now() - live.current.at);
      // A faster song shows more music, so the beats of two synced songs line up.
      const span = SPAN * live.current.now.tempo;
      const perSecond = c.width / span;
      const from = at - span / 2;
      const x = (s: number) => (s - from) * perSecond;
      const loop = live.current.now.looping;
      if (loop) {
        g.fillStyle = "rgba(30,155,255,.28)";
        g.fillRect(x(loop[0]), 0, (loop[1] - loop[0]) * perSecond, c.height);
      }
      columns(g, bytes, from * RATE, RATE / perSecond, () => false);
      for (const b of beatsBetween(marks, from, from + span)) {
        const px = devicePixelRatio;
        g.fillStyle = b.bar ? "rgba(255,59,59,.5)" : "rgba(255,255,255,.22)";
        g.fillRect(x(b.at) - px / 2, 0, px, c.height);
        g.fillStyle = b.bar ? "#FF3B3B" : "#E6E8EA";
        for (const y of [0, c.height - 6 * px]) g.fillRect(x(b.at) - px, y, 2 * px, 6 * px);
      }
      for (const cue of song.cues) {
        g.fillStyle = `rgb(${cue.color.join()})`;
        g.fillRect(x(cue.seconds) - devicePixelRatio, 0, 2 * devicePixelRatio, c.height);
        g.fillRect(x(cue.seconds), 0, 14 * devicePixelRatio, 13 * devicePixelRatio);
        g.fillStyle = "#000";
        g.font = `700 ${10 * devicePixelRatio}px "Segoe UI", sans-serif`;
        g.fillText(String(cue.index + 1), x(cue.seconds) + 4 * devicePixelRatio, 10 * devicePixelRatio);
      }
      g.fillStyle = "#FFF";
      g.fillRect(c.width / 2 - devicePixelRatio, 0, 2 * devicePixelRatio, c.height);
    };
    draw();
    return () => cancelAnimationFrame(frame);
  }, [song, bytes, marks, live]);

  const down = (e: PointerEvent<HTMLCanvasElement>) => {
    if (!song) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    hand.current = { x: e.clientX, t: e.timeStamp, still: 0 };
    tell({ do: "scratch", value: 0 });
  };
  const move = (e: PointerEvent<HTMLCanvasElement>) => {
    const h = hand.current;
    if (!h || e.timeStamp - h.t < 8) return;
    const seconds = ((h.x - e.clientX) / e.currentTarget.clientWidth) * SPAN * (live.current?.now.tempo ?? 1);
    tell({ do: "scratch", value: seconds / ((e.timeStamp - h.t) / 1000) });
    clearTimeout(h.still);
    // No movement for a moment means the hand holds the record.
    hand.current = { x: e.clientX, t: e.timeStamp, still: window.setTimeout(() => hand.current && tell({ do: "scratch", value: 0 }), 40) };
  };
  const up = () => {
    if (!hand.current) return;
    clearTimeout(hand.current.still);
    hand.current = null;
    tell({ do: "scratch", value: null });
  };
  return <canvas ref={ref} className="closeup" onPointerDown={down} onPointerMove={move} onPointerUp={up} onPointerCancel={up} />;
}

/** The whole song. Clicking it goes there. */
export function Overview({ song, bytes, live, tell }: Omit<Props, "marks">) {
  const ref = useRef<HTMLCanvasElement>(null);
  useEffect(() => {
    const draw = () => {
      const c = ref.current;
      const g = c && fit(c);
      if (!c || !g) return;
      g.clearRect(0, 0, c.width, c.height);
      if (!song || !bytes) return;
      const at = live.current ? guess(live.current.now, performance.now() - live.current.at) : 0;
      const x = (s: number) => (s / song.seconds) * c.width;
      columns(g, bytes, 0, bytes.length / 3 / c.width, (px) => px < x(at));
      for (const cue of song.cues) {
        g.fillStyle = `rgb(${cue.color.join()})`;
        g.fillRect(x(cue.seconds) - 1, 0, 2 * devicePixelRatio, c.height);
      }
      g.fillStyle = "#F8FAFC";
      g.fillRect(x(at) - 1, 0, 2 * devicePixelRatio, c.height);
    };
    draw();
    const timer = setInterval(draw, 100);
    return () => clearInterval(timer);
  }, [song, bytes, live]);
  return (
    <canvas ref={ref} className="overview" title="Click to go there"
      onClick={(e) => song && tell({ do: "seek", value: ((e.clientX - e.currentTarget.getBoundingClientRect().left) / e.currentTarget.clientWidth) * song.seconds })} />
  );
}
