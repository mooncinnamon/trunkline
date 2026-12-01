import { forwardRef, useEffect, useState, type KeyboardEvent } from "react";

type Props = {
  checkedCount: number;
  pending: boolean;
  error: string | null;
  onCommit: (message: string) => Promise<boolean>;
  /** Filled into an empty message box when it changes (e.g. after a merge). */
  suggestedMessage?: string;
  warning?: string | null;
};

/** Message box and commit button. svn commits go straight to the server. */
export const CommitPanel = forwardRef<HTMLTextAreaElement, Props>(function CommitPanel(
  { checkedCount, pending, error, onCommit, suggestedMessage, warning },
  ref,
) {
  const [message, setMessage] = useState("");
  useEffect(() => {
    if (suggestedMessage) setMessage((m) => (m.trim() === "" ? suggestedMessage : m));
  }, [suggestedMessage]);
  const canCommit = checkedCount > 0 && message.trim().length > 0 && !pending;

  async function submit() {
    if (!canCommit) return;
    if (await onCommit(message)) setMessage("");
  }

  function onKeyDown(e: KeyboardEvent) {
    if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
      e.preventDefault();
      void submit();
    }
  }

  return (
    <div className="commit-panel">
      <textarea
        ref={ref}
        value={message}
        onChange={(e) => setMessage(e.target.value)}
        onKeyDown={onKeyDown}
        placeholder="커밋 메시지 (⌘↩ 로 커밋)"
        rows={3}
        disabled={pending}
      />
      {warning && <p className="commit-warning">{warning}</p>}
      {error && <p className="commit-error">{error}</p>}
      <div className="commit-actions">
        <span className="hint">커밋하면 서버에 바로 반영됩니다.</span>
        <button className="primary" disabled={!canCommit} onClick={() => void submit()}>
          {pending ? "커밋 중…" : `커밋 (${checkedCount})`}
        </button>
      </div>
    </div>
  );
});
