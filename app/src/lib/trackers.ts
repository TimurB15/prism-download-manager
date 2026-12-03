/** What makes two tracker addresses the same tracker: scheme, host and path compared without
 * case or a trailing slash, and an http(s) port written out or left at its default. */
export function trackerKey(tracker: string): string {
  const s = tracker.trim();
  try {
    const u = new URL(s);
    const scheme = u.protocol.toLowerCase();
    const defaultPort = scheme === "http:" ? "80" : scheme === "https:" ? "443" : "";
    const port = u.port && u.port !== defaultPort ? `:${u.port}` : "";
    const path = u.pathname.replace(/\/+$/, "");
    return `${scheme}//${u.hostname.toLowerCase()}${port}${path}${u.search}`;
  } catch {
    return s.toLowerCase().replace(/\/+$/, "");
  }
}

/** The list with each tracker once (the first spelling kept), and the copies taken out. */
export function dedupeTrackers(list: string[]): { list: string[]; duplicates: string[] } {
  const seen = new Set<string>();
  const out: string[] = [];
  const duplicates: string[] = [];
  for (const raw of list) {
    const t = raw.trim();
    if (!t) continue;
    const key = trackerKey(t);
    if (seen.has(key)) duplicates.push(t);
    else {
      seen.add(key);
      out.push(t);
    }
  }
  return { list: out, duplicates };
}
