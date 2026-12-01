import { displayUrl } from "../../lib/format";
import type { BranchItem } from "../../lib/bindings";
import { describeError, isCancelled } from "../../lib/ipc";
import type { useBranches } from "./useBranches";

type Props = {
  branches: ReturnType<typeof useBranches>;
  selected: string | null;
  busy: boolean;
  onSelect: (url: string | null) => void;
  onSwitch: (target: BranchItem) => void;
  onMerge: (source: BranchItem) => void;
  onDelete: (target: BranchItem) => void;
};

/**
 * BRANCHES and TAGS in the sidebar. Clicking an entry shows its actions
 * under it; double-clicking switches to it.
 */
export function BranchSidebar({ branches, selected, busy, onSelect, onSwitch, onMerge, onDelete }: Props) {
  const { list, items, current, unavailable } = branches;
  const branchItems = items.filter((i) => i.kind !== "tag");
  const tagItems = items.filter((i) => i.kind === "tag");

  function row(item: BranchItem) {
    const isCurrent = current?.url === item.url;
    const isSelected = selected === item.url;
    return (
      <li
        key={item.url}
        className={`branch-row${isCurrent ? " current" : ""}${isSelected ? " active" : ""}`}
        title={`${displayUrl(item.url)}${item.revision != null ? `\n마지막 변경 r${item.revision}${item.author ? ` · ${item.author}` : ""}` : ""}`}
        onClick={() => onSelect(isSelected ? null : item.url)}
        onDoubleClick={() => !isCurrent && !busy && !unavailable && onSwitch(item)}
      >
        <span className="branch-name">
          {isCurrent && <span className="current-dot">●</span>}
          {item.name}
        </span>
        {isSelected && !isCurrent && (
          <span className="branch-actions" onClick={(e) => e.stopPropagation()}>
            <button disabled={busy || unavailable !== null} onClick={() => onSwitch(item)} title={unavailable ?? undefined}>
              전환
            </button>
            <button
              disabled={busy || unavailable !== null || !current}
              onClick={() => onMerge(item)}
              title={unavailable ?? `${item.name}의 변경을 이 워킹카피로 병합`}
            >
              여기로 병합
            </button>
            {item.kind !== "trunk" && (
              <button disabled={busy} onClick={() => onDelete(item)} title={`${item.name}을(를) 서버에서 삭제`}>
                삭제…
              </button>
            )}
          </span>
        )}
      </li>
    );
  }

  const header = (title: string) => (
    <h2 className="branch-header">
      {title}
      {title === "BRANCHES" && (
        <button className="link-button" onClick={() => void list.refetch()} disabled={list.isFetching} title="목록 새로고침">
          {list.isFetching ? "…" : "↻"}
        </button>
      )}
    </h2>
  );

  return (
    <>
      {header("BRANCHES")}
      {list.isPending ? (
        <p className="sidebar-note">불러오는 중…</p>
      ) : list.isError ? (
        <p className="sidebar-note">
          {isCancelled(list.error) ? "서버 로그인이 필요합니다." : describeError(list.error)}{" "}
          <button className="link-button" onClick={() => void list.refetch()}>
            다시 시도
          </button>
        </p>
      ) : !branches.layout ? (
        <p className="sidebar-note">{unavailable}</p>
      ) : (
        <ul>{branchItems.map(row)}</ul>
      )}
      {header("TAGS")}
      {list.isSuccess && branches.layout && (tagItems.length > 0 ? <ul>{tagItems.map(row)}</ul> : <p className="sidebar-note">태그 없음</p>)}
      {list.isSuccess && branches.layout?.subpath && <p className="sidebar-note">{unavailable}</p>}
    </>
  );
}
