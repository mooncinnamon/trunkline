import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Modal } from "../../components/Modal";
import { commands, type BranchItem, type BranchKind, type WorkingCopyInfo } from "../../lib/bindings";
import { describeError, isCancelled, unwrap } from "../../lib/ipc";
import { firstLine, formatDate } from "../../lib/format";
import { useServerAuth } from "../auth/ServerAuth";
import { branchLabel } from "./useBranches";

export function SwitchDialog({
  target,
  current,
  changes,
  onConfirm,
  onClose,
}: {
  target: BranchItem;
  current: BranchItem | undefined;
  changes: number;
  onConfirm: () => void;
  onClose: () => void;
}) {
  return (
    <Modal
      title="전환"
      onClose={onClose}
      footer={
        <>
          <button onClick={onClose}>취소</button>
          <button className="primary" onClick={onConfirm} autoFocus>
            전환
          </button>
        </>
      }
    >
      <p>
        워킹카피를 {current ? branchLabel(current) : "현재 위치"}에서 <b>{branchLabel(target)}</b>(으)로 전환합니다.
      </p>
      {changes > 0 && <p className="warn-text">로컬 변경 {changes}개는 그대로 따라갑니다. 대상과 겹치면 충돌이 날 수 있습니다.</p>}
      {target.kind === "tag" && <p className="warn-text">태그는 특정 시점의 기록이라 보통 수정·커밋하지 않습니다.</p>}
    </Modal>
  );
}

/**
 * Confirms deleting a branch or tag. For a branch, lists the revisions not
 * merged into the working copy's branch yet; deleting anyway needs a tick.
 */
export function DeleteBranchDialog({
  root,
  info,
  target,
  current,
  onDelete,
  onClose,
}: {
  root: string;
  info: WorkingCopyInfo;
  target: BranchItem;
  current: BranchItem | undefined;
  onDelete: (message: string) => Promise<void>;
  onClose: () => void;
}) {
  const withServerAuth = useServerAuth();
  const isTag = target.kind === "tag";
  const unmerged = useQuery({
    queryKey: ["mergePreview", root, target.url],
    queryFn: () => withServerAuth(info.repositoryRoot, () => unwrap(commands.mergePreview(root, target.url))),
    enabled: !isTag && current !== undefined,
    retry: false,
  });
  const [message, setMessage] = useState("");
  const [force, setForce] = useState(false);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const what = isTag ? "태그" : "브랜치";
  const into = current ? branchLabel(current) : "현재 위치";
  const defaultMessage = `Delete ${isTag ? "tag" : "branch"} ${target.name}`;
  const left = unmerged.data?.filter((c) => !c.sync) ?? [];
  const needsForce = left.length > 0 || unmerged.isError;
  const canDelete = !pending && (isTag || !unmerged.isPending || current === undefined) && (!needsForce || force);

  async function submit() {
    if (!canDelete) return;
    setPending(true);
    setError(null);
    try {
      await onDelete(message.trim() || defaultMessage);
      onClose();
    } catch (e) {
      if (!isCancelled(e)) setError(describeError(e));
    } finally {
      setPending(false);
    }
  }

  return (
    <Modal
      title={`${what} 삭제`}
      onClose={pending ? undefined : onClose}
      width={560}
      footer={
        <>
          <button onClick={onClose} disabled={pending} autoFocus>
            취소
          </button>
          <button className="primary danger" onClick={() => void submit()} disabled={!canDelete}>
            {pending ? "삭제 중…" : "삭제"}
          </button>
        </>
      }
    >
      <p>
        {what} <b>{target.name}</b>을(를) 서버에서 삭제합니다. 바로 커밋되어 다른 사람에게도 사라집니다. 저장소 이력에는 남아 있어 나중에
        되살릴 수 있습니다.
      </p>
      {!isTag &&
        (current === undefined ? null : unmerged.isPending ? (
          <p className="hint">{into}에 병합 안 된 리비전 확인 중…</p>
        ) : unmerged.isError ? (
          <p className="warn-text">병합 안 된 리비전을 확인하지 못했습니다: {describeError(unmerged.error)}</p>
        ) : left.length === 0 ? (
          <p className="hint">이 브랜치의 변경은 모두 {into}에 병합되어 있습니다.</p>
        ) : (
          <>
            <p className="warn-text">
              {into}에 아직 병합 안 된 리비전이 {left.length}개 있습니다. 삭제해도 이력에서 되살릴 수 있지만, 병합할 생각이었다면 먼저
              병합하세요.
            </p>
            <ul className="merge-candidates">
              {left.slice(0, 5).map((c) => (
                <li key={c.entry.revision}>
                  <b>r{c.entry.revision}</b> {c.entry.author ?? ""} {c.entry.date ? formatDate(c.entry.date) : ""} {firstLine(c.entry.message)}
                </li>
              ))}
              {left.length > 5 && <li className="hint">외 {left.length - 5}개</li>}
            </ul>
          </>
        ))}
      <div className="form-grid">
        <label htmlFor="del-msg">메시지</label>
        <textarea id="del-msg" rows={2} value={message} onChange={(e) => setMessage(e.target.value)} placeholder={defaultMessage} />
      </div>
      {needsForce && (
        <label className="check-row">
          <input type="checkbox" checked={force} onChange={(e) => setForce(e.target.checked)} />{" "}
          {unmerged.isError ? "확인하지 못했어도 삭제" : "병합 안 된 변경이 있어도 삭제"}
        </label>
      )}
      {error && <p className="error-text">{error}</p>}
    </Modal>
  );
}

