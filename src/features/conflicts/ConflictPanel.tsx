import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { commands, type Conflict, type FileDiff, type ResolveChoice } from "../../lib/bindings";
import { setPref, usePrefs } from "../../lib/prefs";
import { appErrorOf, describeError, unwrap } from "../../lib/ipc";
import { ConfirmDialog } from "../actions/ConfirmDialog";
import { useServerAuth } from "../auth/ServerAuth";


type Props = {
  root: string;
  /** For the login prompt: tree conflict choices may contact the server. */
  repositoryRoot: string;
  path: string;
  /** Changes whenever the status is refreshed, so the panel re-reads svn. */
  refreshKey: number;
  onResolved: (message: string) => void;
};

/** Names for the two sides, in the words of the operation that conflicted. */
function sides(c: Conflict) {
  const right = c.rightRevision != null ? ` r${c.rightRevision}` : "";
  return c.operation === "merge"
    ? { mine: "내 작업본", theirs: `병합해 온 변경${right}` }
    : { mine: "내 변경", theirs: `서버${right}` };
}

const TREE_ACTIONS: Record<string, string> = {
  edit: "수정",
  delete: "삭제",
  add: "추가",
  replace: "교체",
};
const TREE_REASONS: Record<string, string> = {
  edit: "수정함",
  delete: "삭제함",
  missing: "파일이 없음",
  obstructed: "다른 종류의 항목이 있음",
  obstruction: "같은 이름의 항목이 이미 있음",
  add: "같은 이름으로 추가함",
  replace: "교체함",
  unversioned: "버전 관리 안 되는 항목이 있음",
  "moved-away": "다른 곳으로 옮김",
  "moved-here": "이곳으로 옮겨 옴",
};

/** Side names for tree conflicts. No revision: for a merge it is the end
 * of the merged range, not the revision that made the change. */
function treeSides(c: Conflict) {
  return { mine: sides(c).mine, theirs: c.operation === "merge" ? "병합해 온 브랜치" : "서버" };
}

function treeDescription(c: Conflict) {
  const { mine, theirs } = treeSides(c);
  const action = TREE_ACTIONS[c.treeAction ?? ""] ?? c.treeAction ?? "변경";
  const reason = TREE_REASONS[c.treeReason ?? ""] ?? c.treeReason ?? "변경함";
  const what = `${theirs}에서 ${action}했는데, ${mine}에서는 ${reason}.`;
  const has = (choice: ResolveChoice) => c.choices.includes(choice);
  if (c.treeReason === "moved-away" && has("mineConflict")) {
    return `${what} 받은 수정을 옮긴 파일에 적용할 수 있습니다.`;
  }
  if (c.treeAction === "delete" && has("acceptDeletion")) {
    return `${what} 이름만 바꾼 것이었다면 svn이 자동으로 따라갔을 것이므로, 실제로 삭제된 경우입니다. ${mine} 파일을 남길지(커밋하면 다시 올라감), 삭제를 받아들일지 고르세요.`;
  }
  if (c.treeAction === "edit" && has("followMove")) {
    return `${what} 들어온 수정을 적용할 파일이 없습니다. "들어온 수정 보기"로 내용을 보고, 필요하면 직접 옮긴 뒤 해결하세요. 해결하면 들어온 수정은 버려집니다.`;
  }
  if (c.treeAction === "add" && has("theirsFull")) {
    return `${what} 양쪽에서 같은 이름의 파일을 따로 만들었습니다. ${mine} 파일을 남기거나 ${theirs} 파일로 바꿀 수 있습니다.`;
  }
  return `${what} 해결됨으로 표시하면 지금 로컬 상태가 그대로 남습니다.`;
}

/** Label of a tree conflict choice. */
function treeLabel(c: Conflict, choice: ResolveChoice): string {
  const { mine, theirs } = treeSides(c);
  switch (choice) {
    case "followMove":
      return "이름 바뀐 곳 다시 찾기";
    case "mineConflict":
      return "옮긴 파일에 받은 수정 적용";
    case "acceptDeletion":
      return "삭제 받아들이기…";
    case "theirsFull":
      return `${theirs} 파일로 바꾸기…`;
    case "working":
      if (c.treeAction === "delete" || c.treeAction === "add") return `${mine} 파일 유지`;
      if (c.treeAction === "edit") return "들어온 수정 버리고 해결";
      return "현재 상태로 해결됨 표시";
    default:
      return choice;
  }
}

function diffText(d: FileDiff): string {
  const sign = { added: "+", removed: "-", context: " ", noNewline: "\\" } as const;
  return d.hunks.map((h) => [h.header, ...h.lines.map((l) => sign[l.kind] + l.text)].join("\n")).join("\n");
}

