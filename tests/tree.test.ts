import assert from "node:assert/strict";
import test from "node:test";
import { crates, find, folders, rows } from "../src/tree.ts";
import { addTo, dropFrom, removeCrate, renameCrate, type OwnCrate } from "../src/crates.ts";
import type { Song } from "../src/live.ts";

const song = (path: string): Song => ({ path, title: path, artist: "", bpm: null, key: null, length: null });
const names = (n: ReturnType<typeof folders>, open: string[] = [], search = "") => rows(n, new Set(open), search).map((r) => `${"  ".repeat(r.depth)}${r.node.name} ${r.node.songs.length}`);

test("folders nest like on the drive and count what is inside", () => {
  const songs = ["F:\\Music\\a.mp3", "F:\\Music\\House\\b.mp3", "F:\\Music\\House\\Deep\\c.mp3", "F:\\Music\\Set 10\\d.mp3", "F:\\Music\\Set 2\\e.mp3"].map(song);
  for (const root of ["F:\\Music", "F:\\Music\\", "f:/music"]) {
    const tree = folders(songs, root);
    assert.equal(tree.length, 1);
    assert.deepEqual(names(tree), [`${root.includes("/") ? "music" : "Music"} 5`]);
    assert.deepEqual(names(tree, [tree[0].id]).slice(1), ["  House 2", "  Set 2 1", "  Set 10 1"]);
  }
  const tree = folders(songs, "F:\\Music");
  assert.deepEqual(find(tree, "folder:Music / House")?.songs, [1, 2]);
  assert.deepEqual(names(tree, [], "deep"), ["Music 5", "  House 2", "    Deep 1"]);
  assert.deepEqual(names(tree, [], "nothing"), []);
  assert.equal(find(tree, "folder:Gone"), null);
});

test("a folder with the same name as the music folder stays apart", () => {
  const tree = folders(["/m/Music/a", "/m/Music/Music/b"].map(song), "/m/Music");
  assert.deepEqual(names(tree, ["folder:Music"]), ["Music 2", "  Music 1"]);
});

test("crates nest, and a song in two of them counts once", () => {
  const tree = crates([
    { name: "BACHATA / Cuba ", kind: "crate", songs: [0, 1] }, { name: "BACHATA / Old", kind: "crate", songs: [1] },
    { name: "BACHATA", kind: "crate", songs: [2] }, { name: "Loops / 4 songs", kind: "crate", songs: [3] }, { name: "House", kind: "folder", songs: [4] },
  ]);
  assert.deepEqual(names(tree, ["crate:BACHATA"]), ["BACHATA 3", "  Cuba 2", "  Old 1", "Loops 1"]);
});

test("own crates take songs once, and move with what is inside them", () => {
  const smart: OwnCrate = { name: "Fast", rule: { bpmMin: 140 } };
  let own = addTo([smart], "Friday", ["a", "b"]);
  own = addTo(own, "Friday", ["b", "c"]);
  assert.deepEqual(own[1].paths, ["a", "b", "c"]);
  assert.deepEqual(addTo(own, "Fast", ["a"]), own, "a rule decides what is in a smart crate");
  own = addTo(own, "Friday / Late", ["d"]);
  assert.deepEqual(dropFrom(own, "Friday", ["b", "d"]).map((c) => c.paths), [undefined, ["a", "c"], []]);
  assert.deepEqual(renameCrate(own, "Friday", "Saturday").map((c) => c.name), ["Fast", "Saturday", "Saturday / Late"]);
  assert.deepEqual(renameCrate(own, "Friday", "Fast"), own, "never two with one name");
  assert.deepEqual(removeCrate(own, "Friday"), [smart]);
});
