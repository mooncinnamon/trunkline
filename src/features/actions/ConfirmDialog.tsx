import { Modal } from "../../components/Modal";

type Props = {
  title: string;
  message: string;
  paths: string[];
  confirmLabel: string;
  danger?: boolean;
  onConfirm: () => void;
  onClose: () => void;
};

const MAX_LISTED = 12;

/** Asks before an action that changes files, listing what it applies to. */
export function ConfirmDialog({ title, message, paths, confirmLabel, danger, onConfirm, onClose }: Props) {
  return (
    <Modal
      title={title}
      onClose={onClose}
      footer={
        <>
          <button onClick={onClose}>취소</button>
          <button className={danger ? "danger" : "primary"} onClick={onConfirm} autoFocus>
            {confirmLabel}
          </button>
        </>
      }
    >
      <p>{message}</p>
      <ul className="path-list">
        {paths.slice(0, MAX_LISTED).map((p) => (
          <li key={p}>{p}</li>
        ))}
        {paths.length > MAX_LISTED && <li className="more">외 {paths.length - MAX_LISTED}개</li>}
      </ul>
    </Modal>
  );
}
