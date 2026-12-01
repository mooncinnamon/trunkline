import { useState } from "react";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { Modal } from "../../components/Modal";

/**
 * Rename or move a path inside the working copy, keeping its history.
 * `from` can be any versioned path, not only changed ones (chosen with
 * the file picker).
 */
export function RenameDialog({
  root,
  initialFrom,
  onRename,
  onClose,
}: {
  root: string;
  initialFrom: string;
  onRename: (from: string, to: string) => void;
  onClose: () => void;
}) {
  const [from, setFrom] = useState(initialFrom);
  const [to, setTo] = useState(initialFrom);
  const [pickError, setPickError] = useState<string | null>(null);
  // Until the new path is edited it follows the original path, and no
  // error is shown (the empty or unchanged new path is not a mistake yet).
  const [toEdited, setToEdited] = useState(false);
  const changeFrom = (v: string) => {
    setFrom(v);
    if (!toEdited) setTo(v);
  };

  const clean = (p: string) => p.trim().replace(/^\/+|\/+$/g, "");
  const invalid = (p: string) => p === "" || p === "." || p.split("/").some((c) => c === ".." || c === "." || c === "");
  const error =
    invalid(clean(from)) || invalid(clean(to))
      ? "워킹카피 안의 상대 경로를 입력하세요 (예: src/a.txt)"
      : clean(from) === clean(to)
        ? "새 경로가 원래 경로와 같습니다"
        : null;

  async function browse() {
    setPickError(null);
    const picked = await openDialog({ multiple: false, directory: false, defaultPath: root, title: "이름을 바꿀 파일" });
    if (typeof picked !== "string") return;
    if (!picked.startsWith(root + "/")) {
      setPickError("이 워킹카피 안의 파일을 고르세요");
      return;
    }
    const rel = picked.slice(root.length + 1);
    changeFrom(rel);
  }

  const submit = () => !error && onRename(clean(from), clean(to));

  return (
    <Modal
      title="이름 바꾸기 / 이동"
      onClose={onClose}
      width={560}
      footer={
        <>
          <button onClick={onClose}>취소</button>
          <button className="primary" disabled={error !== null} onClick={submit}>
            바꾸기
          </button>
        </>
      }
    >
      <div className="form-grid">
        <label htmlFor="mv-from">원래 경로</label>
        <div className="input-row">
          <input id="mv-from" value={from} onChange={(e) => changeFrom(e.target.value)} />
          <button onClick={() => void browse()}>찾아보기…</button>
        </div>
        <label htmlFor="mv-to">새 경로</label>
        <input
          id="mv-to"
          value={to}
          autoFocus
          onChange={(e) => {
            setTo(e.target.value);
            setToEdited(true);
          }}
          onKeyDown={(e) => e.key === "Enter" && submit()}
        />
      </div>
      {(pickError ?? (toEdited ? error : null)) && (
        <p className="error-text">{pickError ?? error}</p>
      )}
      <p className="hint">
        svn move로 옮겨 이력이 이어집니다. 없는 폴더는 만들어집니다. 커밋할 때 원래 경로의 삭제와 새 경로가 함께 커밋됩니다. Finder에서
        이미 이름을 바꿨다면, 사라진 파일과 새 파일을 함께 체크하고 "이동으로 표시"를 쓰세요.
      </p>
    </Modal>
  );
}
