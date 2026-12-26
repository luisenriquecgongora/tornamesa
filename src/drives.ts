// What the UI says about a drive and the three preparation modes. Pure, so it is tested in tests/.
export type PlayerSupport = "all" | "newerOnly" | "most" | "none";
export interface Drive { mount: string; name: string; fileSystem: string; total: number; free: number; removable: boolean; support: PlayerSupport; hasPioneer: boolean }

export const SUPPORT: Record<PlayerSupport, { label: string; detail: string; tone: "good" | "warn" | "bad" }> = {
  all: { label: "Every Pioneer player", detail: "FAT32 works everywhere; single files are limited to 4 GB.", tone: "good" },
  newerOnly: { label: "Newer players", detail: "exFAT: CDJ-3000, CDJ-3000X, XDJ-XZ, XDJ-RX3, XDJ-AZ, OPUS-QUAD, OMNIS-DUO. Not CDJ-2000NXS2 or older.", tone: "warn" },
  most: { label: "Most players", detail: "HFS+ (Mac): read by most players, unreliably by some.", tone: "warn" },
  none: { label: "Not readable", detail: "Players do not read this file system (for example NTFS).", tone: "bad" },
};

export type Mode = "mixed" | "serato" | "auto";
export const MODES: { id: Mode; title: string; detail: string }[] = [
  { id: "mixed", title: "Mixed", detail: "Serato cues and crates first, then rekordbox's analysis. Tornamesa can find the beats of the rest." },
  { id: "serato", title: "From Serato", detail: "Turn your Serato crates, beat grids and cue points into Pioneer files as they are." },
  { id: "auto", title: "Automatic", detail: "Plain downloaded files with no DJ software data: a playlist per folder, and Tornamesa can find the beats." },
];

/** Drives a player can read come first, the biggest first; system drives that players cannot read go last. */
export function sortDrives(list: Drive[]): Drive[] {
  const rank: Record<PlayerSupport, number> = { all: 0, newerOnly: 0, most: 1, none: 2 };
  return [...list].sort((a, b) => rank[a.support] - rank[b.support] || b.total - a.total);
}
