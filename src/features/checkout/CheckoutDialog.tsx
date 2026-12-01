import { displayUrl } from "../../lib/format";
import { useEffect, useRef, useState } from "react";
import { Channel } from "@tauri-apps/api/core";
import { homeDir, join } from "@tauri-apps/api/path";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { commands, type CheckoutDepth, type OperationProgress, type RemoteInfo, type WorkingCopyInfo } from "../../lib/bindings";
import { describeError, isCancelled, unwrap } from "../../lib/ipc";
import { Modal } from "../../components/Modal";
import { useServerAuth } from "../auth/ServerAuth";

const DEPTHS: { value: CheckoutDepth; label: string }[] = [
  { value: "infinity", label: "전체" },
  { value: "immediates", label: "바로 아래 파일과 폴더만" },
  { value: "files", label: "바로 아래 파일만" },
  { value: "empty", label: "빈 폴더만" },
];

type Props = { onClose: () => void; onDone: (info: WorkingCopyInfo) => void };

export function CheckoutDialog({ onClose, onDone }: Props) {
  const withServerAuth = useServerAuth();
  const [url, setUrl] = useState("");
  const [remote, setRemote] = useState<RemoteInfo | null>(null);
  const [checking, setChecking] = useState(false);
  const [parent, setParent] = useState("");
  const [name, setName] = useState("");
  const [revision, setRevision] = useState("");
  const [depth, setDepth] = useState<CheckoutDepth>("infinity");
  const [error, setError] = useState<string | null>(null);
  const [progress, setProgress] = useState<OperationProgress | null>(null);
  const [running, setRunning] = useState(false);
  const operationId = useRef<string | null>(null);

  useEffect(() => {
    void homeDir().then((h) => setParent((p) => p || h));
  }, []);

  async function checkUrl() {
    setChecking(true);
    setError(null);
    setRemote(null);
    const trimmed = url.trim();
    try {
      const info = await withServerAuth(trimmed, () => unwrap(commands.checkRemoteUrl(trimmed)));
      if (!info.isDir) throw new Error("폴더가 아니라 파일 주소입니다. 체크아웃할 폴더 주소를 입력하세요.");
      setRemote(info);
      if (!name) setName(defaultFolderName(info.url));
    } catch (e) {
      if (!isCancelled(e)) setError(describeError(e));
    } finally {
      setChecking(false);
    }
  }

  async function chooseParent() {
    const picked = await openDialog({ directory: true, multiple: false, title: "체크아웃할 위치 선택", defaultPath: parent });
    if (typeof picked === "string") setParent(picked);
  }

  const revisionValid = revision.trim() === "" || /^\d+$/.test(revision.trim());
  const canStart =
    remote !== null && parent.startsWith("/") && name.trim() !== "" && !name.includes("/") && revisionValid && !running;

  async function start() {
    if (!remote) return;
    setRunning(true);
    setError(null);
    setProgress(null);
    const id = crypto.randomUUID();
    operationId.current = id;
    const channel = new Channel<OperationProgress>();
    channel.onmessage = setProgress;
    try {
      const target = await join(parent, name.trim());
      const rev = revision.trim() === "" ? null : Number(revision.trim());
      const info = await withServerAuth(remote.url, () =>
        unwrap(commands.checkout(remote.url, target, rev, depth, id, channel)),
      );
      onDone(info);
    } catch (e) {
      setError(
        isCancelled(e)
          ? "체크아웃을 취소했습니다. 대상 폴더에 일부 파일이 남아 있을 수 있습니다."
          : describeError(e),
      );
    } finally {
      operationId.current = null;
      setRunning(false);
    }
  }

  function cancel() {
    if (operationId.current) void commands.cancelOperation(operationId.current);
  }

  return (
    <Modal
      title="체크아웃"
      width={600}
      onClose={running ? undefined : onClose}
      footer={
        running ? (
          <button onClick={cancel}>취소</button>
        ) : (
          <>
            <button onClick={onClose}>닫기</button>
            <button className="primary" disabled={!canStart} onClick={() => void start()}>
              체크아웃
            </button>
          </>
        )
      }
    >
      <div className="form">
        <label>
          저장소 URL
          <div className="row">
            <input
              autoFocus
              value={url}
              placeholder="svn://host/repo/trunk 또는 https://host/svn/repo/trunk"
              onChange={(e) => {
                setUrl(e.target.value);
                setRemote(null);
              }}
              onKeyDown={(e) => e.key === "Enter" && url.trim() && void checkUrl()}
              disabled={running}
            />
            <button onClick={() => void checkUrl()} disabled={!url.trim() || checking || running}>
              {checking ? "확인 중…" : "확인"}
            </button>
          </div>
        </label>
        {remote && (
          <p className="ok-text">
            ✓ {displayUrl(remote.relativeUrl)} · 최신 리비전 r{remote.revision} · 저장소 {remote.repositoryRoot}
          </p>
        )}

        <label>
          체크아웃 위치
          <div className="row">
            <input value={parent} onChange={(e) => setParent(e.target.value)} title={parent} disabled={running} />
            <button onClick={() => void chooseParent()} disabled={running}>
              선택…
            </button>
          </div>
        </label>
        <label>
          폴더 이름
          <input value={name} onChange={(e) => setName(e.target.value)} disabled={running} />
        </label>

        <div className="row">
          <label className="grow">
            리비전
            <input
              value={revision}
              placeholder="비우면 최신"
              onChange={(e) => setRevision(e.target.value)}
              disabled={running}
              className={revisionValid ? undefined : "invalid"}
            />
          </label>
          <label className="grow">
            범위
            <select value={depth} onChange={(e) => setDepth(e.target.value as CheckoutDepth)} disabled={running}>
              {DEPTHS.map((d) => (
                <option key={d.value} value={d.value}>
                  {d.label}
                </option>
              ))}
            </select>
          </label>
        </div>

        {running && (
          <p className="progress-text">
            {progress ? `${progress.files.toLocaleString()}개 받는 중… ${progress.current}` : "서버에서 받는 중…"}
          </p>
        )}
        {error && <p className="error-text inline">{error}</p>}
      </div>
    </Modal>
  );
}

/** `…/project/trunk` → `project`, `…/branches/feature-x` → `feature-x`. */
function defaultFolderName(url: string): string {
  const parts = url.replace(/\/+$/, "").split("/");
  const last = decodeURIComponent(parts[parts.length - 1] ?? "");
  if (last === "trunk" && parts.length > 1) return decodeURIComponent(parts[parts.length - 2]);
  return last;
}