export function CreateBranchDialog({
  info,
  current,
  onCreate,
  onClose,
}: {
  info: WorkingCopyInfo;
  current: BranchItem | undefined;
  onCreate: (kind: BranchKind, name: string, fromWorkingRevision: boolean, message: string, switchAfter: boolean) => Promise<void>;
  onClose: () => void;
}) {
  const [kind, setKind] = useState<BranchKind>("branch");
  const [name, setName] = useState("");
  const [fromWorking, setFromWorking] = useState(true);
  const [switchAfter, setSwitchAfter] = useState(true);
  const [message, setMessage] = useState("");
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const source = current ? branchLabel(current) : "현재 위치";
  const defaultMessage = `Create ${kind === "tag" ? "tag" : "branch"} ${name.trim()} from ${current?.kind === "trunk" ? "trunk" : (current?.name ?? "")}`;
  const nameError = /[/\\@%#?]/.test(name) || name.startsWith("-") ? "이름에 / \\ @ % # ? 를 쓸 수 없고, -로 시작할 수 없습니다" : null;
  const canCreate = name.trim() !== "" && !nameError && !pending;

  async function submit() {
    if (!canCreate) return;
    setPending(true);
    setError(null);
    try {
      await onCreate(kind, name.trim(), fromWorking, message.trim() || defaultMessage, kind === "branch" && switchAfter);
      onClose();
    } catch (e) {
      if (!isCancelled(e)) setError(describeError(e));
    } finally {
      setPending(false);
    }
  }

  return (
    <Modal
      title="브랜치 / 태그 만들기"
      onClose={pending ? undefined : onClose}
      width={520}
      footer={
        <>
          <button onClick={onClose} disabled={pending}>
            취소
          </button>
          <button className="primary" onClick={() => void submit()} disabled={!canCreate}>
            {pending ? "만드는 중…" : "만들기"}
          </button>
        </>
      }
    >
      <div className="form-grid">
        <span>종류</span>
        <div className="radio-row">
          <label>
            <input type="radio" checked={kind === "branch"} onChange={() => setKind("branch")} /> 브랜치
          </label>
          <label>
            <input type="radio" checked={kind === "tag"} onChange={() => setKind("tag")} /> 태그
          </label>
        </div>

        <label htmlFor="branch-name">이름</label>
        <input id="branch-name" value={name} onChange={(e) => setName(e.target.value)} autoFocus placeholder="예: feature-login" />

        <span>원본</span>
        <div className="radio-col">
          <label>
            <input type="radio" checked={fromWorking} onChange={() => setFromWorking(true)} /> {source}, 이 워킹카피의 리비전
            (r{info.revision})
          </label>
          <label>
            <input type="radio" checked={!fromWorking} onChange={() => setFromWorking(false)} /> {source}, 서버 최신 리비전
          </label>
        </div>

        <label htmlFor="branch-msg">메시지</label>
        <textarea id="branch-msg" rows={2} value={message} onChange={(e) => setMessage(e.target.value)} placeholder={defaultMessage} />
      </div>
      {kind === "branch" && (
        <label className="check-row">
          <input type="checkbox" checked={switchAfter} onChange={(e) => setSwitchAfter(e.target.checked)} /> 만든 뒤 이 브랜치로 전환
        </label>
      )}
      <p className="hint">서버에서 바로 복사합니다. 커밋하지 않은 로컬 변경은 포함되지 않습니다.</p>
      {nameError && <p className="error-text">{nameError}</p>}
      {error && <p className="error-text">{error}</p>}
    </Modal>
  );
}

export function MergeDialog({
  info,
  items,
  current,
  initialSource,
  changes,
  onMerge,
  onClose,
}: {
  info: WorkingCopyInfo;
  items: BranchItem[];
  current: BranchItem;
  initialSource: BranchItem | null;
  changes: number;
  /** `revisions` null: everything not merged yet (svn's automatic merge). */
  onMerge: (source: BranchItem, revisions: number[] | null) => void;
  onClose: () => void;
}) {
  const withServerAuth = useServerAuth();
  const sources = items.filter((i) => i.url !== current.url);
  const [sourceUrl, setSourceUrl] = useState(
    initialSource && initialSource.url !== current.url ? initialSource.url : (sources.find((s) => s.kind !== "tag")?.url ?? ""),
  );
  const source = sources.find((s) => s.url === sourceUrl) ?? null;
  const [pick, setPick] = useState(false);
  const [picked, setPicked] = useState<Set<number> | null>(null);

  const eligible = useQuery({
    queryKey: ["mergePreview", info.root, sourceUrl],
    queryFn: () => withServerAuth(info.repositoryRoot, () => unwrap(commands.mergePreview(info.root, sourceUrl))),
    enabled: source !== null,
  });
  const cands = eligible.data ?? [];
  // In pick mode, start with every revision except "sync" merges into the
  // source, which picked alone would re-apply what they merged.
  const chosen = picked ?? new Set(cands.filter((c) => !c.sync).map((c) => c.entry.revision));
  const toggle = (rev: number, on: boolean) => {
    const next = new Set(chosen);
    if (on) next.add(rev);
    else next.delete(rev);
    setPicked(next);
  };
  const blocked = changes > 0 ? `로컬 변경 ${changes}개가 있습니다. 커밋하거나 되돌린 뒤 병합하세요.` : null;
  const canMerge = source !== null && !blocked && eligible.isSuccess && cands.length > 0 && (!pick || chosen.size > 0);

  return (
    <Modal
      title={`${branchLabel(current)}(으)로 병합`}
      onClose={onClose}
      width={640}
      footer={
        <>
          <button onClick={onClose}>취소</button>
          <button
            className="primary"
            disabled={!canMerge}
            onClick={() => source && onMerge(source, pick ? [...chosen] : null)}
          >
            {pick ? `${chosen.size}개 리비전 병합` : "모두 병합"}
          </button>
        </>
      }
    >
      <div className="form-grid">
        <label htmlFor="merge-source">가져올 곳</label>
        <select
          id="merge-source"
          value={sourceUrl}
          onChange={(e) => {
            setSourceUrl(e.target.value);
            setPicked(null);
          }}
        >
          {sources.map((s) => (
            <option key={s.url} value={s.url}>
              {branchLabel(s)}
            </option>
          ))}
        </select>
        <span>받을 곳</span>
        <span>
          <b>{branchLabel(current)}</b> (이 워킹카피)
        </span>
        <span>방식</span>
        <div className="radio-row">
          <label>
            <input type="radio" checked={!pick} onChange={() => setPick(false)} /> 아직 병합 안 된 것 모두
          </label>
          <label>
            <input type="radio" checked={pick} onChange={() => setPick(true)} /> 골라서 (cherry-pick)
          </label>
        </div>
      </div>
      {source &&
        (eligible.isPending ? (
          <p>병합할 리비전 확인 중…</p>
        ) : eligible.isError ? (
          <p className="error-text">{describeError(eligible.error)}</p>
        ) : cands.length === 0 ? (
          <p>병합할 리비전이 없습니다. 이미 모두 병합됐습니다.</p>
        ) : (
          <ul className="merge-candidates">
            {cands.map((c) => (
              <li key={c.entry.revision} className={c.sync ? "sync" : undefined}>
                {pick && (
                  <input
                    type="checkbox"
                    checked={chosen.has(c.entry.revision)}
                    onChange={(e) => toggle(c.entry.revision, e.target.checked)}
                  />
                )}
                <strong>r{c.entry.revision}</strong>
                <span className="muted">{c.entry.author ?? ""}</span>
                <span className="muted">{formatDate(c.entry.date).split(" ")[0]}</span>
                <span className="cand-msg" title={c.entry.message}>
                  {c.sync && <span className="tag">동기화 병합</span>}
                  {firstLine(c.entry.message) || "(메시지 없음)"}
                </span>
                <span className="muted">파일 {c.entry.changedPaths.length}</span>
              </li>
            ))}
          </ul>
        ))}
      {pick && cands.some((c) => c.sync) && (
        <p className="hint">"동기화 병합"은 다른 브랜치를 이쪽으로 가져온 커밋입니다. 골라서 병합하면 그 변경이 다시 적용되므로 기본으로 빼 두었습니다.</p>
      )}
      {blocked && <p className="error-text">{blocked}</p>}
      <p className="hint">병합 전에 워킹카피를 Update합니다. 병합 결과는 워킹카피에만 생기고, 커밋해야 서버에 반영됩니다.</p>
    </Modal>
  );
}
