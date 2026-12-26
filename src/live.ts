// Types and pure helpers for the DJ screen (src-tauri/src/live.rs), so they can be tested.
import type { PlaylistKind } from "./scan";

export interface Card { id: string; name: string }
export interface Song { path: string; title: string; artist: string; bpm: number | null; key: string | null; length: number | null; genre?: string; year?: number | null; added?: number | null }
export interface SongList { name: string; kind: PlaylistKind; songs: number[] }
/** `root` is the folder it was read from. */
export interface Library { songs: Song[]; lists: SongList[]; root?: string }
export interface HotCue { index: number; seconds: number; color: [number, number, number]; name: string }
/** [seconds, beats per minute] */
export type Mark = [number, number];
export interface Loaded { path: string; seconds: number; cues: HotCue[]; marks: Mark[]; wave: string }
export interface DeckNow {
  seconds: number; tempo: number; cue: number; looping: [number, number] | null; level: number;
  playing: boolean; synced: boolean; stems: number; stemsHere: boolean;
}
/** Where a deck's knobs and switches stand, whoever moved them: the screen or a console. Knobs go from -1 to 1. */
export interface DeckDesk extends Record<"trim" | "high" | "mid" | "low" | "filter" | "fader" | "vocals" | "drums" | "bass" | "other" | "range", number> { keyLock: boolean; quantize: boolean; headphones: boolean }
export interface Desk { decks: DeckDesk[]; crossfader: number; master: number; phonesVolume: number; phonesMix: number; sampler: number }
/** `wait` is the seconds until the next change, when that is known. */
export interface AutoNow { left: number; wait: number | null; mixing: boolean; skipped: string[] }
export const PADS = 8;
export type PadAction = { do: "hit" | "stop" | "clear" } | { do: "loop"; value: boolean };
/** A sound on a pad. */
export interface PadSound { path: string; name: string; round: boolean }
export interface Now { pads: boolean[]; automix: AutoNow | null; desk: Desk; decks: DeckNow[]; master: number; late: number; lost: boolean; stemError: string | null }
export const STEMS = ["vocals", "drums", "bass", "other"] as const;
export type StemName = (typeof STEMS)[number];

export type DeckAction =
  | { do: "play" | "pause" | "cueDown" | "cueUp" | "eject" | "loopOff" }
  | { do: "keyLock" | "quantize" | "sync" | "headphones"; value: boolean }
  | { do: "scratch"; value: number | null }
  | {
      do: "seek" | "hotCue" | "skipBeats" | "tempo" | "bend" | "loopBeats" | "loopScale" | "range" | "trim" | "fader"
        | "low" | "mid" | "high" | "filter" | "side" | StemName;
      value: number;
    };
export type MixerAction = { do: "crossfader" | "master" | "phonesVolume" | "phonesMix" | "sampler"; value: number };

const DECK_START: DeckDesk = { trim: 0, high: 0, mid: 0, low: 0, filter: 0, fader: 1, vocals: 1, drums: 1, bass: 1, other: 1, range: 8, keyLock: true, quantize: true, headphones: false };
/** The same start as in src-tauri/src/live.rs, shown while the sound is off. */
export const DESK_START: Desk = { decks: [DECK_START, DECK_START, DECK_START, DECK_START], crossfader: 0, master: 0.8, phonesVolume: 0.8, phonesMix: 0, sampler: 0.8 };

/** The desk after an action, so a knob follows the mouse without waiting for the engine. */
export function moved(desk: Desk, a: DeckAction | MixerAction, deck?: number): Desk {
  if (!("value" in a)) return desk;
  if (deck === undefined) return a.do in desk ? { ...desk, [a.do]: a.value } : desk;
  return a.do in desk.decks[deck] ? { ...desk, decks: desk.decks.map((d, i) => (i === deck ? { ...d, [a.do]: a.value } : d)) } : desk;
}

