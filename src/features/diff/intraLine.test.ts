// Run with: node --test src/features/diff/intraLine.test.ts
import { test } from "node:test";
import assert from "node:assert/strict";
import type { DiffLine } from "../../lib/bindings";
import { diffLineSegments, elide, intraLineMarks, LONG_LINE, type Segment } from "./intraLine.ts";

const changed = (segs: Segment[]) => segs.filter((s) => s.changed).map((s) => s.text);
const joined = (segs: Segment[]) => segs.map((s) => s.text).join("");
const l = (kind: DiffLine["kind"], text: string): DiffLine => ({ kind, text, oldLine: null, newLine: null });

test("marks only the changed word", () => {
  const r = diffLineSegments("var bAsc = (x == null) ? true : !x;", "var bAsc = (x == null) ? false : !x;")!;
  assert.deepEqual(changed(r.old), ["true"]);
  assert.deepEqual(changed(r.new), ["false"]);
  assert.equal(joined(r.old), "var bAsc = (x == null) ? true : !x;");
});

test("finds one insertion in a very long line", () => {
  const head = '<Col id="A"/>'.repeat(800);
  const tail = '</Cols>");';
  const ins = '<Col id="NEW_NM"/>';
  const r = diffLineSegments(head + tail, head + ins + tail)!;
  assert.deepEqual(changed(r.old), [""]);
  assert.deepEqual(changed(r.new), [ins]);
  // The old line keeps the place of the insertion when shortened.
  const marker = elide(r.old).findIndex((p) => p.kind === "text" && p.changed);
  assert.ok(marker > 0);
});

test("does not split a word at the common prefix", () => {
  const r = diffLineSegments('<Column id="SBMT_DVCD" type="STRING"/>', '<Column id="SBMT_DVCD2" type="STRING"/>')!;
  assert.deepEqual(changed(r.old), ["SBMT_DVCD"]);
  assert.deepEqual(changed(r.new), ["SBMT_DVCD2"]);
});

test("marks several separate changes", () => {
  const r = diffLineSegments("a(1, 2, 3)", "a(1, 9, 3, 4)")!;
  assert.deepEqual(changed(r.new), ["9", ", 4"]);
  assert.deepEqual(changed(r.old), ["2"]);
});

test("gives up on unrelated lines", () => {
  assert.equal(diffLineSegments("if (x == null) {", "this.ds.set_enableevent(false);"), null);
});

test("treats a huge middle as one change instead of comparing it", () => {
  const a = "S " + Array.from({ length: 1000 }, (_, i) => `a${i}`).join(" ") + " E";
  const b = "S " + Array.from({ length: 1000 }, (_, i) => `b${i}`).join(" ") + " E";
  const r = diffLineSegments(a, b);
  // Too little in common to mark, and it returns quickly rather than running a 1000x1000 table.
  assert.equal(r, null);
});

test("pairs lines like the side-by-side view and flags an EOL-only change", () => {
  const removed = l("removed", "x = 1;");
  const added = l("added", "x = 1;");
  const marks = intraLineMarks([removed, added]);
  assert.equal(marks.get(removed)?.eolOnly, true);
  assert.equal(marks.get(added)?.eolOnly, true);
});

test("short lines are not elided", () => {
  const parts = elide([{ text: "short", changed: false }]);
  assert.deepEqual(parts, [{ kind: "text", text: "short", changed: false }]);
});

test("long lines keep the start and the text around the change", () => {
  const before = "a".repeat(5000);
  const after = "b".repeat(5000);
  const parts = elide([
    { text: before, changed: false },
    { text: "CHANGE", changed: true },
    { text: after, changed: false },
  ]);
  const shown = parts.map((p) => (p.kind === "gap" ? `[${p.length}]` : p.text)).join("");
  assert.ok(shown.includes("CHANGE"));
  assert.ok(shown.length < 600, `shown ${shown.length} chars`);
  const hidden = parts.reduce((n, p) => n + (p.kind === "gap" ? p.length : 0), 0);
  const kept = parts.reduce((n, p) => n + (p.kind === "text" ? p.text.length : 0), 0);
  assert.equal(hidden + kept, before.length + 6 + after.length);
  assert.equal(parts.filter((p) => p.kind === "gap").length, 2);
});

test("a long change keeps both of its ends", () => {
  const parts = elide([
    { text: "x".repeat(100), changed: false },
    { text: "<" + "c".repeat(LONG_LINE * 3) + ">", changed: true },
  ]);
  const text = parts.map((p) => (p.kind === "text" ? p.text : "|")).join("");
  assert.ok(text.includes("<") && text.endsWith(">"));
  assert.ok(parts.some((p) => p.kind === "gap" && p.changed));
});
