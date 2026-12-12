import { test } from "node:test";
import assert from "node:assert/strict";
import { MODES, SUPPORT, sortDrives, type Drive } from "../src/drives.ts";

const drive = (mount: string, support: Drive["support"], total: number): Drive =>
  ({ mount, name: mount, fileSystem: "", total, free: 0, removable: false, support, hasPioneer: false });

test("readable drives come first and the system drive last", () => {
  const sorted = sortDrives([drive("C:", "none", 500), drive("E:", "all", 64), drive("F:", "newerOnly", 2000)]);
  assert.deepEqual(sorted.map((d) => d.mount), ["F:", "E:", "C:"]);
});

test("exFAT warns that older club players cannot read it", () => {
  assert.equal(SUPPORT.newerOnly.tone, "warn");
  assert.match(SUPPORT.newerOnly.detail, /Not CDJ-2000NXS2/);
});

test("there is a mode for plain files with no DJ software data", () => {
  assert.deepEqual(MODES.map((m) => m.id), ["mixed", "serato", "auto"]);
  assert.match(MODES.find((m) => m.id === "auto")!.detail, /no DJ software data/);
});
