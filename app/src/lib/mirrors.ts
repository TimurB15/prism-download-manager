import { trackerKey as urlKey } from "./trackers";

/** What Prism does with one line of the mirrors list. */
export type MirrorStatus =
  /** A server no other source uses: it joins the download. */
  | { kind: "source"; url: string; host: string }
  /** The same link as the main address or an earlier line. */
  | { kind: "sameLink"; url: string; of: string }
  /** Another link on a server already used: no extra speed, so skipped. */
  | { kind: "sameServer"; url: string; host: string; of: string }
  /** Not an http(s) link. */
  | { kind: "invalid"; url: string };

export function hostOf(url: string): string | null {
  try {
    const u = new URL(url.trim());
    return /^https?:$/i.test(u.protocol) && u.hostname ? u.hostname.toLowerCase() : null;
  } catch {
    return null;
  }
}

/** Every non-empty line of `text` (one link per line, or comma-separated) with its status,
 * judged against the main address, the download's `existing` mirrors and the lines above. */
export function checkMirrors(main: string, text: string, existing: string[] = []): MirrorStatus[] {
  const mainHost = hostOf(main);
  const links = new Map<string, string>([[urlKey(main), "main"]]);
  const hosts = new Map<string, string>(mainHost ? [[mainHost, "main"]] : []);
  for (const e of existing) {
    links.set(urlKey(e), e);
    const h = hostOf(e);
    if (h && !hosts.has(h)) hosts.set(h, e);
  }
  const out: MirrorStatus[] = [];
  for (const raw of text.split(/[\n,]/)) {
    const url = raw.trim();
    if (!url) continue;
    const host = hostOf(url);
    if (!host) {
      out.push({ kind: "invalid", url });
      continue;
    }
    const key = urlKey(url);
    const sameLink = links.get(key);
    if (sameLink) {
      out.push({ kind: "sameLink", url, of: sameLink });
      continue;
    }
    links.set(key, url);
    const sameServer = hosts.get(host);
    if (sameServer) {
      out.push({ kind: "sameServer", url, host, of: sameServer });
      continue;
    }
    hosts.set(host, url);
    out.push({ kind: "source", url, host });
  }
  return out;
}

/** The links that join the download: one per server. */
export const mirrorSources = (list: MirrorStatus[]): string[] => list.filter((m) => m.kind === "source").map((m) => m.url);
