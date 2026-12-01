import { useState } from "react";
import { Modal } from "../../components/Modal";

/** Changelist names: as svn_core::validate_changelist_name accepts them. */
export function changelistNameError(name: string): string | null {
  if (name === "") return null;
  if (name.trim() !== name || name.startsWith("-") || /\p{Cc}/u.test(name)) {
    return "앞뒤 공백, -로 시작하는 이름, 제어 문자는 쓸 수 없습니다";
  }
  return null;
}

/** Moves files into a changelist (an existing one or a new name). */
export function ChangelistDialog({
  paths,
  existing,
  onMove,
  onClose,
}: {
  paths: string[];
  existing: string[];
  onMove: (name: string) => void;
  onClose: () => void;
}) {
  const [name, setName] = useState(existing[0] ?? "");
  const error = changelistNameError(name);
  const canMove = name !== "" && !error;

  return (
    <Modal
      title="변경 목록으로 이동"
      onClose={onClose}
      footer={
        <>
          <button onClick={onClose}>취소</button>
          <button className="primary" disabled={!canMove} onClick={() => onMove(name)}>
            이동
          </button>
        </>
      }
    >
      <p>
        파일 {paths.length}개를 변경 목록에 넣습니다. 목록별로 묶어 보고 함께 체크·커밋할 수 있습니다.
      </p>
      <div className="form-grid">
        <label htmlFor="cl-name">목록 이름</label>
        <input
          id="cl-name"
          list="cl-existing"
          value={name}
          autoFocus
          placeholder="예: 로그인 수정"
          onChange={(e) => setName(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && canMove && onMove(name)}
        />
        <datalist id="cl-existing">
          {existing.map((n) => (
            <option key={n} value={n} />
          ))}
        </datalist>
      </div>
      {error && <p className="error-text">{error}</p>}
      <p className="hint">폴더와 버전 관리 안 되는 파일은 변경 목록에 넣을 수 없어 건너뜁니다.</p>
    </Modal>
  );
}
