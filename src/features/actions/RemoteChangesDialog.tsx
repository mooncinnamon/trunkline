import { Modal } from "../../components/Modal";
import type { ItemStatus, RemoteStatus } from "../../lib/bindings";

const REMOTE_LABELS: Partial<Record<ItemStatus, { code: string; tone: string }>> = {
  modified: { code: "M", tone: "modified" },
  added: { code: "A", tone: "added" },
  deleted: { code: "D", tone: "deleted" },
  replaced: { code: "R", tone: "modified" },
};

/** Local states that mean the path also has changes here. */
function changedLocally(item: ItemStatus) {
  return !["normal", "none", "unversioned", "external", "ignored"].includes(item);
}

type Props = {
  remote: RemoteStatus;
  baseRevision: number;
  onUpdate: () => void;
  onClose: () => void;
};

/** Result of Check Remote: what an Update would bring in. */
export function RemoteChangesDialog({ remote, baseRevision, onUpdate, onClose }: Props) {
  const head = remote.headRevision;
  const overlapping = remote.changes.filter((c) => changedLocally(c.local)).length;

  return (
    <Modal
      title="서버 변경 확인"
      onClose={onClose}
      width={560}
      footer={
        <>
          <button onClick={onClose}>닫기</button>
          {remote.changes.length > 0 && (
            <button className="primary" onClick={onUpdate} autoFocus>
              Update
            </button>
          )}
        </>
      }
    >
      {remote.changes.length === 0 ? (
        <p>
          서버에 새 변경이 없습니다{head != null ? ` (서버 최신 r${head})` : ""}.
        </p>
      ) : (
        <>
          <p>
            서버 최신 r{head ?? "?"} · 이 워킹카피 r{baseRevision}. Update하면 {remote.changes.length}개 항목이 바뀝니다.
            {overlapping > 0 && ` 그중 ${overlapping}개는 로컬에서도 바뀌어 충돌할 수 있습니다.`}
          </p>
          <ul className="remote-changes">
            {remote.changes.map((c) => {
              const label = REMOTE_LABELS[c.remote] ?? { code: "M", tone: "modified" };
              return (
                <li key={c.path} className={changedLocally(c.local) ? "overlap" : undefined}>
                  <span className={`badge tone-${label.tone}`}>{label.code}</span>
                  <span className="path">{c.path === "." ? "(최상위 폴더 속성)" : c.path}</span>
                  {changedLocally(c.local) && <span className="overlap-tag">로컬 변경 있음</span>}
                </li>
              );
            })}
          </ul>
        </>
      )}
    </Modal>
  );
}
