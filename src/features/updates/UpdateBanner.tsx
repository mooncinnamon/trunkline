import { useCallback, useEffect, useRef, useState } from "react";
import { check, type Update } from "@tauri-apps/plugin-updater";
import { relaunch } from "@tauri-apps/plugin-process";
import { openUrl } from "@tauri-apps/plugin-opener";
import { commands } from "../../lib/bindings";
import { describeError } from "../../lib/ipc";
import { useMenuCommand } from "../../lib/menu";
import { usePrefs } from "../../lib/prefs";

const RELEASES = "https://github.com/mooncinnamon/trunkline/releases";
/** First automatic check after launch, then once a day while it stays open. */
const FIRST_CHECK_MS = 5_000;
const RECHECK_MS = 24 * 60 * 60 * 1000;

/** The updater's errors are English one-liners; say the common ones plainly. */
function checkError(e: unknown): string {
  const text = describeError(e);
  if (/valid release JSON|404|error sending request|dns|timed out/i.test(text)) {
    return `업데이트 정보를 가져오지 못했습니다. 인터넷 연결을 확인하거나 릴리스 페이지에서 직접 확인하세요. (${text})`;
  }
  return `업데이트를 확인하지 못했습니다: ${text}`;
}

type State =
  | { kind: "idle" }
  | { kind: "checking" }
  | { kind: "latest" }
  | { kind: "available"; update: Update }
  | { kind: "downloading"; version: string; done: number; total: number | null }
  | { kind: "ready"; version: string; busy: boolean }
  | { kind: "error"; message: string };

/**
 * A one-line bar under the toolbar for app updates. Checks quietly after
 * launch (release builds only, unless turned off in Settings) and on the
 * "업데이트 확인…" menu item, which also reports "up to date" and errors.
 * Installing never restarts the app on its own: a running svn command
 * would be cut off, so the restart is a separate button.
 */
export function UpdateBanner() {
  const { checkUpdates } = usePrefs();
  const [state, setState] = useState<State>({ kind: "idle" });
  const dismissed = useRef<string | null>(null);
  const stateRef = useRef(state);
  stateRef.current = state;

  const run = useCallback(async (manual: boolean) => {
    const k = stateRef.current.kind;
    if (k === "checking" || k === "downloading" || k === "ready") return;
    if (manual) setState({ kind: "checking" });
    try {
      const update = await check();
      if (update && (manual || dismissed.current !== update.version)) {
        setState({ kind: "available", update });
      } else if (manual) {
        setState({ kind: "latest" });
      }
    } catch (e) {
      if (manual) setState({ kind: "error", message: checkError(e) });
    }
  }, []);

  useMenuCommand("check-updates", () => void run(true));

  useEffect(() => {
    if (!import.meta.env.PROD || !checkUpdates) return;
    const first = setTimeout(() => void run(false), FIRST_CHECK_MS);
    const daily = setInterval(() => void run(false), RECHECK_MS);
    return () => {
      clearTimeout(first);
      clearInterval(daily);
    };
  }, [checkUpdates, run]);

  // While waiting to restart, keep the button's busy state current.
  const readyVersion = state.kind === "ready" ? state.version : null;
  useEffect(() => {
    if (!readyVersion) return;
    const poll = () => void commands.isSvnBusy().then((busy) => setState({ kind: "ready", version: readyVersion, busy }));
    poll();
    const id = setInterval(poll, 1000);
    return () => clearInterval(id);
  }, [readyVersion]);

  async function install(update: Update) {
    let done = 0;
    let total: number | null = null;
    setState({ kind: "downloading", version: update.version, done, total });
    try {
      await update.downloadAndInstall((event) => {
        if (event.event === "Started") total = event.data.contentLength ?? null;
        else if (event.event === "Progress") done += event.data.chunkLength;
        setState({ kind: "downloading", version: update.version, done, total });
      });
      setState({ kind: "ready", version: update.version, busy: await commands.isSvnBusy() });
    } catch (e) {
      setState({ kind: "error", message: `업데이트를 설치하지 못했습니다: ${describeError(e)}` });
    }
  }

  const close = () => setState({ kind: "idle" });
  const releaseLink = (version: string) => (
    <button className="link-button" onClick={() => void openUrl(`${RELEASES}/tag/v${version}`)}>
      변경 내용
    </button>
  );

  switch (state.kind) {
    case "idle":
      return null;
    case "checking":
      return <div className="notice update-bar">업데이트 확인 중…</div>;
    case "latest":
      return (
        <div className="notice update-bar">
          <span className="update-text">최신 버전을 쓰고 있습니다.</span>
          <button onClick={close}>닫기</button>
        </div>
      );
    case "available": {
      const { update } = state;
      return (
        <div className="notice update-bar">
          <span className="update-text">
            새 버전 {update.version}이 나왔습니다 (지금 {update.currentVersion}). {releaseLink(update.version)}
          </span>
          <button className="primary" onClick={() => void install(update)}>
            설치
          </button>
          <button
            onClick={() => {
              dismissed.current = update.version;
              close();
            }}
          >
            나중에
          </button>
        </div>
      );
    }
    case "downloading": {
      const pct = state.total ? Math.min(100, Math.round((state.done / state.total) * 100)) : null;
      return (
        <div className="notice progress update-bar">
          <span className="progress-text">
            {state.version} 내려받는 중… {pct != null ? `${pct}%` : `${(state.done / 1048576).toFixed(1)}MB`}
          </span>
        </div>
      );
    }
    case "ready":
      return (
        <div className="notice update-bar">
          <span className="update-text">
            {state.version} 설치를 마쳤습니다. 다시 시작하면 적용됩니다.
            {state.busy && " svn 작업이 끝나면 다시 시작할 수 있습니다."}
          </span>
          <button className="primary" disabled={state.busy} onClick={() => void relaunch()}>
            다시 시작
          </button>
        </div>
      );
    case "error":
      return (
        <div className="notice error update-bar">
          <span className="update-text">{state.message}</span>
          <button className="link-button" onClick={() => void openUrl(RELEASES)}>
            릴리스 페이지
          </button>
          <button onClick={close}>닫기</button>
        </div>
      );
  }
}
