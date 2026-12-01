import { useEffect, useState, type ReactNode } from "react";
import { useQuery } from "@tanstack/react-query";
import { commands, type ChangeAction, type ChangedPath, type LogEntry } from "../../lib/bindings";
import { describeError, isCancelled, unwrap } from "../../lib/ipc";
import { formatDate } from "../../lib/format";
import { useServerAuth } from "../auth/ServerAuth";
import { DiffView } from "../diff/DiffView";
import { ConfirmDialog } from "../actions/ConfirmDialog";
import { BlameView, DetailTabs, type DetailTab } from "../blame/BlameView";

const ACTIONS: Record<ChangeAction, { code: string; label: string; tone: string }> = {
  added: { code: "A", label: "추가", tone: "added" },
  modified: { code: "M", label: "수정", tone: "modified" },
  deleted: { code: "D", label: "삭제", tone: "deleted" },
  replaced: { code: "R", label: "교체", tone: "modified" },
  unknown: { code: "?", label: "알 수 없음", tone: "unversioned" },
};

type Props = {
  root: string;
  repositoryRoot: string;
  entry: LogEntry;
  /** Repository path of the working copy (e.g. `/trunk`), stripped from displayed paths. */
  basePath: string;
  /** Undo this revision in the working copy, or why that is unavailable. */
  onRevert: ((entry: LogEntry, isMerge: boolean) => void) | string;
};