export interface ConsoleNow { name: string; known: string[]; heard: number }
type Need = "button" | "slider" | "wheel";
export const HOW: Record<Need, string> = {
  button: "Press it once on the console.",
  slider: "Move it on the console from one end to the other. Finish at the top, right or plus end.",
  wheel: "Turn it exactly once around to the right.",
};
interface Job { id: string; label: string; need: Need; mixer?: boolean }
const b = (id: string, label: string): Job => ({ id, label, need: "button" });
const mix = (id: string, label: string, need: Need = "slider"): Job => ({ id, label, need, mixer: true });
/** What a console can be taught, in the order it is asked. src-tauri/src/console.rs has the same ids. */
export const DECK_JOBS: Job[] = [
  b("play", "Play"), b("cue", "Cue"), b("sync", "Sync"),
  b("jogTouch", "Touch the top of the jog wheel"), { id: "jog", label: "Turn the jog wheel, hand on top", need: "wheel" }, { id: "jogSide", label: "Turn the jog wheel by its side", need: "wheel" },
  { id: "tempo", label: "Tempo slider", need: "slider" }, b("load", "Load a song"),
  mix("fader", "Volume fader"), mix("trim", "Gain"), mix("high", "High"), mix("mid", "Mid"), mix("low", "Low"), mix("filter", "Filter"), mix("headphones", "Headphone cue", "button"),
  ...[1, 2, 3, 4, 5, 6, 7, 8].map((n) => b(`hotCue${n}`, `Hot cue ${n}`)),
  b("vocals", "Vocals on and off"), b("drums", "Drums on and off"), b("bass", "Bass on and off"), b("other", "Melody on and off"),
  ...[1, 2, 4, 8, 16].map((n) => b(`loop${n}`, `Loop ${n}`)), b("loopHalf", "Half the loop"), b("loopDouble", "Double the loop"), b("loopOff", "Exit the loop"),
  b("keyLock", "Key lock"), b("quantize", "Quantize"),
];
export const DESK_JOBS: Job[] = [
  { id: "browse", label: "Browse knob", need: "wheel" },
  mix("crossfader", "Crossfader"), mix("master", "Master volume"), mix("phonesVolume", "Headphone volume"), mix("phonesMix", "Headphone mix"),
  { id: "sampler", label: "Sampler volume", need: "slider" }, ...[1, 2, 3, 4, 5, 6, 7, 8].map((n) => b(`pad${n}`, `Sampler pad ${n}`)),
];

/** Every function in teaching order. A console that mixes by itself keeps its mixer to itself. */
export function jobsToTeach(ownMixer: boolean): (Job & { deck: number | null })[] {
  return [
    ...[0, 1].flatMap((deck) => DECK_JOBS.map((j) => ({ ...j, id: `${deck}.${j.id}`, deck }))),
    ...DESK_JOBS.map((j) => ({ ...j, deck: null })),
  ].filter((j) => !ownMixer || !j.mixer);
}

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

/** How badly a song follows another: percent of tempo change (half or double time is a jump too), plus a fine for a key that clashes. */
function clash(a: Song, b: Song): number {
  const tempo = a.bpm && b.bpm ? Math.min(...[0.5, 1, 2].map((t) => Math.abs((a.bpm! * t) / b.bpm! - 1) * 100 + (t === 1 ? 0 : 4))) : 15;
  return tempo + (mixesWith(a.key, b.key) ? 0 : 3) + (a.artist && a.artist === b.artist ? 2 : 0);
}

/** Orders songs for automix: each next one is the best match for the one before. */
export function mixOrder(songs: Song[], start: Song | null, most = 200): Song[] {
  const rest = songs.filter((s) => s.path !== start?.path);
  const out: Song[] = [];
  let last = start ?? rest.shift();
  if (!start && last) out.push(last);
  while (last && rest.length && out.length < most) {
    let best = 0;
    let low = Infinity;
    rest.forEach((s, i) => { const c = clash(last!, s); if (c < low) [best, low] = [i, c]; });
    [last] = rest.splice(best, 1);
    out.push(last);
  }
  return out;
}

export type SortBy = "title" | "artist" | "bpm" | "key" | "length";

/** Songs of a list that contain every word of the search, sorted. Songs without a value go last. */
export function pick(songs: Song[], from: number[] | null, search: string, by: SortBy, down: boolean): Song[] {
  const words = search.toLowerCase().split(/\s+/).filter(Boolean);
  const list = (from ?? songs.map((_, i) => i)).map((i) => songs[i]).filter((s) => {
    const text = `${s.title} ${s.artist}`.toLowerCase();
    return words.every((w) => text.includes(w));
  });
  const value = (s: Song): string | number =>
    by === "bpm" || by === "length" ? s[by] ?? 0 : by === "key" ? wheel(s.key).padStart(3, "0") : s[by].toLowerCase();
  const none = (s: Song) => !s[by];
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

const ROUND = 1.8;

/** How far a 33⅓ rpm record has turned, in degrees. */
export function turned(seconds: number): number {
  return ((((seconds / ROUND) % 1) + 1) % 1) * 360;
}

/** Speed of the record when a hand turns it by some degrees in some milliseconds. */
export function handSpeed(degrees: number, ms: number): number {
  const short = ((((degrees + 180) % 360) + 360) % 360) - 180;
  return (short / 360) * ROUND / (Math.max(ms, 1) / 1000);
}

/** The wheel position as a colour, the same one for keys that mix. */
export function keyColour(key: string | null): string | undefined {
  const m = /^(\d+)([AB])$/.exec(wheel(key));
  return m ? `hsl(${(Number(m[1]) - 1) * 30} ${m[2] === "A" ? 55 : 75}% 66%)` : undefined;
}

export function percent(tempo: number): string {
  const p = (tempo - 1) * 100;
  return `${p >= 0 ? "+" : "−"}${Math.abs(p).toFixed(1)}%`;
}
