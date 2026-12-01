import { displayUrl } from "../../lib/format";
import { describeError } from "../../lib/ipc";
import { useRepositories } from "./useRepositories";

type Props = {
  onOpen: (root: string) => void;
  onCheckout: () => void;
  onAddExisting: () => void;
  openError: string | null;
};

/** Start screen: working copies opened before, most recent first. */
export function RepositoryList({ onOpen, onCheckout, onAddExisting, openError }: Props) {
  const { list, remove } = useRepositories();
  const repos = list.data ?? [];

  return (
    <div className="repo-home">
      <div className="repo-home-header">
        <h1>저장소</h1>
        <div className="actions">
          <button onClick={onAddExisting}>기존 워킹카피 추가…</button>
          <button className="primary" onClick={onCheckout}>
            체크아웃…
          </button>
        </div>
      </div>

      {openError && <p className="error-text">{openError}</p>}
      {list.isError && <p className="error-text">{describeError(list.error)}</p>}

      {list.isSuccess && repos.length === 0 && (
        <div className="empty-state">
          <p>아직 등록된 저장소가 없습니다.</p>
          <p className="muted">서버에서 체크아웃하거나, 이미 있는 워킹카피 폴더를 추가하세요.</p>
        </div>
      )}

      {repos.length > 0 && (
      <ul className="repo-list">
        {repos.map((r) => (
          <li key={r.root} className={r.exists ? undefined : "missing"}>
            <button className="repo-open" disabled={!r.exists} onClick={() => onOpen(r.root)} title={r.root}>
              <span className="repo-name">
                {r.name}
                {!r.exists && <span className="tag">폴더 없음</span>}
              </span>
              <span className="repo-url">{displayUrl(r.url)}</span>
              <span className="repo-path">{r.root}</span>
            </button>
            <button
              className="repo-remove"
              title="목록에서 제거 (폴더와 파일은 그대로 둡니다)"
              aria-label={`${r.name} 목록에서 제거`}
              onClick={() => remove.mutate(r.root)}
            >
              ×
            </button>
          </li>
        ))}
      </ul>
      )}
    </div>
  );
}
