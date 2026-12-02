import { displayUrl } from "./lib/format";
import { useCallback, useEffect, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { commands, type WorkingCopyInfo } from "./lib/bindings";
import { describeError, unwrap } from "./lib/ipc";
import { ServerAuthProvider } from "./features/auth/ServerAuth";
import { RepositoryList } from "./features/repositories/RepositoryList";
import { REPOSITORIES_KEY } from "./features/repositories/useRepositories";
import { CheckoutDialog } from "./features/checkout/CheckoutDialog";
import { WorkingCopyView } from "./features/working-copy/WorkingCopyView";
import { SettingsDialog } from "./features/settings/SettingsDialog";
import { UpdateBanner } from "./features/updates/UpdateBanner";
import { useMenuCommand } from "./lib/menu";
import "./App.css";

export default function App() {
  return (
    <ServerAuthProvider>
      <Main />
    </ServerAuthProvider>
  );
}

function Main() {
  const queryClient = useQueryClient();
  const [current, setCurrent] = useState<WorkingCopyInfo | null>(null);
  const [opening, setOpening] = useState(false);
  const [openError, setOpenError] = useState<string | null>(null);
  const [checkoutOpen, setCheckoutOpen] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  // Where the open working copy renders its toolbar buttons.
  const [toolbarSlot, setToolbarSlot] = useState<HTMLElement | null>(null);

  const openPath = useCallback(
    async (path: string) => {
      setOpening(true);
      setOpenError(null);
      try {
        setCurrent(await unwrap(commands.openWorkingCopy(path)));
      } catch (e) {
        setOpenError(describeError(e));
        setCurrent(null);
      } finally {
        setOpening(false);
        void queryClient.invalidateQueries({ queryKey: REPOSITORIES_KEY });
      }
    },
    [queryClient],
  );

  async function addExisting() {
    const picked = await openDialog({ directory: true, multiple: false, title: "SVN 워킹카피 폴더 선택" });
    if (typeof picked === "string") await openPath(picked);
  }

  useMenuCommand("settings", () => setSettingsOpen(true));
  useMenuCommand("checkout", () => setCheckoutOpen(true));
  useMenuCommand("open", () => void addExisting());
  useMenuCommand("repositories", () => setCurrent(null));

  // A folder passed on the command line opens directly; otherwise start on the list.
  useEffect(() => {
    void commands.getLaunchPath().then((path) => {
      if (path) void openPath(path);
    });
  }, [openPath]);

  return (
    <div className="app">
      <header className="toolbar">
        <button onClick={() => setCurrent(null)} className={current ? undefined : "active"}>
          저장소 목록
        </button>
        <button onClick={() => setCheckoutOpen(true)}>체크아웃…</button>
        <button onClick={() => void addExisting()}>열기…</button>
        <span className="toolbar-sep" />
        <span className="toolbar-group" ref={setToolbarSlot} />
        {!current &&
          ["Update", "Check Remote", "Revert", "Cleanup", "Branch", "Merge"].map((label) => (
            <button key={label} disabled title="워킹카피를 열면 사용할 수 있습니다">
              {label}
            </button>
          ))}

        {current && (
          <span className="toolbar-title" title={current.root}>
            {current.root.split("/").pop()}
          </span>
        )}
        <button className="toolbar-settings" onClick={() => setSettingsOpen(true)} title="설정 (⌘,)">
          설정
        </button>
      </header>

      {/* Always present so the grid rows stay put; empty unless there is an update. */}
      <div className="update-slot">
        <UpdateBanner />
      </div>

      {current ? (
        // key: reset selection/checkboxes when switching working copies.
        <WorkingCopyView key={current.root} info={current} toolbarSlot={toolbarSlot} />
      ) : opening ? (
        <div className="empty-state">
          <p>워킹카피 여는 중…</p>
        </div>
      ) : (
        <RepositoryList
          onOpen={(root) => void openPath(root)}
          onCheckout={() => setCheckoutOpen(true)}
          onAddExisting={() => void addExisting()}
          openError={openError}
        />
      )}

      <StatusBar info={current} />

      {settingsOpen && <SettingsDialog onClose={() => setSettingsOpen(false)} />}
      {checkoutOpen && (
        <CheckoutDialog
          onClose={() => setCheckoutOpen(false)}
          onDone={(info) => {
            setCheckoutOpen(false);
            setCurrent(info);
            void queryClient.invalidateQueries({ queryKey: REPOSITORIES_KEY });
          }}
        />
      )}
    </div>
  );
}

function StatusBar({ info: opened }: { info: WorkingCopyInfo | null }) {
  const svn = useQuery({ queryKey: ["svn"], queryFn: () => unwrap(commands.detectSvn()), staleTime: Infinity });
  // The revision changes with Update (here or in a terminal), so keep it fresh.
  const fresh = useQuery({
    queryKey: ["info", opened?.root],
    queryFn: () => unwrap(commands.getWorkingCopyInfo(opened!.root)),
    enabled: opened !== null,
    initialData: opened ?? undefined,
  });
  const info = opened ? (fresh.data ?? opened) : null;

  let svnText: string;
  let svnClass = "";
  if (svn.isError) {
    svnText = describeError(svn.error);
    svnClass = "error";
  } else if (!svn.data) {
    svnText = "svn 확인 중…";
  } else {
    svnText = `svn ${svn.data.version}`;
    if (!svn.data.supported) {
      svnText += ` (${svn.data.minSupportedVersion} 이상 필요)`;
      svnClass = "warn";
    }
  }

  return (
    <footer className="statusbar">
      {info && (
        <span className="wc-info" title={info.root}>
          {displayUrl(info.url)} @ r{info.revision}
        </span>
      )}
      <span className={svnClass} title={svn.data?.path}>
        {svnText}
      </span>
    </footer>
  );
}