/** Message, changed paths and per-file diff of one revision. */
export function RevisionDetail({ root, repositoryRoot, entry, basePath, onRevert }: Props) {
  const withServerAuth = useServerAuth();
  const paths = entry.changedPaths;
  const [selected, setSelected] = useState<ChangedPath | null>(null);
  const [tab, setTab] = useState<DetailTab>("diff");

  // Show the first changed file right away.
  useEffect(() => {
    setSelected(paths.find((p) => p.kind !== "dir") ?? paths[0] ?? null);
  }, [paths]);

  const diff = useQuery({
    queryKey: ["revision-diff", root, entry.revision, selected?.path],
    queryFn: () =>
      withServerAuth(repositoryRoot, () => unwrap(commands.getRevisionDiff(root, entry.revision, selected!))),
    enabled: selected !== null && !(tab === "blame" && selected.kind !== "dir" && selected.action !== "deleted"),
    staleTime: Infinity, // a revision never changes
    refetchOnWindowFocus: false,
  });

  const blameDisabled = !selected
    ? undefined
    : selected.kind === "dir"
      ? "폴더는 Blame을 볼 수 없습니다"
      : selected.action === "deleted"
        ? "이 리비전에서 삭제된 파일입니다"
        : undefined;
  const showBlame = tab === "blame" && selected !== null && blameDisabled === undefined;
  const blame = useQuery({
    queryKey: ["blame-at", root, entry.revision, selected?.path],
    queryFn: () =>
      withServerAuth(repositoryRoot, () => unwrap(commands.blameAtRevision(root, selected!.path, entry.revision))),
    enabled: showBlame,
    staleTime: Infinity,
    refetchOnWindowFocus: false,
  });
  const tabs = <DetailTabs tab={showBlame ? "blame" : "diff"} onChange={setTab} blameDisabled={blameDisabled} />;
  const framed = (content: ReactNode) => (
    <div className="diff">
      <div className="diff-title">
        <span className="diff-path">{selected?.path.split("/").pop()}</span>
        {tabs}
      </div>
      {content}
    </div>
  );

  // A merge commit changes merge info on the branch root: list what it
  // merged (svn log -g), only for such revisions since it asks the server.
  const isMerge = paths.some((p) => p.path === (basePath || "/") && p.propMods);
  const merged = useQuery({
    queryKey: ["merged-revisions", root, entry.revision],
    queryFn: () => withServerAuth(repositoryRoot, () => unwrap(commands.getMergedRevisions(root, entry.revision))),
    enabled: isMerge,
    staleTime: Infinity,
    refetchOnWindowFocus: false,
  });
  const [confirmRevert, setConfirmRevert] = useState(false);

  const display = (p: string) => (basePath && p.startsWith(basePath + "/") ? p.slice(basePath.length + 1) : p);

  return (
    <div className="revision-detail">
      <div className="revision-info">
        <div className="revision-meta">
          <strong>r{entry.revision}</strong>
          <span>{entry.author ?? "(작성자 없음)"}</span>
          <span className="muted">{formatDate(entry.date)}</span>
        </div>
        <p className="revision-message">{entry.message || "(메시지 없음)"}</p>
        {isMerge && (
          <div className="merged-revisions">
            {merged.isPending ? (
              <span className="muted">병합된 리비전 확인 중…</span>
            ) : merged.isError ? (
              <span className="muted">병합된 리비전을 읽지 못했습니다: {describeError(merged.error)}</span>
            ) : merged.data && merged.data.length > 0 ? (
              <details>
                <summary>병합된 리비전 {merged.data.length}개</summary>
                <ul>
                  {merged.data.map((m) => (
                    <li key={m.revision}>
                      <strong>r{m.revision}</strong> <span className="muted">{m.author ?? ""}</span> {m.message.split("\n", 1)[0]}
                    </li>
                  ))}
                </ul>
              </details>
            ) : (
              <span className="muted">속성 변경 커밋 (병합된 리비전 없음)</span>
            )}
          </div>
        )}
        <div className="revision-actions">
          <button
            disabled={typeof onRevert === "string"}
            title={typeof onRevert === "string" ? onRevert : "이 리비전의 변경을 거꾸로 적용합니다 (커밋해야 반영)"}
            onClick={() => setConfirmRevert(true)}
          >
            이 리비전 되돌리기…
          </button>
        </div>
        <ul className="changed-paths">
          {paths.map((p) => {
            const a = ACTIONS[p.action];
            return (
              <li
                key={p.path}
                className={p === selected ? "selected" : undefined}
                onClick={() => setSelected(p)}
                title={`${a.label}: ${p.path}`}
              >
                <span className={`badge tone-${a.tone}`}>{a.code}</span>
                <span className="path">
                  {display(p.path)}
                  {p.kind === "dir" && "/"}
                </span>
                {p.copyFromPath && (
                  <span className="copy-from">
                    ← {p.copyFromPath}@{p.copyFromRevision}
                  </span>
                )}
              </li>
            );
          })}
        </ul>
      </div>
      <div className="revision-diff">
        {!selected ? null : showBlame ? (
          blame.isError ? (
            framed(<p className="error-text">{isCancelled(blame.error) ? "로그인이 필요합니다." : describeError(blame.error)}</p>)
          ) : blame.data ? (
            <BlameView blame={blame.data} actions={tabs} />
          ) : (
            framed(<p className="placeholder">Blame 불러오는 중…</p>)
          )
        ) : diff.isError ? (
          framed(<p className="error-text">{isCancelled(diff.error) ? "로그인이 필요합니다." : describeError(diff.error)}</p>)
        ) : diff.data ? (
          <DiffView
            diff={diff.data}
            actions={tabs}
            emptyMessage={
              selected.kind === "dir"
                ? "폴더 단위 변경입니다. 안의 파일 변경은 목록에서 각각 확인하세요."
                : undefined
            }
          />
        ) : (
          framed(<p className="placeholder">diff 불러오는 중…</p>)
        )}
      </div>
      {confirmRevert && typeof onRevert !== "string" && (
        <ConfirmDialog
          title={`r${entry.revision} 되돌리기`}
          message={
            `r${entry.revision}의 변경을 거꾸로 적용합니다. 워킹카피만 바뀌고, 커밋해야 서버에 반영됩니다. 로컬 변경이 없어야 하며 먼저 Update합니다.` +
            (isMerge ? " 병합 커밋을 되돌리면 병합 기록도 지워져, 다음 병합 때 같은 변경이 다시 들어옵니다." : "")
          }
          paths={paths.map((p) => display(p.path))}
          confirmLabel="되돌리기"
          danger
          onConfirm={() => {
            setConfirmRevert(false);
            onRevert(entry, isMerge);
          }}
          onClose={() => setConfirmRevert(false)}
        />
      )}
    </div>
  );
}
