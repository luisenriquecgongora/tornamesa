import assert from "node:assert/strict";
import { test } from "node:test";
import { beatsBetween, bpmAt, clock, guess, mixesWith, percent, pick, wheel, type DeckNow, type Song } from "../src/live.ts";

test("times and tempo read like on a player", () => {
  assert.deepEqual([clock(83.4), clock(-1), clock(600)], ["1:23", "0:00", "10:00"]);
  assert.deepEqual([percent(1), percent(1.045), percent(0.92)], ["+0.0%", "+4.5%", "−8.0%"]);
});

test("beats are drawn across a tempo change without doubling", () => {
  const marks: [number, number][] = [[1, 60], [5, 120]];
  assert.deepEqual(beatsBetween(marks, 0, 6.6).map((b) => b.at), [0, 1, 2, 3, 4, 5, 5.5, 6, 6.5]);
  assert.deepEqual(beatsBetween(marks, 0, 6.6).filter((b) => b.bar).map((b) => b.at), [1, 5]);
  assert.deepEqual([bpmAt(marks, 0), bpmAt(marks, 5), bpmAt([], 1)], [60, 120, null]);
  assert.deepEqual(beatsBetween([], 0, 10), []);
});

test("keys go on the wheel", () => {
  assert.deepEqual(["Am", "C", "F#m", "Gb", "Abm", "8a", "04A", "Emin", "Bbmaj", ""].map(wheel), ["8A", "8B", "11A", "2B", "1A", "8A", "4A", "9A", "6B", ""]);
  assert.equal(wheel("off-key"), "off-key");
  assert.deepEqual([mixesWith("Am", "Em"), mixesWith("Am", "C"), mixesWith("1A", "12A"), mixesWith("Am", "Bm"), mixesWith("Am", null)], [true, true, true, false, false]);
});

test("songs are searched and sorted, empty values last", () => {
  const s = (title: string, artist: string, bpm: number | null, key: string | null): Song => ({ path: title, title, artist, bpm, key });
  const songs = [s("Uno", "Zed", 128, "Am"), s("Dos", "Ana", null, null), s("Tres", "Ana", 95, "C")];
  assert.deepEqual(pick(songs, null, "", "bpm", false).map((x) => x.title), ["Tres", "Uno", "Dos"]);
  assert.deepEqual(pick(songs, null, "", "bpm", true).map((x) => x.title), ["Uno", "Tres", "Dos"]);
  assert.deepEqual(pick(songs, [0, 1], "ana dos", "title", false).map((x) => x.title), ["Dos"]);
});

test("the position runs on between reports and wraps in a loop", () => {
  const d: DeckNow = { seconds: 10, tempo: 1.1, cue: 0, looping: null, level: 0, playing: true, synced: false, stems: 0, stemsHere: false };
  assert.ok(Math.abs(guess(d, 100) - 10.11) < 1e-9);
  assert.equal(guess({ ...d, playing: false }, 100), 10);
  assert.ok(Math.abs(guess({ ...d, looping: [9, 10.05] }, 100) - 9.06) < 1e-9);
  assert.ok(guess(d, 60_000) < 10.3, "does not run away when reports stop");
});
