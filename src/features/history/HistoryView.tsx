import { useEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { useInfiniteQuery } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import { commands, type LogEntry, type WorkingCopyInfo } from "../../lib/bindings";
import { describeError, isCancelled, unwrap } from "../../lib/ipc";
import { displayUrl, firstLine, formatDate } from "../../lib/format";
import { useServerAuth } from "../auth/ServerAuth";
import { RevisionDetail } from "./RevisionDetail";

const PAGE = 100;
/** Search filters each page, so fetch bigger pages to find matches faster. */
const SEARCH_PAGE = 500;
/** Pages fetched automatically per search before asking to continue. */
const SEARCH_AUTO_PAGES = 10;
const ROW_HEIGHT = 28;

/** Revision list (left) and the selected revision (right). */
export function HistoryView({
  info,
  onRevert,
}: {
  info: WorkingCopyInfo;
  /** Undo a revision in the working copy (null while that is unavailable, with the reason). */
  onRevert: ((entry: LogEntry, isMerge: boolean) => void) | string;
}) {
  const root = info.root;
  const withServerAuth = useServerAuth();
  const [searchInput, setSearchInput] = useState("");
  const [search, setSearch] = useState("");
  const [selectedRev, setSelectedRev] = useState<number | null>(null);
  const [autoPages, setAutoPages] = useState(SEARCH_AUTO_PAGES);

  // Debounce typing; Enter applies immediately.
  useEffect(() => {
    const t = setTimeout(() => setSearch(searchInput.trim()), 400);
    return () => clearTimeout(t);
  }, [searchInput]);
  // A new search starts a new list: select its first match instead of keeping
  // a revision that may not be in the results.
  useEffect(() => {
    setAutoPages(SEARCH_AUTO_PAGES);
    setSelectedRev(null);
  }, [search]);

  const log = useInfiniteQuery({
    queryKey: ["log", root, search],
    queryFn: ({ pageParam }) =>
      withServerAuth(info.repositoryRoot, () =>
        unwrap(commands.getLog(root, pageParam, search ? SEARCH_PAGE : PAGE, search || null)),
      ),
    initialPageParam: null as number | null,
    getNextPageParam: (last) => last.nextStart ?? undefined,
    // History is fetched from the server; only refresh when asked, so a
    // background refetch never pops up a login dialog.
    staleTime: Infinity,
    refetchOnWindowFocus: false,
  });

  const entries = useMemo(() => log.data?.pages.flatMap((p) => p.entries) ?? [], [log.data]);
  const pagesLoaded = log.data?.pages.length ?? 0;
  const scannedTo = log.data?.pages[pagesLoaded - 1]?.nextStart;
  const selected = entries.find((e) => e.revision === selectedRev) ?? null;

  const scrollRef = useRef<HTMLDivElement>(null);
  const virtualizer = useVirtualizer({
    count: entries.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => ROW_HEIGHT,
    overscan: 20,
  });
  const items = virtualizer.getVirtualItems();
  const lastIndex = items.length ? items[items.length - 1].index : -1;

  // Load more when the end of the list comes into view. While searching, stop
  // after a batch of pages and let the user decide to keep scanning.
  const searchPaused = search !== "" && pagesLoaded >= autoPages;
  useEffect(() => {
    if (!log.hasNextPage || log.isFetchingNextPage || log.isError || searchPaused) return;
    if (lastIndex >= entries.length - 10) void log.fetchNextPage();
  }, [lastIndex, entries.length, log, searchPaused]);

  useEffect(() => {
    if (selectedRev === null && entries.length > 0) setSelectedRev(entries[0].revision);
  }, [entries, selectedRev]);

  function onKeyDown(e: KeyboardEvent) {
    const index = entries.findIndex((x) => x.revision === selectedRev);
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    e.preventDefault();
    const next = e.key === "ArrowDown" ? Math.min(index + 1, entries.length - 1) : Math.max(index - 1, 0);
    if (entries[next]) {
      setSelectedRev(entries[next].revision);
      virtualizer.scrollToIndex(next);
    }
  }

  // Log paths are decoded (e.g. a Korean branch name), the URL is not.
  const basePath = displayUrl(info.relativeUrl).replace(/^\^/, "").replace(/\/$/, "");

  return (
    <>
      <main className="content">
        <div className="content-header">
          <input
            className="search"
            type="search"
            placeholder="메시지, 작성자, 경로, r번호 검색"
            value={searchInput}
            onChange={(e) => setSearchInput(e.target.value)}
            onKeyDown={(e) => e.key === "Enter" && setSearch(searchInput.trim())}
          />
          <button
            onClick={() => {
              setSelectedRev(null);
              void log.refetch();
            }}
            disabled={log.isFetching}
          >
            {log.isFetching && !log.isFetchingNextPage ? "불러오는 중…" : "새로고침"}
          </button>
        </div>

        <div className="content-body history-list" ref={scrollRef} tabIndex={0} onKeyDown={onKeyDown}>
          {log.isPending ? (
            <p className="placeholder">히스토리 불러오는 중…</p>
          ) : log.isError && entries.length === 0 ? (
            <div className="error-text">
              {isCancelled(log.error) ? "서버 로그인이 필요합니다." : describeError(log.error)}{" "}
              <button onClick={() => void log.refetch()}>다시 시도</button>
            </div>
          ) : entries.length === 0 && !log.hasNextPage ? (
            <p className="placeholder">{search ? "검색 결과가 없습니다." : "커밋이 없습니다."}</p>
          ) : (
            <div style={{ height: virtualizer.getTotalSize(), position: "relative" }}>
              {items.map((item) => {
                const e = entries[item.index];
                return (
                  <div
                    key={e.revision}
                    className={`log-row${e.revision === selectedRev ? " selected" : ""}`}
                    style={{ height: ROW_HEIGHT, transform: `translateY(${item.start}px)` }}
                    onClick={() => setSelectedRev(e.revision)}
                  >
                    <span className="rev">r{e.revision}</span>
                    <span className="msg" title={e.message}>
                      {firstLine(e.message)}
                    </span>
                    <span className="author">{e.author ?? ""}</span>
                    <span className="date">{formatDate(e.date)}</span>
                  </div>
                );
              })}
            </div>
          )}
        </div>

        <div className="history-footer">
          {log.isFetchingNextPage
            ? "더 불러오는 중…"
            : log.isError && entries.length > 0
              ? describeError(log.error)
              : search
                ? `${entries.length}건 찾음`
                : `${entries.length}개 리비전`}
          {search && log.hasNextPage && scannedTo != null && <span className="muted"> · r{scannedTo + 1}까지 검색함</span>}
          {searchPaused && log.hasNextPage && !log.isFetchingNextPage && (
            <button onClick={() => setAutoPages((n) => n + SEARCH_AUTO_PAGES)}>계속 검색</button>
          )}
        </div>
      </main>

      <aside className="detail">
        {selected ? (
          <RevisionDetail
            key={selected.revision}
            root={root}
            repositoryRoot={info.repositoryRoot}
            entry={selected}
            basePath={basePath}
            onRevert={onRevert}
          />
        ) : (
          <p className="placeholder">리비전을 선택하세요.</p>
        )}
      </aside>
    </>
  );
}
