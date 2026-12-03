import { Icon } from "../design/icons";
import { t } from "../lib/i18n";
import { hostOf, type MirrorStatus } from "../lib/mirrors";

const ofLabel = (of: string) => (of === "main" ? t("the main link") : (hostOf(of) ?? of));

function mirrorNote(m: MirrorStatus): string {
  switch (m.kind) {
    case "source":
      return t("New source");
    case "sameLink":
      return t("Duplicate of {of} — skipped", { of: ofLabel(m.of) });
    case "sameServer":
      return t("Same server as {of} — skipped", { of: ofLabel(m.of) });
    case "invalid":
      return t("Not an http(s) link — skipped");
  }
}

/** Each pasted mirror with what Prism does with it, and how many servers the download uses.
 * `servers` = sources the download already has (its own link plus earlier mirrors). */
export function MirrorList({ list, servers = 1 }: { list: MirrorStatus[]; servers?: number }) {
  const sources = list.filter((m) => m.kind === "source").length;
  const skipped = list.length - sources;
  if (list.length === 0) {
    return <span className="field__hint">{t("Paste other links to the same file, one per line — Prism downloads parts from all of them at once")}</span>;
  }
  return (
    <>
      <span className="field__hint">
        {t("Downloading from {count} servers", { count: sources + servers })}
        {skipped > 0 && ` · ${t("{count} skipped", { count: skipped })}`}
        {" · "}
        {t("Prism also skips any whose file size differs")}
      </span>
      <ul className="mirrorlist" aria-label={t("Mirrors")}>
        {list.map((m, i) => (
          <li key={i} className={`mirrorlist__item mirrorlist__item--${m.kind === "source" ? "ok" : "skip"}`}>
            <Icon name={m.kind === "source" ? "check" : "close"} size={12} strokeWidth={2.4} />
            <span className="mirrorlist__url" title={m.url}>
              {m.url}
            </span>
            <span className="mirrorlist__note">{mirrorNote(m)}</span>
          </li>
        ))}
      </ul>
    </>
  );
}
