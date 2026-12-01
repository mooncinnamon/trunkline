import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Channel } from "@tauri-apps/api/core";
import {
  commands,
  type BranchItem,
  type BranchKind,
  type FileStatus,
  type LogEntry,
  type OperationProgress,
  type WorkingCopyInfo,
} from "../../lib/bindings";
import { describeError, isCancelled, unwrap } from "../../lib/ipc";
import { useServerAuth } from "../auth/ServerAuth";
import type { Notice } from "../actions/useWcActions";

export type BranchOp = { label: string; progress: OperationProgress | null; cancel: () => void };

export function branchLabel(item: { kind: BranchKind; name: string }) {
  return item.kind === "trunk" ? "trunk" : item.kind === "tag" ? `태그 ${item.name}` : item.name;
}

/** Local changes that matter for switch/merge (unversioned files don't). */
export function localChanges(files: FileStatus[]) {
  return files.filter((f) => f.item !== "unversioned").length;
}

type Callbacks = {
  setNotice: (n: Notice | null) => void;
  /** After a merge: check every change and suggest a commit message. */
  onMerged: (message: string) => void;
};

/** Branch list plus switch, create and merge, with progress and notices. */
export function useBranches(info: WorkingCopyInfo, { setNotice, onMerged }: Callbacks) {
  const root = info.root;
  const queryClient = useQueryClient();
  const withServerAuth = useServerAuth();
  const [op, setOp] = useState<BranchOp | null>(null);

  const list = useQuery({
    queryKey: ["branches", root],
    queryFn: () => withServerAuth(info.repositoryRoot, () => unwrap(commands.listBranches(root))),
    staleTime: Infinity,
    refetchOnWindowFocus: false,
  });

  const layout = list.data?.layout ?? null;
  const items = list.data?.items ?? [];
  const current = layout
    ? items.find((i) => i.kind === layout.kind && (i.kind === "trunk" || i.name === layout.name))
    : undefined;
  /** Why switching/merging is unavailable, if it is. */
  const unavailable = !layout
    ? "이 워킹카피는 trunk/branches/tags 구조 안에 있지 않습니다."
    : layout.subpath
      ? `브랜치의 하위 폴더(${layout.subpath})만 받은 워킹카피라 전환·병합은 지원하지 않습니다.`
      : null;

  function refreshAll() {
    for (const key of ["status", "info", "log", "branches"]) {
      void queryClient.invalidateQueries({ queryKey: [key, root] });
    }
  }

  /** Runs a long operation with progress and a cancel button. */
  async function withProgress<T>(label: string, run: (id: string, channel: Channel<OperationProgress>) => Promise<T>) {
    const id = crypto.randomUUID();
    const channel = new Channel<OperationProgress>();
    channel.onmessage = (progress) => setOp((o) => (o ? { ...o, progress } : o));
    setOp({ label, progress: null, cancel: () => void commands.cancelOperation(id) });
    setNotice(null);
    try {
      return await withServerAuth(info.repositoryRoot, () => run(id, channel));
    } finally {
      setOp(null);
      refreshAll();
    }
  }

  function report(e: unknown) {
    if (!isCancelled(e)) setNotice({ text: describeError(e), error: true });
  }

  async function switchTo(item: BranchItem) {
    try {
      const r = await withProgress(`${branchLabel(item)}(으)로 전환 중…`, (id, ch) =>
        unwrap(commands.switchBranch(root, item.url, id, ch)),
      );
      const conflicts =
        (r.conflicts.length > 0 ? `, 충돌 ${r.conflicts.length}개 (${r.conflicts.slice(0, 3).join(", ")})` : "") +
        (r.movesFollowed.length > 0 ? `, 이름 바뀐 파일 ${r.movesFollowed.length}개는 svn이 따라가 합침` : "");
      setNotice({ text: `${branchLabel(item)}(으)로 전환했습니다 (r${r.revision ?? "?"}, 변경 ${r.changed}개${conflicts})`, error: r.conflicts.length > 0 });
    } catch (e) {
      report(e);
    }
  }

  /** Deletes branch or tag `item` on the server (it stays in the history). */
  async function remove(item: BranchItem, message: string) {
    setNotice(null);
    const rev = await withServerAuth(info.repositoryRoot, () => unwrap(commands.deleteBranch(root, item.kind, item.name, message)));
    await queryClient.invalidateQueries({ queryKey: ["branches", root] });
    const what = item.kind === "tag" ? "태그" : "브랜치";
    setNotice({
      text:
        rev != null
          ? `${what} ${item.name}을(를) 삭제했습니다 (r${rev}). 저장소 이력에는 남아 있어, r${rev - 1}에서 같은 이름으로 복사하면 되살릴 수 있습니다.`
          : `${what} ${item.name}을(를) 삭제했습니다.`,
    });
  }

  async function create(kind: BranchKind, name: string, fromWorkingRevision: boolean, message: string, switchAfter: boolean) {
    setNotice(null);
    const rev = await withServerAuth(info.repositoryRoot, () =>
      unwrap(commands.createBranch(root, kind, name, fromWorkingRevision, message)),
    );
    await queryClient.invalidateQueries({ queryKey: ["branches", root] });
    setNotice({ text: `${kind === "tag" ? "태그" : "브랜치"} ${name}을(를) 만들었습니다 (r${rev ?? "?"})` });
    if (switchAfter) {
      const fresh = queryClient.getQueryData<{ items: BranchItem[] }>(["branches", root]);
      const item = fresh?.items.find((i) => i.kind === kind && i.name === name);
      if (item) await switchTo(item);
    }
  }

  /** Merges everything not merged yet from `source`, or only `revisions`. */
  async function merge(source: BranchItem, revisions: number[] | null = null) {
    if (!current) return;
    try {
      const r = await withProgress(`${branchLabel(source)} 병합 중…`, (id, ch) =>
        unwrap(commands.mergeBranch(root, source.url, revisions, id, ch)),
      );
      if (!r.merged) {
        setNotice({ text: `병합 전 Update에서 충돌이 났습니다 (${r.conflicts.join(", ")}). 충돌을 해결한 뒤 다시 병합하세요.`, error: true });
        return;
      }
      const parts = [`변경 ${r.changed}개`];
      if (r.conflicts.length > 0) parts.push(`충돌 ${r.conflicts.length}개 (${r.conflicts.slice(0, 3).join(", ")})`);
      if (r.movesFollowed.length > 0) parts.push(`이름 바뀐 파일 ${r.movesFollowed.length}개는 svn이 따라가 합침`);
      let text = `${branchLabel(source)} → ${branchLabel(current)} 병합: ${parts.join(", ")}.`;
      text += r.interrupted
        ? ` 충돌 때문에 ${r.applied.length > 0 ? `${r.applied.join(", ")}까지만` : "일부 리비전만"} 병합됐습니다. 충돌을 해결하고 커밋한 뒤 다시 병합하면 나머지를 가져옵니다.`
        : r.conflicts.length > 0
          ? " 충돌을 해결한 뒤 커밋하세요."
          : " 변경을 모두 체크했습니다. 커밋하면 서버에 반영됩니다.";
      setNotice({ text, error: r.conflicts.length > 0 });
      const from = source.kind === "trunk" ? "trunk" : source.name;
      const into = current.kind === "trunk" ? "trunk" : current.name;
      // Stopped by a conflict: name only what svn merged before stopping.
      const revs = r.interrupted
        ? r.applied
        : revisions
          ? [...revisions].sort((a, b) => a - b).map((n) => `r${n}`)
          : [];
      const subject = revs.length > 0 ? `Merge ${revs.join(", ")} from ${from} into ${into}` : `Merge ${from} into ${into}`;
      onMerged(r.interrupted ? `${subject} (partial)` : subject);
    } catch (e) {
      report(e);
    }
  }

  /** Undoes `entry`'s changes in the working copy (to be committed). */
  async function revertRevision(entry: LogEntry, isMerge: boolean) {
    try {
      const r = await withProgress(`r${entry.revision} 되돌리는 중…`, (id, ch) =>
        unwrap(commands.revertRevision(root, entry.revision, id, ch)),
      );
      if (!r.merged) {
        setNotice({ text: `되돌리기 전 Update에서 충돌이 났습니다 (${r.conflicts.join(", ")}). 충돌을 해결한 뒤 다시 시도하세요.`, error: true });
        return;
      }
      const parts = [`변경 ${r.changed}개`];
      if (r.conflicts.length > 0) parts.push(`충돌 ${r.conflicts.length}개 (${r.conflicts.slice(0, 3).join(", ")})`);
      if (r.movesFollowed.length > 0) parts.push(`이름 바뀐 파일 ${r.movesFollowed.length}개는 svn이 따라가 합침`);
      let text = `r${entry.revision}의 변경을 되돌렸습니다: ${parts.join(", ")}.`;
      text += r.conflicts.length > 0 ? " 충돌을 해결한 뒤 커밋하세요." : " 변경을 모두 체크했습니다. 커밋하면 서버에 반영됩니다.";
      if (isMerge) text += " 병합 커밋을 되돌리면 병합 기록도 지워져, 다음 병합 때 같은 변경이 다시 들어옵니다.";
      setNotice({ text, error: r.conflicts.length > 0 });
      const subject = entry.message.split("\n", 1)[0].trim();
      onMerged(`Revert r${entry.revision}${subject ? `: ${subject}` : ""}`);
    } catch (e) {
      report(e);
    }
  }

  return { list, layout, items, current, unavailable, op, switchTo, create, remove, merge, revertRevision, report };
}
