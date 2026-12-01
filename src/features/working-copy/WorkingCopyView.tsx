import { displayUrl } from "../../lib/format";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { commands, events, type WorkingCopyInfo } from "../../lib/bindings";
import { describeError, isCancelled, unwrap } from "../../lib/ipc";
import { useServerAuth } from "../auth/ServerAuth";
import { StatusList } from "../status/StatusList";
import { DiffView } from "../diff/DiffView";
import { BlameView, DetailTabs, type DetailTab } from "../blame/BlameView";
import { CommitPanel } from "../commit/CommitPanel";
import { HistoryView } from "../history/HistoryView";
import { changelistNames, changelistable, movePair, revertable, useWcActions, type Notice } from "../actions/useWcActions";
import { showStatusMenu } from "../actions/statusMenu";
import { ConflictPanel } from "../conflicts/ConflictPanel";
import { isCommittable, isConflicted } from "../status/statusLabels";
import { localChanges, useBranches, type BranchOp } from "../branches/useBranches";
import { BranchSidebar } from "../branches/BranchSidebar";
import { CreateBranchDialog, DeleteBranchDialog, MergeDialog, SwitchDialog } from "../branches/BranchDialogs";
import type { BranchItem } from "../../lib/bindings";
import { useMenuCommand } from "../../lib/menu";
import { getPrefs, setPref } from "../../lib/prefs";
import { unversioned } from "../actions/useWcActions";

type PanesProps = {
  info: WorkingCopyInfo;
  toolbarSlot: HTMLElement | null;
  notice: Notice | null;
  setNotice: (n: Notice | null) => void;
  /** Switch/merge in progress (run from the sidebar or toolbar). */
  branchOp: BranchOp | null;
  /** Set after a merge: check all changes once the status shows them. */
  checkAllAfter: number;
  suggestedMessage: string;
};

