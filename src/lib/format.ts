const pad = (n: number) => String(n).padStart(2, "0");

/** `2026-11-30T04:58:15.12Z` → `2026-11-30 13:58` in local time. */
export function formatDate(iso: string | null | undefined): string {
  if (!iso) return "";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

export function firstLine(text: string): string {
  const line = text.split("\n", 1)[0].trim();
  return line || "(메시지 없음)";
}

/** svn URLs are percent-encoded (`%ED%95%9C`); show them readable. */
export function displayUrl(url: string): string {
  try {
    return decodeURI(url);
  } catch {
    return url;
  }
}
