import { test } from "node:test";
import assert from "node:assert/strict";
import { outcome, plan, roughTime, timeLeft, type DriveCheck, type PrepareReport } from "../src/prepare.ts";
import type { Report } from "../src/scan.ts";

const scan = { tracks: 9634, unplayable: 1023, cuePoints: 11395, gridFrom: { serato: 4949, rekordbox: 0, analysis: 4685, none: 0 } } as Report;
const check: DriveCheck = { pioneerDir: "F:\\PIONEER", existing: false, refused: null, warning: null };

test("times are rough and readable", () => {
  assert.equal(roughTime(20), "under a minute");
  assert.equal(roughTime(60), "about 1 minute");
  assert.equal(roughTime(25 * 60), "about 25 minutes");
  assert.equal(roughTime(17 * 3600), "about 17 hours");
});

test("the plan names what is written, left out and missing", () => {
  const p = plan(scan, check, false).join("\n");
  assert.match(p, /Write 8,611 tracks to F:\\PIONEER/);
  assert.match(p, /Leave out 1,023 tracks/);
  assert.match(p, /4,685 tracks will play without a beat grid/);
  assert.match(plan(scan, check, true).join("\n"), /up to 4,685 tracks to find the beats: about 17 hours/);
  assert.doesNotMatch(p, /already wrote/);
  assert.match(plan(scan, { ...check, existing: true }, false).join("\n"), /only new and changed ones/);
  const all = { ...scan, unplayable: 0, gridFrom: { serato: 9634, rekordbox: 0, analysis: 0, none: 0 } };
  assert.doesNotMatch(plan(all, check, true).join("\n"), /Leave out|beat/);
});

test("time left waits until there is something to judge by", () => {
  assert.equal(timeLeft(3, 100, 30), "");
  assert.equal(timeLeft(50, 100, 600), "about 10 minutes left");
  assert.equal(timeLeft(100, 100, 600), "");
});

test("the outcome only mentions listening when it happened", () => {
  const r: PrepareReport = {
    pioneerDir: "F:\\PIONEER", replacedExport: false, tracks: 1, unchanged: 0, skippedUnplayable: 0, withGrid: 1, withoutGrid: 0,
    beatsFound: 0, beatsUnclear: 0, keysFound: 0, withCues: 1, cuePoints: 4, playlists: 2, failures: [], seconds: 1,
  };
  assert.deepEqual(outcome(r), ["1 track and 2 playlists written to F:\\PIONEER.", "1 track with a beat grid, 0 without.", "4 cue points on 1 track."]);
  assert.match(outcome({ ...r, tracks: 5, unchanged: 4 }).join("\n"), /not changed: 4 tracks\./);
  assert.match(outcome({ ...r, beatsFound: 3, beatsUnclear: 1, keysFound: 2 }).join("\n"), /listening: 3\. No steady beat: 1\.\nMusical key found by listening: 2 tracks/);
});
