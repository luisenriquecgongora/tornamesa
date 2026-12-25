import assert from "node:assert/strict";
import test from "node:test";
import { fits, follow, lists, say } from "../src/crates.ts";
import { genreSchema, readArrangement, readGenres, readWish } from "../src/brain.ts";
import type { Song } from "../src/live.ts";

const song = (path: string, bpm: number | null, genre = "", more: Partial<Song> = {}): Song => ({ path, title: path, artist: "", bpm, key: null, length: null, genre, ...more });
const songs = [song("a", 128, "House", { added: 1000 }), song("b", 100, "Reggaeton"), song("c", 124, "Deep House"), song("d", null)];

test("a smart crate follows its rule", () => {
  assert.deepEqual(lists([{ name: "x", rule: { bpmMin: 120, genres: ["house"] } }, { name: "y", paths: ["d", "gone", "a"] }], songs, 0).map((l) => l.songs), [[0, 2], [3, 0]]);
  assert.ok(fits(songs[0], { addedDays: 1 }, 1000 + 86_000) && !fits(songs[0], { addedDays: 1 }, 1000 + 87_000));
  assert.ok(fits(song("k", 1, "", { key: "Am" }), { key: "9A" }, 0) && !fits(song("k", 1, "", { key: "Am" }), { key: "3B" }, 0));
  assert.equal(say({ bpmMin: 120, bpmMax: 126, genres: ["House"], addedDays: 30 }), "120–126 BPM, House, added in the last 30 days");
});

test("crates, pads and genres follow songs that move", () => {
  assert.deepEqual(follow([{ name: "x", paths: ["m/a", "m/b"] }], [["m/a", "new/a"]]), [{ name: "x", paths: ["new/a", "m/b"] }]);
  assert.deepEqual(follow({ "x/1": "House" }, [["x/1", "y/1"]]), { "y/1": "House" });
});

test("an AI answer only ever gives real songs", () => {
  const w = readWish('{"name":"Sunset","bpmMin":130,"bpmMax":90,"genres":["House","Polka"],"words":["nobody"],"order":"rising","count":9}', songs);
  assert.deepEqual([w.wish.bpmMin, w.wish.bpmMax, w.wish.genres], [90, 130, ["House"]]);
  assert.deepEqual(w.songs.map((s) => s.path), ["c", "a"], "a word nobody has is dropped, and the tempo rises");
  assert.deepEqual(readWish('{"bpmMin":0,"count":-3,"genres":"x"}', songs).songs.length, 4);
  assert.throws(() => readWish("sorry", songs));
});

test("AI genres are checked one by one", () => {
  assert.deepEqual(readGenres('{"1":"House","2":"Unknown","3":"Made up","9":"House"}', songs, ["House"]), [["a", "House"]]);
  assert.deepEqual(Object.keys(genreSchema(songs, ["House"]).properties as object).length, 4);
  assert.equal(readArrangement('{"by":"bpm","why":"known"}').by, "bpm");
  assert.throws(() => readArrangement('{"by":"mood"}'));
});
