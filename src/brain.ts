// What the AI helper is asked, and how much of its answer is believed: small models make mistakes,
// so everything is checked against the real song list before it is shown.
import type { Rule } from "./crates.ts";
import { fits } from "./crates.ts";
import type { Song } from "./live.ts";

export const SYSTEM = "You help a DJ with a music collection. Answer only with JSON in the requested form. Never invent songs.";
export const ARRANGEMENTS = ["genre", "bpm", "artist", "year", "added"] as const;
export type Arrangement = (typeof ARRANGEMENTS)[number];
type Schema = Record<string, unknown>;
const object = (properties: Schema, required = Object.keys(properties)): Schema => ({ type: "object", properties, required });

/** The most common genres, most songs first. */
export function genresOf(songs: Song[], most = 30): string[] {
  const n = new Map<string, number>();
  songs.forEach((s) => { const g = s.genre?.trim(); if (g) n.set(g, (n.get(g) ?? 0) + 1); });
  return [...n].sort((a, b) => b[1] - a[1]).slice(0, most).map(([g]) => g);
}

function facts(songs: Song[]): string {
  const bpm = songs.flatMap((s) => s.bpm ?? []).sort((a, b) => a - b);
  const at = (q: number) => Math.round(bpm[Math.floor((bpm.length - 1) * q)] ?? 0);
  const share = (f: (s: Song) => unknown) => Math.round((songs.filter(f).length / Math.max(songs.length, 1)) * 100);
  return `${songs.length} songs. Tempo mostly ${at(0.1)} to ${at(0.9)} BPM. Known: genre ${share((s) => s.genre)}%, BPM ${share((s) => s.bpm)}%, artist ${share((s) => s.artist)}%, year ${share((s) => s.year)}%.\nGenres: ${genresOf(songs).join(", ") || "none"}.`;
}

export interface Wish extends Rule { name: string; order: "rising" | "falling" | "any"; count: number }
export const wishSchema = (songs: Song[]) => object({
  name: { type: "string" }, bpmMin: { type: "number" }, bpmMax: { type: "number" },
  genres: { type: "array", items: { type: "string", enum: genresOf(songs) } },
  words: { type: "array", items: { type: "string" } }, order: { type: "string", enum: ["rising", "falling", "any"] }, count: { type: "integer" },
});
export const wishPrompt = (wish: string, songs: Song[]) =>
  `The collection: ${facts(songs)}\n\nThe DJ asks: "${wish.slice(0, 500)}"\n\nDescribe which songs fit: a short crate name, the tempo range in BPM (0 when any), matching genres from the list (empty when any), words to look for in title or artist (only when the DJ names an artist or word, else empty), whether the tempo should be rising, falling or any, and how many songs (30 when not said).`;

const number = (v: unknown, low: number, high: number) => (typeof v === "number" && v >= low && v <= high ? v : undefined);
const texts = (v: unknown) => (Array.isArray(v) ? v.filter((x): x is string => typeof x === "string" && !!x.trim()).map((x) => x.trim()) : []);

/** Finds real songs for the answer. Drops conditions that would leave nothing, least certain first. */
export function readWish(answer: string, songs: Song[]): { wish: Wish; songs: Song[] } {
  const a = JSON.parse(answer) as Record<string, unknown>;
  const real = new Set(genresOf(songs));
  const [low, high] = [number(a.bpmMin, 40, 250), number(a.bpmMax, 40, 250)];
  const wish: Wish = {
    name: String(a.name ?? "").trim().slice(0, 60) || "New crate",
    bpmMin: low && high && low > high ? high : low, bpmMax: low && high && low > high ? low : high,
    genres: texts(a.genres).filter((g) => real.has(g)), words: texts(a.words).slice(0, 5),
    order: a.order === "rising" || a.order === "falling" ? a.order : "any", count: Math.round(number(a.count, 1, 500) ?? 30),
  };
  let found: Song[] = [];
  for (const without of [[], ["words"], ["words", "genres"]] as (keyof Rule)[][]) {
    without.forEach((k) => delete wish[k]);
    found = songs.filter((s) => fits(s, wish, 0));
    if (found.length) break;
  }
  const by = wish.order === "rising" ? 1 : wish.order === "falling" ? -1 : 0;
  // Spread over the whole range before ordering, so "rising" really climbs.
  const sorted = by ? [...found].sort((x, y) => (x.bpm ?? 0) - (y.bpm ?? 0)) : found;
  const step = Math.max(1, sorted.length / wish.count);
  const picked = Array.from({ length: Math.min(wish.count, sorted.length) }, (_, i) => sorted[Math.floor(i * step)]);
  return { wish, songs: by < 0 ? picked.reverse() : picked };
}

export const COMMON = ["House", "Techno", "Trance", "Drum & Bass", "Dubstep", "Hip-Hop", "R&B", "Pop", "Rock", "Reggaeton", "Dembow", "Cumbia", "Salsa", "Bachata", "Merengue", "Dancehall", "Reggae", "Afrobeats", "Afro House", "Funk", "Disco", "Latin", "Disco Polo", "Baile Funk", "Electronic"];
export const genreSchema = (songs: Song[], names: string[]) => object(Object.fromEntries(songs.map((_, i) => [String(i + 1), { type: "string", enum: [...names, "Unknown"] }])));
export const genrePrompt = (songs: Song[]) =>
  `Give the genre of each song. Use "Unknown" unless you are sure.\n${songs.map((s, i) => `${i + 1}. ${s.artist ? `${s.artist} - ` : ""}${s.title}`.slice(0, 140)).join("\n")}`;
export function readGenres(answer: string, songs: Song[], names: string[]): [string, string][] {
  const a = JSON.parse(answer) as Record<string, unknown>;
  return songs.flatMap((s, i) => { const g = a[String(i + 1)]; return typeof g === "string" && names.includes(g) ? [[s.path, g] as [string, string]] : []; });
}

export const arrangeSchema = object({ by: { type: "string", enum: [...ARRANGEMENTS] }, why: { type: "string" } });
export const arrangePrompt = (songs: Song[]) =>
  `The collection: ${facts(songs)}\n\nWhich folder arrangement suits it best: genre, bpm (tempo and key), artist, year, or added (month it was added)? Choose one whose information is known for most songs. Say why in one short sentence.`;
export function readArrangement(answer: string): { by: Arrangement; why: string } {
  const a = JSON.parse(answer) as { by?: Arrangement; why?: string };
  if (!a.by || !ARRANGEMENTS.includes(a.by)) throw new Error("the AI did not choose an arrangement");
  return { by: a.by, why: String(a.why ?? "").slice(0, 300) };
}
