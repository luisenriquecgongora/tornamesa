import { test } from "node:test";
import assert from "node:assert/strict";
import { formatBytes } from "../src/format.ts";

test("bytes are shown in the largest sensible unit", () => {
  assert.equal(formatBytes(0), "0 B");
  assert.match(formatBytes(2_000_000_000_000), /TB$/);
});