/** Details of a conflicted path and the ways to resolve it. */
export function ConflictPanel({ root, repositoryRoot, path, refreshKey, onResolved }: Props) {
  const queryClient = useQueryClient();
  const withServerAuth = useServerAuth();
  const [incoming, setIncoming] = useState<FileDiff | null>(null);
  const conflicts = useQuery({
    queryKey: ["conflicts", root, path, refreshKey],
    queryFn: () => unwrap(commands.getConflicts(root, path)),
  });
  const tools = useQuery({ queryKey: ["mergeTools"], queryFn: () => commands.listMergeTools(), staleTime: Infinity });
  const { mergeTool: toolId } = usePrefs();
  const tool = tools.data?.find((t) => t.id === toolId) ?? tools.data?.[0];

  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [confirm, setConfirm] = useState<{ choice: ResolveChoice; force: boolean; title: string; message: string } | null>(
    null,
  );

  async function resolve(choice: ResolveChoice, force = false) {
    setPending(true);
    setError(null);
    try {
      const free = await withServerAuth(repositoryRoot, () => unwrap(commands.resolveConflict(root, path, choice, force)));
      if (!free && choice === "followMove") {
        setError("svn이 이름 변경을 찾지 못했습니다. 정말 삭제(또는 수정)된 것이니 다른 방법을 고르세요.");
        return;
      }
      onResolved(
        choice === "followMove"
          ? `${path}: svn이 이름 바뀐 곳을 찾아 변경을 합쳤습니다. 결과를 확인하고 커밋하세요.`
          : choice === "acceptDeletion"
            ? `${path}: 삭제를 받아들였습니다. 지운 파일은 휴지통에 있습니다.`
            : `${path} 충돌을 해결했습니다. 이제 커밋할 수 있습니다.`,
      );
    } catch (e) {
      if (appErrorOf(e)?.kind === "conflictMarkersRemain") {
        setConfirm({
          choice,
          force: true,
          title: "충돌 표시가 남아 있음",
          message: "파일에 아직 <<<<<<< / >>>>>>> 충돌 표시가 있습니다. 그래도 지금 내용 그대로 해결됨으로 표시할까요? 표시 줄도 함께 커밋됩니다.",
        });
      } else {
        setError(describeError(e));
      }
    } finally {
      setPending(false);
      void queryClient.invalidateQueries({ queryKey: ["status", root] });
    }
  }

  async function showIncoming() {
    setError(null);
    setPending(true);
    try {
      setIncoming(await withServerAuth(repositoryRoot, () => unwrap(commands.getIncomingDiff(root, path))));
    } catch (e) {
      setError(describeError(e));
    } finally {
      setPending(false);
    }
  }

  function chooseTree(c: Conflict, choice: ResolveChoice) {
    const { mine, theirs } = treeSides(c);
    if (choice === "acceptDeletion") {
      setConfirm({
        choice,
        force: false,
        title: "삭제 받아들이기",
        message: `${theirs}처럼 이 항목을 지웁니다. ${mine}의 수정도 함께 지워지며, 파일은 휴지통으로 옮겨집니다.${c.operation === "merge" ? " 커밋하면 저장소에서도 삭제됩니다." : ""}`,
      });
    } else if (choice === "theirsFull") {
      setConfirm({
        choice,
        force: false,
        title: `${theirs} 파일로 바꾸기`,
        message: `파일 내용을 ${theirs}의 파일로 바꿉니다. 지금 ${mine} 파일의 내용은 사라집니다.`,
      });
    } else {
      void resolve(choice);
    }
  }

  async function openTool() {
    if (!tool) return;
    setError(null);
    try {
      await unwrap(commands.openMergeTool(root, path, tool.id));
    } catch (e) {
      setError(describeError(e));
    }
  }

  function askFull(choice: "mineFull" | "theirsFull", c: Conflict) {
    const s = sides(c);
    const keep = choice === "mineFull" ? s.mine : s.theirs;
    const drop = choice === "mineFull" ? s.theirs : s.mine;
    setConfirm({
      choice,
      force: false,
      title: `${keep} 전체 사용`,
      message: `파일 전체를 ${keep} 쪽으로 바꿉니다. 충돌하지 않는 부분까지 ${drop}의 변경이 모두 버려집니다.`,
    });
  }

  if (conflicts.isPending) return <div className="conflict-panel">충돌 정보 확인 중…</div>;
  if (conflicts.isError) return <div className="conflict-panel error-text">{describeError(conflicts.error)}</div>;
  if (conflicts.data.length === 0) return null;

  return (
    <div className="conflict-panel">
      {conflicts.data.map((c, i) => {
        const s = sides(c);
        return (
          <section key={i}>
            {c.kind === "text" && (
              <>
                <h3>내용 충돌</h3>
                {c.binary ? (
                  <p>바이너리 파일이라 줄 단위로 합칠 수 없습니다. 한쪽 파일을 고르세요.</p>
                ) : (
                  <p>
                    {s.mine}과 {s.theirs}이(가) 같은 부분을 고쳤습니다. 아래 diff의 &lt;&lt;&lt;&lt;&lt;&lt;&lt; … &gt;&gt;&gt;&gt;&gt;&gt;&gt; 부분이 충돌입니다.
                  </p>
                )}
                {!c.binary && (
                  <div className="conflict-actions">
                    <button className="primary" disabled={pending} onClick={() => void resolve("mineConflict")} title="겹치지 않는 변경은 양쪽 모두 유지합니다">
                      충돌 부분은 {s.mine}
                    </button>
                    <button className="primary" disabled={pending} onClick={() => void resolve("theirsConflict")} title="겹치지 않는 변경은 양쪽 모두 유지합니다">
                      충돌 부분은 {s.theirs}
                    </button>
                  </div>
                )}
                {!c.binary && (
                  <div className="conflict-actions">
                    {tools.data && tools.data.length > 0 ? (
                      <>
                        <select value={tool?.id} onChange={(e) => setPref("mergeTool", e.target.value)} disabled={pending}>
                          {tools.data.map((t) => (
                            <option key={t.id} value={t.id}>
                              {t.name}
                            </option>
                          ))}
                        </select>
                        <button disabled={pending} onClick={() => void openTool()}>
                          머지 툴로 열기
                        </button>
                      </>
                    ) : (
                      <span className="hint">머지 툴이 없습니다 (VS Code 또는 Xcode의 FileMerge 지원). 편집기에서 직접 고쳐도 됩니다.</span>
                    )}
                    <button disabled={pending} onClick={() => void resolve("working")} title="머지 툴이나 편집기로 고친 내용을 그대로 씁니다">
                      편집 완료, 해결됨 표시
                    </button>
                  </div>
                )}
                <div className="conflict-actions secondary">
                  <button disabled={pending} onClick={() => askFull("mineFull", c)}>
                    {s.mine} 파일 전체 사용…
                  </button>
                  <button disabled={pending} onClick={() => askFull("theirsFull", c)}>
                    {s.theirs} 파일 전체 사용…
                  </button>
                </div>
              </>
            )}

            {c.kind === "property" && (
              <>
                <h3>속성 충돌</h3>
                {c.propRejectText && <pre className="prop-reject">{c.propRejectText}</pre>}
                <div className="conflict-actions">
                  <button disabled={pending} onClick={() => void resolve("working")}>
                    현재 속성 값으로 해결
                  </button>
                  <button disabled={pending} onClick={() => askFull("mineFull", c)}>
                    {s.mine} 값 사용…
                  </button>
                  <button disabled={pending} onClick={() => askFull("theirsFull", c)}>
                    {s.theirs} 값 사용…
                  </button>
                </div>
              </>
            )}

            {c.kind === "tree" && (
              <>
                <h3>트리 충돌</h3>
                <p>{treeDescription(c)}</p>
                <div className="conflict-actions">
                  {c.choices.map((choice, j) => (
                    <button
                      key={choice}
                      className={j === 0 ? "primary" : undefined}
                      disabled={pending}
                      onClick={() => chooseTree(c, choice)}
                    >
                      {treeLabel(c, choice)}
                    </button>
                  ))}
                  {c.treeAction === "edit" && c.leftUrl && c.incomingUrl && (
                    <button disabled={pending} onClick={() => (incoming ? setIncoming(null) : void showIncoming())}>
                      {incoming ? "들어온 수정 숨기기" : "들어온 수정 보기"}
                    </button>
                  )}
                </div>
                {pending && <p className="hint">처리 중… (svn이 저장소 이력을 찾는 데 시간이 걸릴 수 있습니다)</p>}
                {incoming && (
                  <pre className="prop-reject">{incoming.hunks.length > 0 ? diffText(incoming) : "들어온 내용 변경이 없습니다."}</pre>
                )}
              </>
            )}
          </section>
        );
      })}
      {error && <p className="error-text">{error}</p>}

      {confirm && (
        <ConfirmDialog
          title={confirm.title}
          message={confirm.message}
          paths={[path]}
          confirmLabel="계속"
          danger
          onConfirm={() => {
            const { choice, force } = confirm;
            setConfirm(null);
            void resolve(choice, force);
          }}
          onClose={() => setConfirm(null)}
        />
      )}
    </div>
  );
}
