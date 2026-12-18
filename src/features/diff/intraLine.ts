import type { DiffLine } from "../../lib/bindings";
import { pairLines } from "./sideBySide.ts";

/**
 * A run of a line's text, marked when it differs from the paired line. An
 * empty changed segment marks where the paired line has text this one lacks.
 */
export type Segment = { text: string; changed: boolean };

/** How to draw one changed line: its segments, and whether only the line ending differs. */
export type LineMark = { segments: Segment[]; eolOnly: boolean };

/** Token pairs past this are not compared: the whole middle counts as changed. */
const MAX_TOKEN_PRODUCT = 250_000;
/** Below this share of common text the two lines are unrelated, and no words are marked. */
const MIN_SIMILARITY = 0.4;

const TOKEN = /[\p{L}\p{N}_]+|\s+|[^\p{L}\p{N}_\s]/gu;
const WORD = /[\p{L}\p{N}_]/u;

/**
 * Marks what differs between a removed line and the added line it is paired
 * with, by word. Returns null when the lines have too little in common for
 * the marks to help.
 */
export function diffLineSegments(a: string, b: string): { old: Segment[]; new: Segment[] } | null {
  if (a === b) return { old: [{ text: a, changed: false }], new: [{ text: b, changed: false }] };

  // Common prefix and suffix first: a one-place edit in a very long line ends here.
  let start = 0;
  const max = Math.min(a.length, b.length);
  while (start < max && a[start] === b[start]) start++;
  start = snapBack(a, b, start);
  let end = 0;
  while (end < max - start && a[a.length - 1 - end] === b[b.length - 1 - end]) end++;
  end = snapForward(a, b, end);
  if (start + end === a.length || start + end === b.length) {
    // A pure insertion or deletion can sit in several places; pick the cleanest.
    const longer = a.length > b.length ? a : b;
    start = slideInsertion(longer, start, longer.length - end);
    end = longer.length - start - (Math.abs(a.length - b.length));
  }

  const midA = a.slice(start, a.length - end);
  const midB = b.slice(start, b.length - end);
  const [opsA, opsB] = diffTokens(midA, midB);

  const wrap = (s: string, mid: Segment[]): Segment[] =>
    merge([{ text: s.slice(0, start), changed: false }, ...mid, { text: s.slice(s.length - end), changed: false }]);
  const old = wrap(a, opsA);
  const neu = wrap(b, opsB);

  const common = sumUnchanged(old) + sumUnchanged(neu);
  if (common / (a.length + b.length) < MIN_SIMILARITY) return null;
  return { old, new: neu };
}

/**
 * The word-level marks for every removed and added line of a hunk that has a
 * partner, paired the same way as the side-by-side view.
 */
export function intraLineMarks(lines: DiffLine[]): Map<DiffLine, LineMark> {
  const marks = new Map<DiffLine, LineMark>();
  for (const row of pairLines(lines)) {
    if (row.kind !== "pair" || !row.left || !row.right) continue;
    if (row.left.kind !== "removed" || row.right.kind !== "added") continue;
    const segs = diffLineSegments(row.left.text, row.right.text);
    if (!segs) continue;
    // The parser drops "\r\n" and "\n" alike, so equal text means the line ending changed.
    const eolOnly = row.left.text === row.right.text;
    marks.set(row.left, { segments: segs.old, eolOnly });
    marks.set(row.right, { segments: segs.new, eolOnly });
  }
  return marks;
}

/** What a long line shows: kept text, and gaps standing for hidden text. */
export type Part = { kind: "text"; text: string; changed: boolean } | { kind: "gap"; length: number; changed: boolean };

/** Lines up to this length are shown whole. */
export const LONG_LINE = 400;
const CONTEXT = 60;
/** A hidden stretch shorter than this is shown instead. */
const MIN_GAP = 40;

/**
 * Shortens a long line to its start and the text around each change; the
 * rest becomes gaps. A long change keeps its two ends.
 */
export function elide(segments: Segment[]): Part[] {
  const total = segments.reduce((n, s) => n + s.text.length, 0);
  if (total <= LONG_LINE) return segments.filter((s) => s.text || s.changed).map((s) => ({ kind: "text", ...s }));

  const keep: [number, number][] = [[0, CONTEXT * 2]];
  let at = 0;
  for (const s of segments) {
    const from = at;
    const to = at + s.text.length;
    at = to;
    if (!s.changed) continue;
    if (to - from > LONG_LINE) {
      keep.push([from - CONTEXT, from + CONTEXT * 2], [to - CONTEXT * 2, to + CONTEXT]);
    } else {
      keep.push([from - CONTEXT, to + CONTEXT]);
    }
  }
  const ranges = mergeRanges(keep, total);

  const parts: Part[] = [];
  const pushGap = (length: number, changed: boolean) => {
    const last = parts[parts.length - 1];
    if (last?.kind === "gap") {
      last.length += length;
      last.changed ||= changed;
    } else parts.push({ kind: "gap", length, changed });
  };
  at = 0;
  let r = 0;
  for (const s of segments) {
    if (!s.text && s.changed) parts.push({ kind: "text", text: "", changed: true });
    let i = 0;
    while (i < s.text.length) {
      const pos = at + i;
      while (r < ranges.length && ranges[r][1] <= pos) r++;
      const range = ranges[r];
      if (range && range[0] <= pos) {
        const n = Math.min(s.text.length - i, range[1] - pos);
        parts.push({ kind: "text", text: s.text.slice(i, i + n), changed: s.changed });
        i += n;
      } else {
        const n = Math.min(s.text.length - i, (range ? range[0] : total) - pos);
        pushGap(n, s.changed);
        i += n;
      }
    }
    at += s.text.length;
  }
  return parts;
}