function StatusPanes({ info, toolbarSlot, notice, setNotice, branchOp, checkAllAfter, suggestedMessage }: PanesProps) {
  const root = info.root;
  const queryClient = useQueryClient();
  const withServerAuth = useServerAuth();
  const commitBox = useRef<HTMLTextAreaElement>(null);

  const [checked, setChecked] = useState<Set<string>>(new Set());
  const [selected, setSelected] = useState<string | null>(null);
  const actions = useWcActions(info, setNotice);

  const status = useQuery({
    queryKey: ["status", root],
    queryFn: () => unwrap(commands.getStatus(root)),
  });

  // Refresh when files change outside the app (editor saves, terminal svn).
  useEffect(() => {
    void commands.watchWorkingCopy(root);
    const unlisten = events.workingCopyChanged.listen((e) => {
      if (e.payload.root !== root) return;
      // cancelRefetch: false — a burst of events must not restart a running status.
      void queryClient.invalidateQueries({ queryKey: ["status", root] }, { cancelRefetch: false });
      void queryClient.invalidateQueries({ queryKey: ["info", root] }, { cancelRefetch: false });
    });
    return () => void unlisten.then((f) => f());
  }, [root, queryClient]);
  const files = useMemo(() => status.data ?? [], [status.data]);
  const selectedFile = files.find((f) => f.path === selected) ?? null;

  // Drop checks and selection for files that no longer have changes.
  useEffect(() => {
    const present = new Set(files.map((f) => f.path));
    setChecked((prev) => {
      const next = new Set([...prev].filter((p) => present.has(p)));
      return next.size === prev.size ? prev : next;
    });
    setSelected((prev) => (prev && present.has(prev) ? prev : null));
  }, [files]);

  // After a merge, check every change (the root's merge info included) once
  // a status newer than the merge has arrived.
  const appliedCheckAll = useRef(0);
  useEffect(() => {
    if (checkAllAfter > appliedCheckAll.current && status.dataUpdatedAt > checkAllAfter && !status.isFetching) {
      appliedCheckAll.current = checkAllAfter;
      setChecked(new Set(files.filter((f) => f.item !== "unversioned" && isCommittable(f)).map((f) => f.path)));
    }
  }, [checkAllAfter, status.dataUpdatedAt, status.isFetching, files]);
  const rootUnchecked = checked.size > 0 && files.some((f) => f.path === ".") && !checked.has(".");

  const [detailTab, setDetailTab] = useState<DetailTab>("diff");
  const blameDisabled = !selectedFile
    ? undefined
    : selectedFile.isDir
      ? "폴더는 Blame을 볼 수 없습니다"
      : selectedFile.item === "unversioned" || selectedFile.item === "added"
        ? "아직 커밋하지 않은 파일입니다"
        : selectedFile.item === "deleted" || selectedFile.item === "missing"
          ? "작업 폴더에 파일이 없습니다"
          : undefined;
  const showBlame = detailTab === "blame" && selectedFile !== null && blameDisabled === undefined;
  const blame = useQuery({
    queryKey: ["blame", root, selected, status.dataUpdatedAt],
    queryFn: () => withServerAuth(info.repositoryRoot, () => unwrap(commands.blameFile(root, selected!))),
    enabled: showBlame,
    refetchOnWindowFocus: false,
  });
  const tabs = <DetailTabs tab={showBlame ? "blame" : "diff"} onChange={setDetailTab} blameDisabled={blameDisabled} />;
  /** Loading and error states keep the title bar, so the tabs stay reachable. */
  const framed = (content: ReactNode) => (
    <div className="diff">
      <div className="diff-title">
        <span className="diff-path">{selected}</span>
        {tabs}
      </div>
      {content}
    </div>
  );

  const diff = useQuery({
    // dataUpdatedAt: refetch the diff whenever the status is refreshed.
    queryKey: ["diff", root, selected, status.dataUpdatedAt],
    queryFn: () => unwrap(commands.getDiff(root, selected!)),
    enabled: selectedFile !== null && !showBlame,
  });

  const commit = useMutation({
    mutationFn: (message: string) =>
      withServerAuth(info.repositoryRoot, () => unwrap(commands.commit(root, [...checked], message))),
    onSuccess: (result) => {
      setNotice({ text: result.revision != null ? `r${result.revision} 커밋 완료` : "커밋할 변경이 없었습니다" });
      setChecked(new Set());
    },
    onSettled: () => {
      void queryClient.invalidateQueries({ queryKey: ["status", root] });
      void queryClient.invalidateQueries({ queryKey: ["log", root] });
    },
  });

  /** Checked files, or the selected one when nothing is checked. */
  const conflictCount = files.filter(isConflicted).length;
  const targets = checked.size > 0 ? [...checked] : selected ? [selected] : [];
  const toRevert = revertable(files, targets);
  const toList = changelistable(files, targets);

  // Menu bar commands act on the checked files, or the selected one.
  const idle = actions.busy === null && branchOp === null;
  const single = targets.length === 1 ? targets[0] : null;
  useMenuCommand("refresh", () => void status.refetch());
  useMenuCommand("toggle-blame", () => setDetailTab((t) => (t === "blame" ? "diff" : "blame")));
  useMenuCommand("toggle-diff-mode", () => setPref("diffMode", getPrefs().diffMode === "split" ? "unified" : "split"));
  useMenuCommand("update", () => idle && void actions.update());
  useMenuCommand("check-remote", () => idle && void actions.checkRemote());
  useMenuCommand("commit", () => commitBox.current?.focus());
  useMenuCommand("add", () => idle && unversioned(files, targets).length > 0 && void actions.add(unversioned(files, targets)));
  useMenuCommand("ignore", () => idle && single && unversioned(files, [single]).length > 0 && void actions.ignore(single, false));
  useMenuCommand("ignore-ext", () => idle && single && /\.[^./]+$/.test(single) && unversioned(files, [single]).length > 0 && void actions.ignore(single, true));
  useMenuCommand("changelist", () => idle && actions.requestChangelist(toList, changelistNames(files)));
  useMenuCommand("revert", () => idle && actions.requestRevert(toRevert));
  useMenuCommand("delete", () => idle && actions.requestDelete(targets));
  useMenuCommand("cleanup", () => idle && void actions.cleanup());
  useMenuCommand("rename", () => idle && actions.requestRename(single && single !== "." ? single : ""));
  useMenuCommand("repair-move", () => {
    const pair = movePair(files, targets);
    if (!idle) return;
    if (pair) void actions.repairMove(pair.missing, pair.renamed);
    else setNotice({ text: "사라진 파일(!) 하나와 새 파일(?) 하나를 함께 체크한 뒤 사용하세요", error: true });
  });

  function openMenu(path: string) {
    // Right-clicking a checked file acts on all checked files.
    const paths = checked.has(path) ? [...checked] : [path];
    if (!checked.has(path)) setSelected(path);
    void showStatusMenu(root, files, paths, actions);
  }

  function toggle(paths: string[], on: boolean) {
    setChecked((prev) => {
      const next = new Set(prev);
      for (const p of paths) (on ? next.add(p) : next.delete(p));
      return next;
    });
  }

  return (
    <>

      <main className="content">
        <div className="content-header">
          <span>파일 상태</span>
          <button
            onClick={() => actions.requestChangelist(toList, changelistNames(files))}
            disabled={actions.busy !== null || toList.length === 0}
            title="체크한 파일(없으면 선택한 파일)을 변경 목록으로 묶습니다"
          >
            변경 목록…
          </button>
          <button onClick={() => void status.refetch()} disabled={status.isFetching}>
            {status.isFetching ? "새로고침 중…" : "새로고침"}
          </button>
        </div>
        {conflictCount > 0 && (
          <div className="conflict-banner">
            충돌 {conflictCount}개 — 해결하기 전에는 그 파일을 커밋할 수 없습니다. 다른 파일은 커밋할 수 있습니다.
          </div>
        )}
        <div className="content-body">
          {status.isError ? (
            <p className="error-text">{describeError(status.error)}</p>
          ) : status.isPending ? (
            <p className="placeholder">상태 확인 중…</p>
          ) : (
            <StatusList
              files={files}
              checked={checked}
              selected={selected}
              onToggle={toggle}
              onSelect={setSelected}
              onContextMenu={openMenu}
              onClearChangelist={(paths) => void actions.setChangelist(paths, null)}
            />
          )}
        </div>
        {branchOp && (
          <div className="notice progress">
            <span className="progress-text">
              {branchOp.label}
              {branchOp.progress && ` ${branchOp.progress.files}개 · ${branchOp.progress.current}`}
            </span>
            <button onClick={branchOp.cancel}>취소</button>
          </div>
        )}
        {actions.busy === "update" && (
          <div className="notice progress">
            <span className="progress-text">
              업데이트 중…{actions.progress && ` ${actions.progress.files}개 · ${actions.progress.current}`}
            </span>
            <button onClick={() => void actions.cancelUpdate()}>취소</button>
          </div>
        )}
        {notice && (
          <div className={`notice${notice.error ? " error" : ""}`} onClick={() => setNotice(null)} title="클릭하면 닫힘">
            {notice.text}
          </div>
        )}
        <CommitPanel
          ref={commitBox}
          suggestedMessage={suggestedMessage}
          warning={rootUnchecked ? "최상위 폴더(.)의 속성 변경이 체크되지 않았습니다. 병합 정보라면 함께 커밋해야 같은 변경이 다시 병합되지 않습니다." : null}
          checkedCount={checked.size}
          pending={commit.isPending}
          error={commit.isError && !isCancelled(commit.error) ? describeError(commit.error) : null}
          onCommit={async (message) => {
            setNotice(null);
            try {
              await commit.mutateAsync(message);
              return true;
            } catch {
              return false;
            }
          }}
        />
      </main>

      <aside className="detail">
        {selectedFile && isConflicted(selectedFile) && (
          <ConflictPanel
            key={selectedFile.path}
            root={root}
            repositoryRoot={info.repositoryRoot}
            path={selectedFile.path}
            refreshKey={status.dataUpdatedAt}
            onResolved={(text) => {
              setNotice({ text });
              // A resolved file is ready to commit (with the rest of the merge).
              const path = selectedFile.path;
              setChecked((prev) => new Set(prev).add(path));
            }}
          />
        )}
        {!selectedFile ? (
          <p className="placeholder">파일을 선택하면 diff가 표시됩니다.</p>
        ) : showBlame ? (
          blame.isError ? (
            framed(<p className="error-text">{isCancelled(blame.error) ? "서버 로그인이 필요합니다." : describeError(blame.error)}</p>)
          ) : blame.data ? (
            <BlameView blame={blame.data} actions={tabs} />
          ) : (
            framed(<p className="placeholder">Blame 불러오는 중… (서버에서 기록을 읽습니다)</p>)
          )
        ) : diff.isError ? (
          framed(<p className="error-text">{describeError(diff.error)}</p>)
        ) : diff.data ? (
          <DiffView
            diff={diff.data}
            actions={tabs}
            emptyMessage={
              selectedFile.isDir && selectedFile.item === "unversioned"
                ? "새 폴더입니다. 커밋하면 폴더 안의 파일이 모두 추가됩니다."
                : undefined
            }
          />
        ) : (
          framed(<p className="placeholder">diff 불러오는 중…</p>)
        )}
      </aside>

      {actions.dialogs}
      {toolbarSlot &&
        createPortal(
          <>
            <button onClick={() => void actions.update()} disabled={actions.busy !== null} title="서버의 최신 변경을 받습니다">
              {actions.busy === "update" ? "Update 중…" : "Update"}
              {actions.incoming > 0 && actions.busy !== "update" && <span className="count-badge">{actions.incoming}</span>}
            </button>
            <button onClick={() => void actions.checkRemote()} disabled={actions.busy !== null} title="받을 변경이 있는지 서버에 확인합니다">
              {actions.busy === "checkRemote" ? "확인 중…" : "Check Remote"}
            </button>
            <button
              onClick={() => actions.requestRevert(toRevert)}
              disabled={actions.busy !== null || toRevert.length === 0}
              title="체크한 파일(없으면 선택한 파일)의 로컬 변경을 버립니다"
            >
              Revert
            </button>
            <button onClick={() => void actions.cleanup()} disabled={actions.busy !== null} title="중단된 작업의 잠금을 풉니다 (svn cleanup)">
              {actions.busy === "cleanup" ? "Cleanup 중…" : "Cleanup"}
            </button>
          </>,
          toolbarSlot,
        )}
    </>
  );
}

