// Crates made in Tornamesa: fixed lists, and smart ones that follow a rule. Kept on this computer.
import { mixesWith, wheel, type Song, type SongList } from "./live.ts";

/** Empty or missing parts of a rule let every song through. */
export interface Rule { bpmMin?: number; bpmMax?: number; genres?: string[]; words?: string[]; key?: string; addedDays?: number }
export interface OwnCrate { name: string; rule?: Rule; paths?: string[] }

const day = 86_400;
export function fits(s: Song, r: Rule, now: number): boolean {
  const text = `${s.title} ${s.artist} ${s.genre ?? ""}`.toLowerCase();
  if ((r.bpmMin || r.bpmMax) && !(s.bpm && s.bpm >= (r.bpmMin || 0) && s.bpm <= (r.bpmMax || Infinity))) return false;
  if (r.genres?.length && !r.genres.some((g) => (s.genre ?? "").toLowerCase().includes(g.toLowerCase()))) return false;
  if (r.words?.length && !r.words.some((w) => text.includes(w.toLowerCase()))) return false;
  if (r.key && !(wheel(s.key) === wheel(r.key) || mixesWith(s.key, r.key))) return false;
  return !r.addedDays || (!!s.added && s.added >= now - r.addedDays * day);
}

/** The crates as lists of positions in `songs`. */
export function lists(own: OwnCrate[], songs: Song[], now: number): SongList[] {
  const at = new Map(songs.map((s, i) => [s.path, i]));
  return own.map((c) => ({
    name: c.name,
    kind: "crate",
    songs: c.rule ? songs.flatMap((s, i) => (fits(s, c.rule!, now) ? [i] : [])) : (c.paths ?? []).flatMap((p) => at.get(p) ?? []),
  }));
}

const within = (name: string, crate: string) => name === crate || name.startsWith(`${crate} / `);

/** Adds songs to a chosen crate, and makes it when it is not there. A rule decides about smart ones. */
export function addTo(own: OwnCrate[], name: string, paths: string[]): OwnCrate[] {
  if (!own.some((c) => c.name === name)) return [...own, { name, paths: [...new Set(paths)] }];
  return own.map((c) => (c.name === name && !c.rule ? { ...c, paths: [...new Set([...(c.paths ?? []), ...paths])] } : c));
}

/** Takes songs out of a crate and the ones inside it. The files stay. */
export const dropFrom = (own: OwnCrate[], name: string, paths: string[]): OwnCrate[] =>
  own.map((c) => (within(c.name, name) && !c.rule ? { ...c, paths: (c.paths ?? []).filter((p) => !paths.includes(p)) } : c));

export const removeCrate = (own: OwnCrate[], name: string): OwnCrate[] => own.filter((c) => !within(c.name, name));

/** Renames a crate and moves the ones inside it along. Does nothing when a name is taken. */
export function renameCrate(own: OwnCrate[], from: string, to: string): OwnCrate[] {
  const next = own.map((c) => (within(c.name, from) ? { ...c, name: to + c.name.slice(from.length) } : c));
  return new Set(next.map((c) => c.name)).size === own.length ? next : own;
}

/** Says a rule in words, for the list of crates. */
export function say(r: Rule): string {
  const bpm = r.bpmMin || r.bpmMax ? `${r.bpmMin ?? "any"}–${r.bpmMax ?? "any"} BPM` : "";
  return [bpm, r.genres?.join(" or "), r.words?.length ? `with ${r.words.join(" or ")}` : "", r.key ? `mixes with ${wheel(r.key)}` : "", r.addedDays ? `added in the last ${r.addedDays} days` : ""].filter(Boolean).join(", ") || "every song";
}

/** Stored data with full paths of songs in it, pointing at their new places: crates, pads and accepted genres. */
export function follow<T>(stored: T, moved: [string, string][]): T {
  const to = new Map(moved);
  const walk = (v: unknown): unknown =>
    typeof v === "string" ? to.get(v) ?? v
      : Array.isArray(v) ? v.map(walk)
        : v && typeof v === "object" ? Object.fromEntries(Object.entries(v).map(([k, x]) => [to.get(k) ?? k, walk(x)])) : v;
  return walk(stored) as T;
}

export function kept<T>(id: string, otherwise: T): T {
  try { return (JSON.parse(localStorage.getItem(`tornamesa.${id}`) ?? "null") as T) ?? otherwise; } catch { return otherwise; }
}
export const keepAs = (id: string, v: unknown) => localStorage.setItem(`tornamesa.${id}`, JSON.stringify(v));
