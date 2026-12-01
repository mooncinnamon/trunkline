import type { ReactNode } from "react";
import type { Blame } from "../../lib/bindings";
import { formatDate } from "../../lib/format";

export type DetailTab = "diff" | "blame";

/** Diff / Blame switch shown in the detail pane's title bar. */
export function DetailTabs({ tab, onChange, blameDisabled }: { tab: DetailTab; onChange: (t: DetailTab) => void; blameDisabled?: string }) {
  return (
    <span className="segmented" role="tablist">
      <button className={tab === "diff" ? "on" : undefined} onClick={() => onChange("diff")}>
        Diff
      </button>
      <button
        className={tab === "blame" ? "on" : undefined}
        onClick={() => onChange("blame")}
        disabled={blameDisabled !== undefined}
        title={blameDisabled ?? "줄마다 마지막으로 바꾼 리비전과 작성자"}
      >
        Blame
      </button>
    </span>
  );
}

/** Line-by-line author view. A revision's details show on its first line only. */
export function BlameView({ blame, actions }: { blame: Blame; actions?: ReactNode }) {
  const notice = blame.binary
    ? "바이너리 파일이라 줄 단위 정보가 없습니다."
    : blame.tooLarge
      ? "파일이 너무 커서(4MB 초과) Blame을 표시하지 않습니다."
      : blame.lines.length === 0
        ? "빈 파일입니다."
        : null;

  return (
    <div className="diff blame">
      <div className="diff-title">
        <span className="diff-path">{blame.path}</span>
        {actions}
      </div>
      {blame.outOfDate && <p className="diff-notice warn-text">불러오는 동안 파일이 바뀌어 줄이 어긋날 수 있습니다. 다시 열어 주세요.</p>}
      {notice && <p className="diff-notice">{notice}</p>}
      {blame.lines.map((l, i) => {
        const first = i === 0 || blame.lines[i - 1].revision !== l.revision;
        return (
          <div key={l.line} className={`blame-row${first ? " first" : ""}${l.revision == null ? " local" : ""}`}>
            <span className="blame-meta" title={l.revision != null ? `r${l.revision} · ${l.author ?? ""} · ${formatDate(l.date)}` : "커밋하지 않은 로컬 변경"}>
              {first &&
                (l.revision == null ? (
                  <span className="blame-rev">로컬</span>
                ) : (
                  <>
                    <span className="blame-rev">r{l.revision}</span>
                    <span className="blame-author">{l.author ?? ""}</span>
                    <span className="blame-date">{formatDate(l.date).split(" ")[0]}</span>
                  </>
                ))}
            </span>
            <span className="ln">{l.line}</span>
            <span className="text">{l.text}</span>
          </div>
        );
      })}
    </div>
  );
}