type View = "status" | "history";
type BranchDialog =
  | { kind: "create" }
  | { kind: "switch"; target: BranchItem }
  | { kind: "merge"; source: BranchItem | null }
  | { kind: "delete"; target: BranchItem };

/**
 * Sidebar plus the selected view. Both views stay mounted once shown, so
 * switching keeps checkboxes, the commit message and the history position.
 */
export function WorkingCopyView({ info: opened, toolbarSlot }: { info: WorkingCopyInfo; toolbarSlot: HTMLElement | null }) {
  const root = opened.root;
  // Switch changes the URL, Update the revision: always use fresh info.
  const infoQuery = useQuery({
    queryKey: ["info", root],
    queryFn: () => unwrap(commands.getWorkingCopyInfo(root)),
    initialData: opened,
  });
  const info = infoQuery.data ?? opened;
  const status = useQuery({ queryKey: ["status", root], queryFn: () => unwrap(commands.getStatus(root)) });
  const files = status.data ?? [];

  const [view, setView] = useState<View>("status");
  const [historyShown, setHistoryShown] = useState(false);
  const [notice, setNotice] = useState<Notice | null>(null);
  const [checkAllAfter, setCheckAllAfter] = useState(0);
  const [suggestedMessage, setSuggestedMessage] = useState("");
  const [dialog, setDialog] = useState<BranchDialog | null>(null);
  const [selectedBranch, setSelectedBranch] = useState<string | null>(null);

  const branches = useBranches(info, {
    setNotice,
    onMerged: (message) => {
      setCheckAllAfter(Date.now());
      setSuggestedMessage(message);
    },
  });
  const busy = branches.op !== null;
  const selectedItem = branches.items.find((i) => i.url === selectedBranch) ?? null;

  function show(v: View) {
    setView(v);
    if (v === "history") setHistoryShown(true);
  }

  useMenuCommand("view-status", () => show("status"));
  useMenuCommand("view-history", () => show("history"));
  useMenuCommand("branch", () => !busy && branches.layout && setDialog({ kind: "create" }));
  useMenuCommand("merge", () => !busy && branches.unavailable === null && branches.current && setDialog({ kind: "merge", source: selectedItem }));
  useMenuCommand("delete-branch", () => !busy && requestDelete(selectedItem));

  /** Opens the delete dialog, or says why `target` cannot be deleted. */
  function requestDelete(target: BranchItem | null) {
    if (!target) {
      setNotice({ text: "사이드바에서 삭제할 브랜치나 태그를 먼저 고르세요", error: true });
    } else if (target.kind === "trunk") {
      setNotice({ text: "trunk는 삭제할 수 없습니다", error: true });
    } else if (target.url === branches.current?.url) {
      setNotice({ text: "워킹카피가 이 브랜치에 있습니다. 다른 브랜치로 전환한 뒤 삭제하세요", error: true });
    } else {
      setDialog({ kind: "delete", target });
    }
  }

  return (
    <div className="panes">
      <nav className="sidebar">
        <div className="wc-name" title={info.root}>
          {info.root.split("/").pop()}
        </div>
        <div className="wc-url" title={displayUrl(info.url)}>
          {displayUrl(info.relativeUrl)}
        </div>
        <h2>WORKSPACE</h2>
        <ul>
          <li className={view === "status" ? "active" : undefined} onClick={() => show("status")}>
            File Status
          </li>
          <li className={view === "history" ? "active" : undefined} onClick={() => show("history")}>
            History
          </li>
        </ul>
        <BranchSidebar
          branches={branches}
          selected={selectedBranch}
          busy={busy}
          onSelect={setSelectedBranch}
          onSwitch={(target) => setDialog({ kind: "switch", target })}
          onMerge={(source) => setDialog({ kind: "merge", source })}
          onDelete={(target) => requestDelete(target)}
        />
      </nav>
      <div style={{ display: view === "status" ? "contents" : "none" }}>
        <StatusPanes
          info={info}
          toolbarSlot={toolbarSlot}
          notice={notice}
          setNotice={setNotice}
          branchOp={branches.op}
          checkAllAfter={checkAllAfter}
          suggestedMessage={suggestedMessage}
        />
      </div>
      {historyShown && (
        <div style={{ display: view === "history" ? "contents" : "none" }}>
          <HistoryView
            info={info}
            onRevert={
              busy
                ? "다른 작업이 진행 중입니다"
                : localChanges(files) > 0
                  ? `로컬 변경 ${localChanges(files)}개가 있습니다. 커밋하거나 되돌린 뒤 사용하세요.`
                  : (entry, isMerge) => {
                      setView("status");
                      void branches.revertRevision(entry, isMerge);
                    }
            }
          />
        </div>
      )}

      {toolbarSlot &&
        createPortal(
          <>
            <button
              onClick={() => setDialog({ kind: "create" })}
              disabled={busy || !branches.layout}
              title={branches.layout ? "브랜치나 태그를 만듭니다" : (branches.unavailable ?? "")}
            >
              Branch
            </button>
            <button
              onClick={() => setDialog({ kind: "merge", source: selectedItem })}
              disabled={busy || branches.unavailable !== null || !branches.current}
              title={branches.unavailable ?? "다른 브랜치의 변경을 이 워킹카피로 병합합니다"}
            >
              Merge
            </button>
          </>,
          toolbarSlot,
        )}

      {dialog?.kind === "delete" && (
        <DeleteBranchDialog
          root={root}
          info={info}
          target={dialog.target}
          current={branches.current}
          onDelete={async (message) => {
            await branches.remove(dialog.target, message);
            setSelectedBranch(null);
          }}
          onClose={() => setDialog(null)}
        />
      )}
      {dialog?.kind === "create" && (
        <CreateBranchDialog
          info={info}
          current={branches.current}
          onCreate={branches.create}
          onClose={() => setDialog(null)}
        />
      )}
      {dialog?.kind === "switch" && (
        <SwitchDialog
          target={dialog.target}
          current={branches.current}
          changes={localChanges(files)}
          onConfirm={() => {
            const target = dialog.target;
            setDialog(null);
            void branches.switchTo(target);
          }}
          onClose={() => setDialog(null)}
        />
      )}
      {dialog?.kind === "merge" && branches.current && (
        <MergeDialog
          info={info}
          items={branches.items}
          current={branches.current}
          initialSource={dialog.source}
          changes={localChanges(files)}
          onMerge={(source, revisions) => {
            setDialog(null);
            setView("status");
            void branches.merge(source, revisions);
          }}
          onClose={() => setDialog(null)}
        />
      )}
    </div>
  );
}
