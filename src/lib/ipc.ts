import type { AppError, CertFailure } from "./bindings";

/** Thrown by `unwrap` so React Query sees command failures as errors. */
export class CommandError extends Error {
  constructor(readonly error: AppError) {
    super(describeError(error));
  }
}

type CommandResult<T> = { status: "ok"; data: T } | { status: "error"; error: AppError };

/** Turns a tauri-specta result into a value or a thrown `CommandError`. */
export async function unwrap<T>(result: Promise<CommandResult<T>>): Promise<T> {
  const res = await result;
  if (res.status === "error") throw new CommandError(res.error);
  return res.data;
}

export function appErrorOf(e: unknown): AppError | null {
  if (e instanceof CommandError) return e.error;
  return isAppError(e) ? e : null;
}

const SVN_ERROR_HINTS: Record<string, string> = {
  E155007: "이 폴더는 SVN 워킹카피가 아닙니다.",
  E155004: "워킹카피가 잠겨 있습니다. 툴바의 Cleanup을 실행한 뒤 다시 시도하세요.",
  E155015: "충돌이 남아 있는 파일이 있습니다. 충돌을 먼저 해결하세요.",
  E195020: "워킹카피의 리비전이 섞여 있습니다. Update한 뒤 다시 시도하세요.",
  E160028: "서버에 더 최신 변경이 있습니다. 업데이트한 뒤 다시 커밋하세요.",
  E155011: "서버에 더 최신 변경이 있습니다. 업데이트한 뒤 다시 커밋하세요.",
  E160024: "서버에 더 최신 변경이 있습니다. 업데이트한 뒤 다시 커밋하세요.",
  E170013: "서버에 연결할 수 없습니다. 주소와 네트워크를 확인하세요.",
  E170000: "저장소 주소가 올바르지 않습니다.",
  E160013: "저장소에 그런 경로가 없습니다.",
};

export const CERT_FAILURE_LABELS: Record<CertFailure, string> = {
  unknownCa: "발급 기관을 신뢰할 수 없음 (자체 서명 또는 사내 인증서)",
  cnMismatch: "인증서의 호스트 이름이 접속 주소와 다름",
  expired: "인증서가 만료됨",
  notYetValid: "인증서가 아직 유효 기간 전임",
  other: "기타 인증서 오류",
};

export function describeError(error: unknown): string {
  const e = appErrorOf(error);
  if (!e) return String(error);

  switch (e.kind) {
    case "svnNotFound":
      return "svn을 찾을 수 없습니다. Homebrew로 설치하세요: brew install subversion";
    case "authRequired":
      return "서버 로그인이 필요합니다.";
    case "accessDenied":
      return `이 계정에는 권한이 없습니다.\n\n${e.message}`;
    case "certificateUntrusted":
      return `서버 인증서를 신뢰할 수 없습니다: ${e.failures.map((f) => CERT_FAILURE_LABELS[f]).join(", ")}`;
    case "svnFailed": {
      const hint = e.errorCodes.map((c) => SVN_ERROR_HINTS[c]).find(Boolean);
      return hint ? `${hint}\n\n${e.message}` : e.message;
    }
    case "localChanges":
      return `로컬 변경 ${e.count}개가 있습니다. 커밋하거나 되돌린 뒤 다시 시도하세요.`;
    case "alreadyExists":
      return `이미 같은 이름이 있습니다: ${decodeURI(e.url)}`;
    case "conflictMarkersRemain":
      return `${e.path}에 충돌 표시(<<<<<<<)가 남아 있습니다.`;
    case "notOpened":
      return `워킹카피가 열려 있지 않습니다: ${e.root}`;
    case "cancelled":
      return "취소되었습니다.";
    case "invalidInput":
    case "internal":
      return e.message;
  }
}

export function isCancelled(error: unknown): boolean {
  return appErrorOf(error)?.kind === "cancelled";
}

function isAppError(e: unknown): e is AppError {
  return typeof e === "object" && e !== null && "kind" in e;
}
