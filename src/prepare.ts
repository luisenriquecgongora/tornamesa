// Types and display helpers for preparing a drive (src-tauri/src/export.rs). Pure, so it is tested.
import type { Report as ScanReport } from "./scan";

export interface DriveCheck { pioneerDir: string; existing: boolean; refused: string | null; warning: string | null }
export interface PrepareReport {
  pioneerDir: string; replacedExport: boolean; tracks: number; unchanged: number; skippedUnplayable: number;
  withGrid: number; withoutGrid: number; beatsFound: number; beatsUnclear: number; keysFound: number;
  withCues: number; cuePoints: number; playlists: number; failures: { path: string; note: string }[]; seconds: number;
}

/** Seconds to find the beats of one track, measured on a 4-core laptop. */
const BEATS_SECONDS = 13;

const plural = (n: number, one: string) => `${n.toLocaleString("en-US")} ${n === 1 ? one : `${one}s`}`;

/** A rough duration in words: "under a minute", "about 25 minutes", "about 18 hours". */
export function roughTime(seconds: number): string {
  if (seconds < 60) return "under a minute";
  const minutes = Math.round(seconds / 60);
  if (minutes < 90) return `about ${plural(minutes, "minute")}`;
  return `about ${plural(Math.round(minutes / 60), "hour")}`;
}

/** Tracks in the scan that no DJ program has a beat grid for. */
export const withoutGrid = (scan: ScanReport): number => scan.gridFrom.analysis + scan.gridFrom.none;

export const beatsTime = (tracks: number): string => roughTime(tracks * BEATS_SECONDS);

/** What will happen, one line each, before the user says yes. */
export function plan(scan: ScanReport, check: DriveCheck, beats: boolean): string[] {
  const missing = withoutGrid(scan);
  const lines = [
    `Write ${plural(scan.tracks - scan.unplayable, "track")} to ${check.pioneerDir}.`,
    `Carry over up to ${plural(scan.cuePoints, "cue point")}.`,
  ];
  if (check.existing) lines.push("Tracks that Tornamesa already wrote and that did not change are kept, so only new and changed ones take time.");
  if (scan.unplayable > 0) lines.push(`Leave out ${plural(scan.unplayable, "track")} the XDJ-XZ can't play.`);
  if (missing > 0) {
    lines.push(beats
      ? `Listen to up to ${plural(missing, "track")} to find the beats: ${beatsTime(missing)}, less if some were found before.`
      : `${plural(missing, "track")} will play without a beat grid, so without sync.`);
  }
  lines.push("Your music files are only read, never changed.");
  return lines;
}

/** Time left, once enough tracks are done to judge; empty before that. */
export function timeLeft(done: number, total: number, elapsedSeconds: number): string {
  if (done < 10 || done >= total || elapsedSeconds < 5) return "";
  return `${roughTime((elapsedSeconds / done) * (total - done))} left`;
}

/** What a finished run did, one line each. */
export function outcome(r: PrepareReport): string[] {
  const lines = [
    `${plural(r.tracks, "track")} and ${plural(r.playlists, "playlist")} written to ${r.pioneerDir}.`,
    `${plural(r.withGrid, "track")} with a beat grid, ${r.withoutGrid.toLocaleString("en-US")} without.`,
    `${plural(r.cuePoints, "cue point")} on ${plural(r.withCues, "track")}.`,
  ];
  if (r.unchanged > 0) lines.push(`Already on the drive and not changed: ${plural(r.unchanged, "track")}.`);
  if (r.beatsFound + r.beatsUnclear > 0) {
    lines.push(`Beats found by listening: ${r.beatsFound.toLocaleString("en-US")}. No steady beat: ${r.beatsUnclear.toLocaleString("en-US")}.`);
  }
  if (r.keysFound > 0) lines.push(`Musical key found by listening: ${plural(r.keysFound, "track")}.`);
  if (r.skippedUnplayable > 0) lines.push(`Left out, the XDJ-XZ can't play them: ${plural(r.skippedUnplayable, "track")}.`);
  return lines;
}
