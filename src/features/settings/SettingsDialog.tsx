import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { Modal } from "../../components/Modal";
import { commands } from "../../lib/bindings";
import { describeError, unwrap } from "../../lib/ipc";
import { setPref, usePrefs, type Prefs } from "../../lib/prefs";

/**
 * Settings: theme, default diff view, merge tool, update checks and the
 * svn executable.
 * Opens even when svn is missing, so a working one can be chosen.
 */
export function SettingsDialog({ onClose }: { onClose: () => void }) {
  const queryClient = useQueryClient();
  const prefs = usePrefs();
  const svn = useQuery({ queryKey: ["svn"], queryFn: () => unwrap(commands.detectSvn()), staleTime: Infinity });
  const settings = useQuery({ queryKey: ["settings"], queryFn: () => commands.getSettings() });
  const tools = useQuery({ queryKey: ["mergeTools"], queryFn: () => commands.listMergeTools(), staleTime: Infinity });

  const [svnPath, setSvnPath] = useState<string | null>(null);
  const shownPath = svnPath ?? settings.data?.svnPath ?? "";
  const [pending, setPending] = useState(false);
  const [result, setResult] = useState<{ text: string; error?: boolean } | null>(null);

  async function applySvn(path: string | null) {
    setPending(true);
    setResult(null);
    try {
      const info = await unwrap(commands.setSvnPath(path));
      setSvnPath(null);
      queryClient.setQueryData(["svn"], info);
      await queryClient.invalidateQueries({ queryKey: ["settings"] });
      setResult({
        text: `svn ${info.version} (${info.path})${info.supported ? "" : ` — ${info.minSupportedVersion} 이상 권장`}. 이미 열린 워킹카피는 다시 열 때부터 적용됩니다.`,
        error: !info.supported,
      });
    } catch (e) {
      setResult({ text: describeError(e), error: true });
    } finally {
      setPending(false);
    }
  }

  async function browse() {
    const picked = await openDialog({ multiple: false, directory: false, title: "svn 실행 파일 선택" });
    if (typeof picked === "string") setSvnPath(picked);
  }

  const radio = <K extends keyof Prefs>(key: K, value: Prefs[K], label: string) => (
    <label>
      <input type="radio" checked={prefs[key] === value} onChange={() => setPref(key, value)} /> {label}
    </label>
  );

  return (
    <Modal title="설정" onClose={onClose} width={560} footer={<button className="primary" onClick={onClose}>닫기</button>}>
      <div className="form-grid">
        <span>테마</span>
        <div className="radio-row">
          {radio("theme", "system", "시스템 설정")}
          {radio("theme", "light", "라이트")}
          {radio("theme", "dark", "다크")}
        </div>

        <span>diff 보기</span>
        <div className="radio-row">
          {radio("diffMode", "unified", "통합")}
          {radio("diffMode", "split", "나란히")}
        </div>

        <label htmlFor="merge-tool">머지 툴</label>
        {tools.data && tools.data.length > 0 ? (
          <select id="merge-tool" value={prefs.mergeTool || tools.data[0].id} onChange={(e) => setPref("mergeTool", e.target.value)}>
            {tools.data.map((t) => (
              <option key={t.id} value={t.id}>
                {t.name}
              </option>
            ))}
          </select>
        ) : (
          <span className="hint">찾은 머지 툴이 없습니다 (VS Code, Xcode의 FileMerge 지원)</span>
        )}

        <span>업데이트</span>
        <label>
          <input type="checkbox" checked={prefs.checkUpdates} onChange={(e) => setPref("checkUpdates", e.target.checked)} /> 새 버전이 나오면
          알려 주기 (앱 메뉴 → 업데이트 확인…으로 언제든 직접 확인할 수 있습니다)
        </label>

        <label htmlFor="svn-path">svn 경로</label>
        <div className="input-row">
          <input
            id="svn-path"
            value={shownPath}
            placeholder="비워 두면 자동으로 찾습니다 (Homebrew, MacPorts, /usr/bin)"
            onChange={(e) => setSvnPath(e.target.value)}
            disabled={pending}
          />
          <button onClick={() => void browse()} disabled={pending}>
            찾아보기…
          </button>
        </div>
        <span />
        <div className="input-row">
          <button className="primary" onClick={() => void applySvn(shownPath)} disabled={pending || svnPath === null}>
            {pending ? "확인 중…" : "확인 후 적용"}
          </button>
          <button onClick={() => void applySvn(null)} disabled={pending || !settings.data?.svnPath}>
            자동 찾기로 되돌리기
          </button>
        </div>
      </div>
      <p className="hint">
        현재:{" "}
        {svn.isError ? <span className="error-text">{describeError(svn.error)}</span> : svn.data ? `svn ${svn.data.version} (${svn.data.path})` : "확인 중…"}
      </p>
      {result && <p className={result.error ? "error-text" : "hint"}>{result.text}</p>}
    </Modal>
  );
}
