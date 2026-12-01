import { useState, type ReactNode } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Channel } from "@tauri-apps/api/core";
import { commands, type FileStatus, type OperationProgress, type RemoteStatus, type WorkingCopyInfo } from "../../lib/bindings";
import { describeError, isCancelled, unwrap } from "../../lib/ipc";
import { useServerAuth } from "../auth/ServerAuth";
import { ConfirmDialog } from "./ConfirmDialog";
import { RemoteChangesDialog } from "./RemoteChangesDialog";
import { ChangelistDialog } from "./ChangelistDialog";
import { RenameDialog } from "./RenameDialog";

export type Notice = { text: string; error?: boolean };

type Busy = "update" | "checkRemote" | "revert" | "delete" | "add" | "ignore" | "cleanup" | "changelist" | "rename" | null;

/** Paths whose local changes svn can revert (everything but unversioned files). */
export function revertable(files: FileStatus[], paths: string[]): string[] {
  return paths.filter((p) => files.some((f) => f.path === p && f.item !== "unversioned"));
}

/** Paths svn can put in a changelist: versioned files (not folders, not the root). */
export function changelistable(files: FileStatus[], paths: string[]): string[] {
  return paths.filter((p) => files.some((f) => f.path === p && f.item !== "unversioned" && !f.isDir && p !== "."));
}

/** Names of the changelists in use, sorted. */
export function changelistNames(files: FileStatus[]): string[] {
  return [...new Set(files.flatMap((f) => (f.changelist ? [f.changelist] : [])))].sort((a, b) => a.localeCompare(b));
}

/** A missing path and an unversioned one among `paths`: a rename done outside svn. */
export function movePair(files: FileStatus[], paths: string[]): { missing: string; renamed: string } | null {
  if (paths.length !== 2) return null;
  const item = (p: string) => files.find((f) => f.path === p)?.item;
  const missing = paths.find((p) => item(p) === "missing");
  const renamed = paths.find((p) => item(p) === "unversioned");
  return missing && renamed ? { missing, renamed } : null;
}

export function unversioned(files: FileStatus[], paths: string[]): string[] {
  return paths.filter((p) => files.some((f) => f.path === p && f.item === "unversioned"));
}

/**
 * Working-copy commands with their confirmation dialogs and result notices.
 * Every action refreshes the status (and, where the revision can change, the
 * working-copy info and history).
 */
