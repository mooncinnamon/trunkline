import type { FileStatus, ItemStatus } from "../../lib/bindings";

const ITEM_LABELS: Record<ItemStatus, { code: string; label: string; tone: string }> = {
  modified: { code: "M", label: "수정됨", tone: "modified" },
  added: { code: "A", label: "추가됨", tone: "added" },
  deleted: { code: "D", label: "삭제됨", tone: "deleted" },
  replaced: { code: "R", label: "교체됨", tone: "modified" },
  conflicted: { code: "C", label: "충돌", tone: "conflict" },
  missing: { code: "!", label: "파일 없음", tone: "deleted" },
  unversioned: { code: "?", label: "버전 관리 안 됨", tone: "unversioned" },
  obstructed: { code: "~", label: "종류가 바뀜", tone: "conflict" },
  incomplete: { code: "!", label: "불완전", tone: "conflict" },
  merged: { code: "G", label: "병합됨", tone: "modified" },
  external: { code: "X", label: "외부 항목", tone: "unversioned" },
  ignored: { code: "I", label: "무시됨", tone: "unversioned" },
  normal: { code: " ", label: "", tone: "modified" },
  none: { code: " ", label: "", tone: "modified" },
  unknown: { code: "·", label: "알 수 없음", tone: "unversioned" },
};

export function statusBadge(s: FileStatus): { code: string; label: string; tone: string } {
  if (s.treeConflicted) return { code: "C", label: "트리 충돌", tone: "conflict" };
  if (s.props === "conflicted") return { code: "C", label: "속성 충돌", tone: "conflict" };
  const item = ITEM_LABELS[s.item];
  if (item.code === " " && s.props === "modified") return { code: "M", label: "속성 수정됨", tone: "modified" };
  return item;
}

export function isCommittable(s: FileStatus): boolean {
  return (
    !s.treeConflicted &&
    s.props !== "conflicted" &&
    s.item !== "conflicted" &&
    s.item !== "obstructed" &&
    s.item !== "incomplete"
  );
}

/** Paths `svn resolve` can fix: text, property or tree conflicts. */
export function isConflicted(s: FileStatus): boolean {
  return s.item === "conflicted" || s.props === "conflicted" || s.treeConflicted;
}