function mergeRanges(ranges: [number, number][], total: number): [number, number][] {
  const sorted = ranges
    .map(([a, b]): [number, number] => [Math.max(0, a), Math.min(total, b)])
    .filter(([a, b]) => a < b)
    .sort((x, y) => x[0] - y[0]);
  const out: [number, number][] = [];
  for (const [a, b] of sorted) {
    const last = out[out.length - 1];
    if (last && a - last[1] < MIN_GAP) last[1] = Math.max(last[1], b);
    else out.push([a, b]);
  }
  // A short hidden tail is not worth a gap either.
  const last = out[out.length - 1];
  if (last && total - last[1] < MIN_GAP) last[1] = total;
  return out;
}

const CLOSERS = new Set([">", ";", ",", ")", "}", "]"]);
const OPENERS = new Set(["<", "(", "{", "["]);

/** How natural a split between two characters is: higher reads better. */
function edgeScore(left: string | undefined, right: string | undefined): number {
  if (left === undefined || right === undefined) return 3;
  if (/\s/.test(left) || /\s/.test(right)) return 2;
  let score = WORD.test(left) && WORD.test(right) ? 0 : 1;
  if (CLOSERS.has(left)) score += 1;
  if (OPENERS.has(right)) score += 1;
  return score;
}

/**
 * Text inserted at [from, to) of `s` can equally be shown shifted left or
 * right while it repeats its neighbours ("/><Col" vs "<Col/>"). Returns the
 * start whose two edges fall on the most natural boundaries.
 */
function slideInsertion(s: string, from: number, to: number): number {
  if (from >= to) return from;
  let lo = from;
  while (lo > 0 && s[lo - 1] === s[to - (from - lo) - 1]) lo--;
  let hi = from;
  while (to + (hi - from) < s.length && s[hi] === s[to + (hi - from)]) hi++;
  const len = to - from;
  let best = from;
  let bestScore = -1;
  for (let p = lo; p <= hi; p++) {
    const score = edgeScore(s[p - 1], s[p]) + edgeScore(s[p + len - 1], s[p + len]);
    if (score > bestScore) {
      best = p;
      bestScore = score;
    }
  }
  return best;
}

/** Moves a prefix length back so it does not end inside a word. */
function snapBack(a: string, b: string, n: number): number {
  const inWord = (s: string, i: number) => i > 0 && i < s.length && WORD.test(s[i - 1]) && WORD.test(s[i]);
  while (n > 0 && (inWord(a, n) || inWord(b, n))) n--;
  return n;
}

/** Moves a suffix length back so it does not start inside a word. */
function snapForward(a: string, b: string, n: number): number {
  const inWord = (s: string, k: number) => {
    const i = s.length - k;
    return k > 0 && i > 0 && WORD.test(s[i - 1]) && WORD.test(s[i]);
  };
  while (n > 0 && (inWord(a, n) || inWord(b, n))) n--;
  return n;
}

/** Word-level LCS of two strings, as segments of each. */
function diffTokens(a: string, b: string): [Segment[], Segment[]] {
  if (!a || !b) {
    // The empty side keeps an empty changed segment: where the other side's text goes.
    return [[{ text: a, changed: true }], [{ text: b, changed: true }]];
  }
  const ta = a.match(TOKEN) ?? [];
  const tb = b.match(TOKEN) ?? [];
  if (ta.length * tb.length > MAX_TOKEN_PRODUCT) {
    return [[{ text: a, changed: true }], [{ text: b, changed: true }]];
  }
  const n = ta.length;
  const m = tb.length;
  const w = m + 1;
  const lcs = new Uint32Array((n + 1) * w);
  for (let i = n - 1; i >= 0; i--) {
    for (let j = m - 1; j >= 0; j--) {
      lcs[i * w + j] = ta[i] === tb[j] ? lcs[(i + 1) * w + j + 1] + 1 : Math.max(lcs[(i + 1) * w + j], lcs[i * w + j + 1]);
    }
  }
  const outA: Segment[] = [];
  const outB: Segment[] = [];
  let i = 0;
  let j = 0;
  while (i < n && j < m) {
    if (ta[i] === tb[j]) {
      outA.push({ text: ta[i++], changed: false });
      outB.push({ text: tb[j++], changed: false });
    } else if (lcs[(i + 1) * w + j] >= lcs[i * w + j + 1]) {
      outA.push({ text: ta[i++], changed: true });
    } else {
      outB.push({ text: tb[j++], changed: true });
    }
  }
  while (i < n) outA.push({ text: ta[i++], changed: true });
  while (j < m) outB.push({ text: tb[j++], changed: true });
  return [absorbSlivers(outA), absorbSlivers(outB)];
}

/** A lone space or symbol between two changes is marked too, so the change reads as one. */
function absorbSlivers(segs: Segment[]): Segment[] {
  return segs.map((s, i) =>
    !s.changed && !WORD.test(s.text) && s.text.length <= 2 && segs[i - 1]?.changed && segs[i + 1]?.changed
      ? { text: s.text, changed: true }
      : s,
  );
}

function merge(segs: Segment[]): Segment[] {
  const out: Segment[] = [];
  for (const s of segs) {
    if (!s.text && !s.changed) continue;
    const last = out[out.length - 1];
    if (last && last.changed === s.changed) last.text += s.text;
    else out.push({ ...s });
  }
  return out;
}

function sumUnchanged(segs: Segment[]): number {
  return segs.reduce((n, s) => n + (s.changed ? 0 : s.text.length), 0);
}
