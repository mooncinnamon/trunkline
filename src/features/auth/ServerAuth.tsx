import { createContext, useCallback, useContext, useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import { commands, type CertFailure, type ServerCertificate } from "../../lib/bindings";
import { CERT_FAILURE_LABELS, CommandError, appErrorOf, describeError, unwrap } from "../../lib/ipc";
import { Modal } from "../../components/Modal";

/**
 * Runs a server operation; when the server wants a login or presents an
 * untrusted certificate, asks the user and retries.
 */
type WithServerAuth = <T>(url: string, run: () => Promise<T>) => Promise<T>;

const ServerAuthContext = createContext<WithServerAuth | null>(null);

export function useServerAuth(): WithServerAuth {
  const ctx = useContext(ServerAuthContext);
  if (!ctx) throw new Error("useServerAuth outside ServerAuthProvider");
  return ctx;
}

type Prompt =
  | { type: "login"; url: string; resolve: (ok: boolean) => void }
  | { type: "certificate"; url: string; failures: CertFailure[]; resolve: (ok: boolean) => void };

/** Each retry needs the user's input, so this only stops runaway loops. */
const MAX_PROMPTS = 5;

export function ServerAuthProvider({ children }: { children: ReactNode }) {
  const [prompt, setPrompt] = useState<Prompt | null>(null);
  // Serializes prompts when several operations hit the same problem at once.
  const queue = useRef(Promise.resolve());

  const ask = useCallback((make: (resolve: (ok: boolean) => void) => Prompt) => {
    const result = queue.current.then(
      () => new Promise<boolean>((resolve) => setPrompt(make((ok) => (setPrompt(null), resolve(ok))))),
    );
    queue.current = result.then(() => undefined);
    return result;
  }, []);

  const withServerAuth = useCallback<WithServerAuth>(
    async (url, run) => {
      for (let attempt = 0; ; attempt++) {
        try {
          return await run();
        } catch (e) {
          const err = appErrorOf(e);
          if (attempt >= MAX_PROMPTS || !err) throw e;
          let ok: boolean;
          if (err.kind === "authRequired") {
            ok = await ask((resolve) => ({ type: "login", url, resolve }));
          } else if (err.kind === "certificateUntrusted") {
            ok = await ask((resolve) => ({ type: "certificate", url, failures: err.failures, resolve }));
          } else {
            throw e;
          }
          if (!ok) throw new CommandError({ kind: "cancelled" });
        }
      }
    },
    [ask],
  );

  return (
    <ServerAuthContext.Provider value={withServerAuth}>
      {children}
      {prompt?.type === "login" && <LoginDialog url={prompt.url} onDone={prompt.resolve} />}
      {prompt?.type === "certificate" && (
        <CertificateDialog url={prompt.url} failures={prompt.failures} onDone={prompt.resolve} />
      )}
    </ServerAuthContext.Provider>
  );
}

function serverOf(url: string): string {
  const m = /^([a-z+]+:\/\/)(?:[^@/]*@)?([^/]+)/i.exec(url);
  return m ? m[1] + m[2] : url;
}

function LoginDialog({ url, onDone }: { url: string; onDone: (ok: boolean) => void }) {
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [remember, setRemember] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function submit(e: FormEvent) {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      await unwrap(commands.login(url, username, password, remember));
      onDone(true);
    } catch (err) {
      const kind = appErrorOf(err)?.kind;
      setError(kind === "authRequired" ? "아이디 또는 비밀번호가 맞지 않습니다." : describeError(err));
      setBusy(false);
    }
  }

  return (
    <Modal
      title="서버 로그인"
      onClose={() => onDone(false)}
      footer={
        <>
          <button type="button" onClick={() => onDone(false)} disabled={busy}>
            취소
          </button>
          <button type="submit" form="login-form" className="primary" disabled={busy || !username.trim()}>
            {busy ? "확인 중…" : "로그인"}
          </button>
        </>
      }
    >
      <form id="login-form" className="form" onSubmit={submit}>
        <p className="muted">{serverOf(url)}</p>
        <label>
          아이디
          <input autoFocus value={username} onChange={(e) => setUsername(e.target.value)} autoComplete="username" />
        </label>
        <label>
          비밀번호
          <input type="password" value={password} onChange={(e) => setPassword(e.target.value)} autoComplete="current-password" />
        </label>
        <label className="checkbox">
          <input type="checkbox" checked={remember} onChange={(e) => setRemember(e.target.checked)} />
          비밀번호 저장 (macOS 키체인)
        </label>
        {error && <p className="error-text inline">{error}</p>}
      </form>
    </Modal>
  );
}

function CertificateDialog({
  url,
  failures,
  onDone,
}: {
  url: string;
  failures: CertFailure[];
  onDone: (ok: boolean) => void;
}) {
  const [cert, setCert] = useState<ServerCertificate | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let live = true;
    unwrap(commands.getServerCertificate(url)).then(
      (c) => live && setCert(c),
      (e) => live && setError(describeError(e)),
    );
    return () => {
      live = false;
    };
  }, [url]);

  async function trust() {
    if (!cert) return;
    setBusy(true);
    try {
      await unwrap(commands.trustServerCertificate(url, cert.sha256Fingerprint, failures));
      onDone(true);
    } catch (e) {
      setError(describeError(e));
      setBusy(false);
    }
  }

  return (
    <Modal
      title="서버 인증서 확인"
      width={560}
      onClose={() => onDone(false)}
      footer={
        <>
          <button onClick={() => onDone(false)} disabled={busy}>
            취소
          </button>
          <button className="primary" onClick={() => void trust()} disabled={!cert || busy}>
            신뢰하고 계속
          </button>
        </>
      }
    >
      <p>
        <strong>{serverOf(url)}</strong> 의 인증서를 확인할 수 없습니다.
      </p>
      <ul className="cert-failures">
        {failures.map((f) => (
          <li key={f}>{CERT_FAILURE_LABELS[f]}</li>
        ))}
      </ul>
      {cert ? (
        <dl className="cert-details">
          <dt>대상</dt>
          <dd>{cert.subject}</dd>
          <dt>발급자</dt>
          <dd>{cert.issuer}</dd>
          <dt>유효 기간</dt>
          <dd>
            {cert.validFrom} ~ {cert.validUntil}
          </dd>
          <dt>SHA-256 지문</dt>
          <dd className="mono">{cert.sha256Fingerprint}</dd>
        </dl>
      ) : (
        !error && <p className="muted">인증서 정보를 가져오는 중…</p>
      )}
      {error && <p className="error-text inline">{error}</p>}
      <p className="muted small">
        서버 관리자에게 받은 지문과 같은지 확인하세요. 신뢰하면 이 인증서는 svn에 영구 저장되어, 이 Mac의 svn 명령줄
        도구에서도 신뢰됩니다. 인증서가 바뀌면 다시 묻습니다.
      </p>
    </Modal>
  );
}
