import { test } from "node:test";
import assert from "node:assert/strict";
import { defaultFolder, readyNow, share, topPlaylists, type Playlist, type Report } from "../src/scan.ts";

test("the default folder is the drive's Music folder", () => {
  assert.equal(defaultFolder("F:\\"), "F:\\Music");
  assert.equal(defaultFolder("/Volumes/SSD"), "/Volumes/SSD/Music");
});

test("shares are whole percents and safe on an empty scan", () => {
  assert.equal(share(4949, 9634), 51);
  assert.equal(share(3, 0), 0);
});

test("ready now counts grids from Serato and rekordbox, not analysis", () => {
  const r = { gridFrom: { serato: 10, rekordbox: 5, analysis: 7, none: 0 } } as Report;
  assert.equal(readyNow(r), 15);
});

test("top playlists keep the biggest of each kind", () => {
  const p = (name: string, kind: Playlist["kind"], tracks: number): Playlist => ({ name, kind, tracks, missing: 0 });
  const top = topPlaylists([p("a", "folder", 1), p("b", "crate", 2), p("c", "folder", 9), p("d", "crate", 5)], 1);
  assert.deepEqual(top.map((x) => x.name), ["d", "c"]);
});