export function useWcActions(info: WorkingCopyInfo, setNotice: (n: Notice | null) => void) {
  const root = info.root;
  const queryClient = useQueryClient();
  const withServerAuth = useServerAuth();

  const [busy, setBusy] = useState<Busy>(null);
  const [progress, setProgress] = useState<OperationProgress | null>(null);
  const [operationId, setOperationId] = useState<string | null>(null);
  const [remote, setRemote] = useState<RemoteStatus | null>(null);
  const [showRemote, setShowRemote] = useState(false);
  const [renameFrom, setRenameFrom] = useState<string | null>(null);
  const [changelistFor, setChangelistFor] = useState<{ paths: string[]; existing: string[] } | null>(null);
  const [confirm, setConfirm] = useState<{ kind: "revert" | "delete"; paths: string[] } | null>(null);

  function refresh(revisionChanged = false) {
    void queryClient.invalidateQueries({ queryKey: ["status", root] });
    if (revisionChanged) {
      void queryClient.invalidateQueries({ queryKey: ["info", root] });
      void queryClient.invalidateQueries({ queryKey: ["log", root] });
    }
  }

  /** Runs `action` as the one operation in progress, reporting failures as a notice. */
  async function run<T>(kind: Busy, action: () => Promise<T>): Promise<T | undefined> {
    if (busy) return undefined;
    setBusy(kind);
    setNotice(null);
    try {
      return await action();
    } catch (e) {
      // A cancelled login or a cancelled update needs no message.
      if (!isCancelled(e)) setNotice({ text: describeError(e), error: true });
      return undefined;
    } finally {
      setBusy(null);
    }
  }

  async function update() {
    const id = crypto.randomUUID();
    const result = await run("update", async () => {
      setOperationId(id);
      setProgress(null);
      try {
        return await withServerAuth(info.repositoryRoot, () => {
          const channel = new Channel<OperationProgress>();
          channel.onmessage = setProgress;
          return unwrap(commands.updateWorkingCopy(root, id, channel));
        });
      } finally {
        setOperationId(null);
        setProgress(null);
        refresh(true);
      }
    });
    if (!result) return;
    setRemote(null);
    const parts: string[] = [];
    if (result.changed > 0) parts.push(`변경 ${result.changed}개`);
    if (result.restored > 0) parts.push(`복원 ${result.restored}개`);
    if (result.conflicts.length > 0) parts.push(`충돌 ${result.conflicts.length}개 (${result.conflicts.slice(0, 3).join(", ")})`);
    if (result.movesFollowed.length > 0) parts.push(`이름 바뀐 파일 ${result.movesFollowed.length}개는 svn이 따라가 합침`);
    const rev = result.revision != null ? `r${result.revision}` : "최신 리비전";
    setNotice(
      parts.length === 0
        ? { text: `이미 최신입니다 (${rev})` }
        : { text: `${rev}(으)로 업데이트: ${parts.join(", ")}`, error: result.conflicts.length > 0 },
    );
  }

  async function cancelUpdate() {
    if (operationId) await commands.cancelOperation(operationId);
  }

  async function checkRemote() {
    const result = await run("checkRemote", () =>
      withServerAuth(info.repositoryRoot, () => unwrap(commands.checkRemote(root))),
    );
    if (!result) return;
    setRemote(result);
    setShowRemote(true);
  }

  async function confirmed() {
    if (!confirm) return;
    const { kind, paths } = confirm;
    setConfirm(null);
    if (kind === "revert") {
      const ok = await run("revert", () => unwrap(commands.revertPaths(root, paths)));
      refresh();
      if (ok !== undefined) setNotice({ text: `${paths.length}개 항목을 되돌렸습니다` });
    } else {
      const ok = await run("delete", () => unwrap(commands.deletePaths(root, paths)));
      refresh();
      if (ok !== undefined) setNotice({ text: `${paths.length}개 항목을 휴지통으로 옮겼습니다. 버전 관리 중인 항목은 커밋하면 저장소에서 삭제됩니다` });
    }
  }

  async function add(paths: string[]) {
    const ok = await run("add", () => unwrap(commands.addPaths(root, paths)));
    refresh();
    if (ok !== undefined) setNotice({ text: `${paths.length}개 항목을 추가 예약했습니다. 커밋하면 저장소에 올라갑니다` });
  }

  async function ignore(path: string, byExtension: boolean) {
    const dir = await run("ignore", () => unwrap(commands.ignorePath(root, path, byExtension)));
    refresh();
    if (dir !== undefined) {
      setNotice({ text: `${dir === "" ? "최상위 폴더" : `'${dir}' 폴더`}의 svn:ignore에 추가했습니다. 이 폴더의 속성 변경도 커밋하세요` });
    }
  }

  /** Moves `paths` into changelist `name`, or out of their changelist when null. */
  async function setChangelist(paths: string[], name: string | null) {
    setChangelistFor(null);
    const n = await run("changelist", () => unwrap(commands.setChangelist(root, paths, name)));
    refresh();
    if (n !== undefined) {
      setNotice({ text: name ? `${n}개 파일을 변경 목록 '${name}'에 넣었습니다` : `${n}개 파일을 변경 목록에서 뺐습니다` });
    }
  }

  async function rename(from: string, to: string) {
    setRenameFrom(null);
    const ok = await run("rename", () => unwrap(commands.renamePath(root, from, to)));
    refresh();
    if (ok !== undefined) setNotice({ text: `'${from}' → '${to}' (이력 유지). 커밋하면 두 경로가 함께 반영됩니다` });
  }

  async function repairMove(missing: string, renamed: string) {
    const ok = await run("rename", () => unwrap(commands.repairMove(root, missing, renamed)));
    refresh();
    if (ok !== undefined) setNotice({ text: `'${missing}' → '${renamed}'을(를) 이동으로 표시했습니다 (이력 유지)` });
  }

  async function cleanup() {
    const ok = await run("cleanup", () => unwrap(commands.cleanup(root)));
    refresh();
    if (ok !== undefined) setNotice({ text: "Cleanup 완료" });
  }

  const dialogs: ReactNode = (
    <>
      {confirm && (
        <ConfirmDialog
          title={confirm.kind === "revert" ? "변경 되돌리기" : "휴지통으로 이동"}
          message={
            confirm.kind === "revert"
              ? "아래 항목의 로컬 변경을 버리고 마지막으로 받은 상태로 되돌립니다. 되돌린 변경은 복구할 수 없습니다."
              : "아래 항목을 휴지통으로 옮기고, 버전 관리 중인 항목은 저장소에서 삭제하도록 예약합니다. 커밋하기 전까지는 되돌리기로 복원할 수 있습니다."
          }
          paths={confirm.paths}
          confirmLabel={confirm.kind === "revert" ? "되돌리기" : "휴지통으로 이동"}
          danger
          onConfirm={() => void confirmed()}
          onClose={() => setConfirm(null)}
        />
      )}
      {renameFrom !== null && (
        <RenameDialog
          root={root}
          initialFrom={renameFrom}
          onRename={(from, to) => void rename(from, to)}
          onClose={() => setRenameFrom(null)}
        />
      )}
      {changelistFor && (
        <ChangelistDialog
          paths={changelistFor.paths}
          existing={changelistFor.existing}
          onMove={(name) => void setChangelist(changelistFor.paths, name)}
          onClose={() => setChangelistFor(null)}
        />
      )}
      {showRemote && remote && (
        <RemoteChangesDialog
          remote={remote}
          baseRevision={queryClient.getQueryData<WorkingCopyInfo>(["info", root])?.revision ?? info.revision}
          onUpdate={() => {
            setShowRemote(false);
            void update();
          }}
          onClose={() => setShowRemote(false)}
        />
      )}
    </>
  );

  return {
    busy,
    progress,
    /** Incoming changes found by the last Check Remote (cleared by Update). */
    incoming: remote?.changes.length ?? 0,
    update,
    cancelUpdate,
    checkRemote,
    requestRevert: (paths: string[]) => paths.length > 0 && setConfirm({ kind: "revert", paths }),
    requestDelete: (paths: string[]) => paths.length > 0 && setConfirm({ kind: "delete", paths }),
    add,
    ignore,
    cleanup,
    /** Opens the "move to changelist" dialog for the files among `paths`. */
    requestChangelist: (paths: string[], existing: string[]) => paths.length > 0 && setChangelistFor({ paths, existing }),
    setChangelist,
    /** A dialog of these actions is open (menu commands wait). */
    /** Opens the rename/move dialog (for `from`, or empty to pick one). */
    requestRename: (from: string) => setRenameFrom(from),
    repairMove,
    dialogOpen: confirm !== null || changelistFor !== null || showRemote || renameFrom !== null,
    dialogs,
  };
}
