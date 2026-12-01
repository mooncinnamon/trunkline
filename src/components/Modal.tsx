import { useEffect, type ReactNode } from "react";

type Props = {
  title: string;
  children: ReactNode;
  footer: ReactNode;
  onClose?: () => void;
  width?: number;
};

/** Centered dialog over a dimmed backdrop. Escape closes it when `onClose` is given. */
export function Modal({ title, children, footer, onClose, width = 480 }: Props) {
  useEffect(() => {
    if (!onClose) return;
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  return (
    <div className="modal-backdrop">
      <div className="modal" role="dialog" aria-modal="true" aria-label={title} style={{ width }}>
        <h2 className="modal-title">{title}</h2>
        <div className="modal-body">{children}</div>
        <div className="modal-footer">{footer}</div>
      </div>
    </div>
  );
}
