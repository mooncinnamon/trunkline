import type { DiffLine } from "../../lib/bindings";

/** One row of a side-by-side diff: old on the left, new on the right. */
export type SplitRow =
  | { kind: "pair"; left: DiffLine | null; right: DiffLine | null }
  /** `\ No newline at end of file`, across both sides. */
  | { kind: "note"; text: string };

/**
 * Pairs a hunk's lines for side-by-side display. Context lines appear on
 * both sides; a run of removed lines followed by added lines is paired line
 * by line, and the longer run's extra lines face an empty cell.
 */
export function pairLines(lines: DiffLine[]): SplitRow[] {
  const rows: SplitRow[] = [];
  let removed: DiffLine[] = [];
  let added: DiffLine[] = [];

  const flush = () => {
    for (let i = 0; i < Math.max(removed.length, added.length); i++) {
      rows.push({ kind: "pair", left: removed[i] ?? null, right: added[i] ?? null });
    }
    removed = [];
    added = [];
  };

  for (const line of lines) {
    switch (line.kind) {
      case "removed":
        // A removal after additions starts a new change block.
        if (added.length > 0) flush();
        removed.push(line);
        break;
      case "added":
        added.push(line);
        break;
      case "context":
        flush();
        rows.push({ kind: "pair", left: line, right: line });
        break;
      case "noNewline":
        flush();
        rows.push({ kind: "note", text: line.text });
        break;
    }
  }
  flush();
  return rows;
}
