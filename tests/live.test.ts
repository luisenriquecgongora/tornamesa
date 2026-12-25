import assert from "node:assert/strict";
import { test } from "node:test";
import { readFileSync } from "node:fs";
import { DECK_JOBS, DESK_JOBS, DESK_START, jobsToTeach, mixOrder, moved, beatsBetween, bpmAt, clock, guess, handSpeed, keyColour, mixesWith, percent, pick, turned, wheel, type DeckNow, type Song } from "../src/live.ts";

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

test("the platter turns at 33 rpm and follows a hand across the top", () => {
  assert.deepEqual([turned(0), turned(0.9), turned(1.8), turned(-0.45)], [0, 180, 0, 270]);
  assert.ok(Math.abs(handSpeed(360 / 1.8 * 0.02, 20) - 1) < 1e-9, "turning as fast as the record is normal speed");
  assert.ok(handSpeed(-358, 10) > 0 && handSpeed(358, 10) < 0, "passing 12 o'clock is a small step");
  assert.equal(keyColour("Am"), keyColour("8A"));
  assert.equal(keyColour(null), undefined);
});

test("the console functions are the same here and in Rust, in the same order", () => {
  const rust = readFileSync("src-tauri/src/console.rs", "utf8");
  const list = (name: string) => [...rust.split(`const ${name}:`)[1].split("];")[0].matchAll(/\("(\w+)", Need::(\w+)\)/g)].map((m) => [m[1], m[2].toLowerCase()]);
  assert.deepEqual(DECK_JOBS.map((j) => [j.id, j.need]), list("DECK_JOBS"));
  assert.deepEqual(DESK_JOBS.map((j) => [j.id, j.need]), list("DESK_JOBS"));
  assert.ok(jobsToTeach(true).every((j) => !j.mixer) && jobsToTeach(false).some((j) => j.id === "1.fader"));
});

test("a moved control shows at once, and only on its own deck", () => {
  const d = moved(moved(DESK_START, { do: "low", value: -1 }, 1), { do: "crossfader", value: 0.5 });
  assert.deepEqual([d.decks[0].low, d.decks[1].low, d.crossfader, DESK_START.decks[1].low], [0, -1, 0.5, 0]);
  assert.equal(moved(d, { do: "play" }, 0), d);
  assert.equal(moved(d, { do: "seek", value: 3 }, 0), d);
});

test("songs are searched and sorted, empty values last", () => {
  const s = (title: string, artist: string, bpm: number | null, key: string | null): Song => ({ path: title, title, artist, bpm, key, length: null });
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

test("automix picks close tempos and keys that mix, and plays each song once", () => {
  const s = (title: string, artist: string, bpm: number | null, key: string | null): Song => ({ path: title, title, artist, bpm, key, length: null });
  const songs = [s("a", "x", 120, "8A"), s("b", "y", 128, "3B"), s("c", "z", 121, "9A"), s("d", "w", 62, "9A"), s("e", "v", null, null)];
  assert.deepEqual(mixOrder(songs, songs[0]).map((x) => x.title), ["c", "d", "b", "e"], "62 counts as 124, but 121 is closer");
  assert.deepEqual(mixOrder(songs, null).map((x) => x.title)[0], "a");
  assert.equal(mixOrder(songs, null, 2).length, 2);
  assert.deepEqual(mixOrder([], null), []);
});
