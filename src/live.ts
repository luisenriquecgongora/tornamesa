// Types and pure helpers for the DJ screen (src-tauri/src/live.rs), so they can be tested.
import type { PlaylistKind } from "./scan";

export interface Card { id: string; name: string; channels: number | null }
export interface Song { path: string; title: string; artist: string; bpm: number | null; key: string | null }
export interface SongList { name: string; kind: PlaylistKind; songs: number[] }
export interface Library { songs: Song[]; lists: SongList[] }
export interface HotCue { index: number; seconds: number; color: [number, number, number]; name: string }
/** [seconds, beats per minute] */
export type Mark = [number, number];
export interface Loaded { path: string; seconds: number; cues: HotCue[]; marks: Mark[]; wave: string }
export interface DeckNow {
  seconds: number; tempo: number; cue: number; looping: [number, number] | null; level: number;
  playing: boolean; synced: boolean; stems: number; stemsHere: boolean;
}
export interface Now { decks: DeckNow[]; master: number; late: number; lost: boolean; stemError: string | null }
export const STEMS = ["vocals", "drums", "bass", "other"] as const;
export type StemName = (typeof STEMS)[number];

export type DeckAction =
  | { do: "play" | "pause" | "cueDown" | "cueUp" | "eject" | "loopOff" }
  | { do: "keyLock" | "quantize" | "sync" | "headphones"; value: boolean }
  | { do: "scratch"; value: number | null }
  | {
      do: "seek" | "hotCue" | "skipBeats" | "tempo" | "bend" | "loopBeats" | "loopScale" | "trim" | "fader"
        | "low" | "mid" | "high" | "filter" | "side" | StemName;
      value: number;
    };
export type MixerAction = { do: "crossfader" | "master" | "phonesVolume" | "phonesMix"; value: number };

/** 83.4 seconds is "1:23". */
export function clock(seconds: number): string {
  const s = Math.max(0, Math.floor(seconds));
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

function markAt(marks: Mark[], seconds: number): Mark | undefined {
  let found = marks[0];
  for (const m of marks) if (m[0] <= seconds) found = m;
  return found;
}

/** The song's own tempo at a point; null when the beat is not known. */
export function bpmAt(marks: Mark[], seconds: number): number | null {
  return markAt(marks, seconds)?.[1] ?? null;
}

/** Beats between two times. `bar` marks every fourth beat after a tempo mark. */
export function beatsBetween(marks: Mark[], from: number, to: number): { at: number; bar: boolean }[] {
  const out: { at: number; bar: boolean }[] = [];
  marks.forEach(([start, bpm], i) => {
    const step = 60 / bpm;
    const end = Math.min(to, (marks[i + 1]?.[0] ?? Infinity) - step / 2);
    // Beats also run backwards from the first mark to the start of the song.
    const first = i === 0 ? Math.max(from, 0) : Math.max(from, start);
    if (!(step > 0.05)) return;
    for (let n = Math.ceil((first - start) / step - 1e-6); start + n * step <= end; n++) {
      out.push({ at: start + n * step, bar: n % 4 === 0 });
    }
  });
  return out;
}

const NOTES: Record<string, number> = { c: 0, d: 2, e: 4, f: 5, g: 7, a: 9, b: 11 };

/** A key as its number on the wheel DJs use ("Am" is 8A, "C" is 8B); other text stays as it is. */
export function wheel(key: string | null): string {
  if (!key) return "";
  const k = key.trim();
  const code = /^0?(1[0-2]|[1-9])([ab])$/i.exec(k);
  if (code) return `${code[1]}${code[2].toUpperCase()}`;
  const m = /^([a-g])([#♯b♭]?)\s*(m|min|minor|maj|major)?$/i.exec(k);
  if (!m) return k;
  const minor = m[3] === "m" || /^min/i.test(m[3] ?? "");
  const shift = m[2] === "" ? 0 : m[2] === "#" || m[2] === "♯" ? 1 : -1;
  const major = (NOTES[m[1].toLowerCase()] + shift + (minor ? 3 : 0) + 12) % 12;
  return `${((major * 7 + 7) % 12) + 1}${minor ? "A" : "B"}`;
}

/** Whether two keys mix well: the same, one step round the wheel, or its other ring. */
export function mixesWith(a: string | null, b: string | null): boolean {
  const [x, y] = [a, b].map((k) => /^(\d+)([AB])$/.exec(wheel(k)));
  if (!x || !y) return false;
  const apart = Math.abs(Number(x[1]) - Number(y[1]));
  const steps = Math.min(apart, 12 - apart);
  return x[2] === y[2] ? steps <= 1 : steps === 0;
}

export type SortBy = "title" | "artist" | "bpm" | "key";

/** Songs of a list that contain every word of the search, sorted. Songs without a value go last. */
export function pick(songs: Song[], from: number[] | null, search: string, by: SortBy, down: boolean): Song[] {
  const words = search.toLowerCase().split(/\s+/).filter(Boolean);
  const list = (from ?? songs.map((_, i) => i)).map((i) => songs[i]).filter((s) => {
    const text = `${s.title} ${s.artist}`.toLowerCase();
    return words.every((w) => text.includes(w));
  });
  const value = (s: Song): string | number =>
    by === "bpm" ? s.bpm ?? 0 : by === "key" ? wheel(s.key).padStart(3, "0") : s[by].toLowerCase();
  const none = (s: Song) => (by === "bpm" ? !s.bpm : !s[by]);
  return list.sort((a, b) => {
    if (none(a) !== none(b)) return none(a) ? 1 : -1;
    const [x, y] = [value(a), value(b)];
    return (x < y ? -1 : x > y ? 1 : 0) * (down ? -1 : 1);
  });
}

/** Where a song is now, from the last report and the time since: smooth between reports. */
export function guess(d: DeckNow, sinceMs: number): number {
  const at = d.playing ? d.seconds + (Math.min(sinceMs, 250) / 1000) * d.tempo : d.seconds;
  return d.looping && at >= d.looping[1] && d.seconds < d.looping[1] ? at - (d.looping[1] - d.looping[0]) : at;
}

export function percent(tempo: number): string {
  const p = (tempo - 1) * 100;
  return `${p >= 0 ? "+" : "−"}${Math.abs(p).toFixed(1)}%`;
}
