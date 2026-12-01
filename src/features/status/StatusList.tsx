import { useMemo, type KeyboardEvent } from "react";
import type { FileStatus } from "../../lib/bindings";
import { isCommittable, isConflicted, statusBadge } from "./statusLabels";

type Props = {
  files: FileStatus[];
  checked: ReadonlySet<string>;
  selected: string | null;
  onToggle: (paths: string[], checked: boolean) => void;
  onSelect: (path: string) => void;
  onContextMenu: (path: string) => void;
  /** Takes the files of a changelist group out of the changelist. */
  onClearChangelist: (paths: string[]) => void;
};

/** Changed files with commit checkboxes, split into versioned changes and unversioned files. */
export function StatusList({ files, checked, selected, onToggle, onSelect, onContextMenu, onClearChangelist }: Props) {
  // Conflicts first, then changes outside any changelist, then one group
  // per changelist, then unversioned files.
  const groups = useMemo(() => {
    const conflicts = files.filter(isConflicted);
    const changes = files.filter((f) => f.item !== "unversioned" && !isConflicted(f));
    const unversioned = files.filter((f) => f.item === "unversioned");
    const names = [...new Set(changes.flatMap((f) => (f.changelist ? [f.changelist] : [])))].sort((a, b) => a.localeCompare(b));
    return [
      { key: "conflicts", title: "충돌", files: conflicts, changelist: null },
      { key: "changes", title: "변경된 파일", files: changes.filter((f) => !f.changelist), changelist: null },
      ...names.map((n) => ({ key: `cl:${n}`, title: `변경 목록: ${n}`, files: changes.filter((f) => f.changelist === n), changelist: n })),
      { key: "unversioned", title: "버전 관리 안 됨", files: unversioned, changelist: null },
    ].filter((g) => g.files.length > 0);
  }, [files]);

  const order = useMemo(() => groups.flatMap((g) => g.files), [groups]);

  function onKeyDown(e: KeyboardEvent) {
    if (order.length === 0) return;
    const index = order.findIndex((f) => f.path === selected);
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      const next = e.key === "ArrowDown" ? Math.min(index + 1, order.length - 1) : Math.max(index - 1, 0);
      onSelect(order[next].path);
    } else if (e.key === " " && index >= 0 && isCommittable(order[index])) {
      e.preventDefault();
      onToggle([order[index].path], !checked.has(order[index].path));
    }
  }

  if (files.length === 0) {
    return <p className="placeholder">변경된 파일이 없습니다.</p>;
  }

  return (
    <div className="status-list" tabIndex={0} onKeyDown={onKeyDown}>
      {groups.map((group) => {
        const committable = group.files.filter(isCommittable).map((f) => f.path);
        const allChecked = committable.length > 0 && committable.every((p) => checked.has(p));
        const someChecked = committable.some((p) => checked.has(p));
        return (
          <section key={group.key}>
            <label className={`group-header${group.changelist ? " changelist" : ""}`}>
              <input
                type="checkbox"
                checked={allChecked}
                ref={(el) => {
                  if (el) el.indeterminate = someChecked && !allChecked;
                }}
                disabled={committable.length === 0}
                onChange={(e) => onToggle(committable, e.target.checked)}
              />
              {group.title} <span className="count">{group.files.length}</span>
              {group.changelist && (
                <button
                  className="link-button"
                  title="이 목록의 파일을 변경 목록에서 뺍니다 (변경 내용은 그대로)"
                  onClick={(e) => {
                    e.preventDefault();
                    onClearChangelist(group.files.map((f) => f.path));
                  }}
                >
                  목록 해제
                </button>
              )}
            </label>
            <ul>
              {group.files.map((f) => {
                const badge = statusBadge(f);
                const canCommit = isCommittable(f);
                return (
                  <li
                    key={f.path}
                    className={f.path === selected ? "selected" : undefined}
                    onClick={() => onSelect(f.path)}
                    onContextMenu={(e) => {
                      e.preventDefault();
                      onContextMenu(f.path);
                    }}
                    title={badge.label}
                  >
                    <input
                      type="checkbox"
                      checked={checked.has(f.path)}
                      disabled={!canCommit}
                      onClick={(e) => e.stopPropagation()}
                      onChange={(e) => onToggle([f.path], e.target.checked)}
                    />
                    <span className={`badge tone-${badge.tone}`}>{badge.code}</span>
                    <span className="path">
                      {f.path === "." ? "(최상위 폴더 속성)" : f.path}
                      {f.isDir && f.path !== "." && "/"}
                      {f.movedFrom && <span className="moved"> ← {f.movedFrom}</span>}
                      {f.movedTo && <span className="moved"> → {f.movedTo}</span>}
                    </span>
                  </li>
                );
              })}
            </ul>
          </section>
        );
      })}
    </div>
  );
}
