import { useMemo, useState, type ReactNode } from "react";
import type { DiffLine, FileDiff } from "../../lib/bindings";
import { setPref, usePrefs } from "../../lib/prefs";
import { elide, intraLineMarks, type LineMark, type Segment } from "./intraLine";
import { pairLines } from "./sideBySide";

const KIND_PREFIX = { context: " ", added: "+", removed: "-", noNewline: "" } as const;

type Props = {
  diff: FileDiff;
  /** Shown instead of the generic note when there are no hunks. */
  emptyMessage?: string;
  /** Extra controls in the title bar (e.g. the Blame tab). */
  actions?: ReactNode;
};

export function DiffView({ diff, emptyMessage, actions }: Props) {
  const { diffMode } = usePrefs();
  const notices: string[] = [];
  if (diff.binary) notices.push("바이너리 파일이라 내용을 비교할 수 없습니다.");
  if (diff.truncated) notices.push("diff가 너무 커서 앞부분만 표시합니다.");
  if (diff.hasPropertyChanges) notices.push("속성(property) 변경이 포함되어 있습니다. (속성 diff는 추후 지원)");
  if (!diff.binary && diff.hunks.length === 0 && !diff.hasPropertyChanges) {
    notices.push(emptyMessage ?? "표시할 내용 변경이 없습니다.");
  }

  return (
    <div className="diff">
      <div className="diff-title">
        <span className="diff-path">{diff.path}</span>
        {actions}
        {diff.hunks.length > 0 && (
          <span className="segmented" role="group" aria-label="diff 보기 방식">
            <button className={diffMode === "unified" ? "on" : undefined} onClick={() => setPref("diffMode", "unified")} title="한 줄로 보기">
              통합
            </button>
            <button className={diffMode === "split" ? "on" : undefined} onClick={() => setPref("diffMode", "split")} title="좌우로 나란히 보기">
              나란히
            </button>
          </span>
        )}
      </div>
      {notices.map((n) => (
        <p key={n} className="diff-notice">
          {n}
        </p>
      ))}
      {diff.hunks.map((hunk, h) => (
        <div key={h} className={`hunk${diffMode === "split" ? " split" : ""}`}>
          <div className="hunk-header">{hunk.header}</div>
          {diffMode === "split" ? <SplitHunk lines={hunk.lines} /> : <UnifiedHunk lines={hunk.lines} />}
        </div>
      ))}
    </div>
  );
}

function UnifiedHunk({ lines }: { lines: DiffLine[] }) {
  const marks = useMemo(() => intraLineMarks(lines), [lines]);
  return lines.map((line, i) =>
    line.kind === "noNewline" ? (
      <div key={i} className="line no-newline">
        <span className="ln" />
        <span className="ln" />
        <span className="text">{line.text}</span>
      </div>
    ) : (
      <div key={i} className={`line ${line.kind}`}>
        <span className="ln">{line.oldLine ?? ""}</span>
        <span className="ln">{line.newLine ?? ""}</span>
        <span className="text">
          {KIND_PREFIX[line.kind]}
          <LineText text={line.text} mark={marks.get(line)} />
        </span>
      </div>
    ),
  );
}

/** Four columns: old number, old text, new number, new text. */
function SplitHunk({ lines }: { lines: DiffLine[] }) {
  const rows = useMemo(() => pairLines(lines), [lines]);
  const marks = useMemo(() => intraLineMarks(lines), [lines]);
  return rows.map((row, i) =>
    row.kind === "note" ? (
      <div key={i} className="split-row note">
        <span className="text">{row.text}</span>
      </div>
    ) : (
      <div key={i} className="split-row">
        <span className={`ln ${row.left?.kind ?? "empty"}`}>{row.left?.oldLine ?? ""}</span>
        <span className={`text ${row.left?.kind ?? "empty"}`}>
          {row.left && <LineText text={row.left.text} mark={marks.get(row.left)} />}
        </span>
        <span className={`ln ${row.right?.kind ?? "empty"}`}>{row.right?.newLine ?? ""}</span>
        <span className={`text ${row.right?.kind ?? "empty"}`}>
          {row.right && <LineText text={row.right.text} mark={marks.get(row.right)} />}
        </span>
      </div>
    ),
  );
}

/**
 * A line's text with the changed words marked. A long line shows only its
 * start and the text around each change until it is opened.
 */
function LineText({ text, mark }: { text: string; mark?: LineMark }) {
  const [open, setOpen] = useState(false);
  const parts = useMemo(() => {
    const segments: Segment[] = mark?.segments ?? [{ text, changed: false }];
    return open ? segments.map((s) => ({ kind: "text" as const, ...s })) : elide(segments);
  }, [open, mark, text]);
  if (!mark && parts.length === 1) return text;
  return (
    <>
      {parts.map((p, i) =>
        p.kind === "gap" ? (
          <button
            key={i}
            type="button"
            className={`gap${p.changed ? " changed" : ""}`}
            onClick={() => setOpen(true)}
            title="줄 전체 보기"
          >
            … {p.length.toLocaleString()}자 …
          </button>
        ) : p.changed ? (
          <mark
            key={i}
            className={`seg${p.text && p.text.trim() === "" ? " ws" : ""}`}
            title={p.text ? undefined : "다른 쪽에서 이 자리에 내용이 들어가거나 빠졌습니다"}
          >
            {p.text.replace(/\r/g, "␍")}
          </mark>
        ) : (
          p.text
        ),
      )}
      {mark?.eolOnly && <span className="eol-note">줄 끝 문자(EOL)만 다름</span>}
    </>
  );
}
