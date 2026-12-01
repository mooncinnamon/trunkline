// Run with: node --test src/features/diff/sideBySide.test.ts
import { test } from "node:test";
import assert from "node:assert/strict";
import type { DiffLine } from "../../lib/bindings";
import { pairLines } from "./sideBySide.ts";

const l = (kind: DiffLine["kind"], text: string): DiffLine => ({ kind, text, oldLine: null, newLine: null });
const show = (rows: ReturnType<typeof pairLines>) =>
  rows.map((r) => (r.kind === "note" ? `#${r.text}` : `${r.left?.text ?? "_"}|${r.right?.text ?? "_"}`));

test("pairs removed and added runs", () => {
  const rows = pairLines([l("context", "a"), l("removed", "b"), l("removed", "c"), l("added", "B"), l("context", "d")]);
  assert.deepEqual(show(rows), ["a|a", "b|B", "c|_", "d|d"]);
});

test("additions then removals are separate blocks", () => {
  const rows = pairLines([l("added", "x"), l("removed", "y"), l("added", "Y")]);
  assert.deepEqual(show(rows), ["_|x", "y|Y"]);
});

test("no-newline note spans both sides", () => {
  const rows = pairLines([l("removed", "a"), l("noNewline", "\\ No newline"), l("added", "a")]);
  assert.deepEqual(show(rows), ["a|_", "#\\ No newline", "_|a"]);
});
