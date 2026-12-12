// Types and display helpers for the track scan (src-tauri/src/tracks.rs). Pure, so it is tested.
import type { Mode } from "./drives";

export interface Counts { serato: number; rekordbox: number; analysis: number; none: number }
export type PlaylistKind = "crate" | "rekordbox" | "folder";
export interface Playlist { name: string; kind: PlaylistKind; tracks: number; missing: number }
export interface Problem { path: string; note: string; playable: boolean }
export interface Report {
  folder: string; driveRoot: string; mode: Mode; tracks: number; bytes: number; byExt: [string, number][];
  unplayable: number; cautions: number; unplayableReasons: [string, number][];
  gridFrom: Counts; cuesFrom: Counts; cuePoints: number; withKey: number;
  seratoLibrary: number; rekordboxTracks: number; rekordboxMatched: number;
  playlists: Playlist[]; problems: Problem[]; seconds: number;
}

/** The folder to scan by default: the drive's Music folder. */
export function defaultFolder(mount: string): string {
  const sep = mount.includes("\\") ? "\\" : "/";
  return mount.endsWith(sep) ? `${mount}Music` : `${mount}${sep}Music`;
}

/** Share of all tracks, as a whole percent; 0 when there are no tracks. */
export function share(n: number, total: number): number {
  return total > 0 ? Math.round((n / total) * 100) : 0;
}

/** Tracks whose beat grid is already known from Serato or rekordbox (no analysis needed). */
export function readyNow(r: Report): number {
  return r.gridFrom.serato + r.gridFrom.rekordbox;
}

export const KIND_LABEL: Record<PlaylistKind, string> = { crate: "Serato crate", rekordbox: "rekordbox", folder: "Folder" };

/** Playlists with the most tracks first; at most `limit` of each kind. */
export function topPlaylists(list: Playlist[], limit = 8): Playlist[] {
  const out: Playlist[] = [];
  for (const kind of ["crate", "rekordbox", "folder"] as PlaylistKind[]) {
    out.push(...list.filter((p) => p.kind === kind).sort((a, b) => b.tracks - a.tracks).slice(0, limit));
  }
  return out;
}
