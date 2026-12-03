import { useEffect, useState } from "react";
import { TextField } from "../components/Controls";
import { LogoMark } from "../components/LogoMark";
import { WindowFrame } from "../components/WindowFrame";
import { Icon } from "../design/icons";
import { api } from "../lib/api";
import { t } from "../lib/i18n";
import { isTorrentLink, looksLikeUrl } from "../lib/present";
import { hexEncode } from "../lib/route";
import { checkMirrors, mirrorSources } from "../lib/mirrors";
import { MirrorList } from "../components/MirrorList";
import { readClipboardText, win } from "../lib/win";

export default function AddUrlWindow() {
  const [url, setUrl] = useState("");
  const [auth, setAuth] = useState(false);
  const [user, setUser] = useState("");
  const [pass, setPass] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [showMirrors, setShowMirrors] = useState(false);
  const [mirrorText, setMirrorText] = useState("");

  useEffect(() => {
    void readClipboardText().then((text) => {
      const v = text.trim();
      if (looksLikeUrl(v)) setUrl((cur) => cur || v);
    });
  }, []);

  // A Hugging Face model's name ("Qwen/Qwen3-8B") opens the model window.
  const model = /^(datasets\/)?[A-Za-z0-9][\w-]*\/[\w.-]+$/.test(url.trim());
  const valid = model || looksLikeUrl(url) || /^ftps?:\/\//i.test(url.trim());
  const torrent = isTorrentLink(url);
  const mirrorStatus = checkMirrors(url, mirrorText);
  const mirrors = { valid: mirrorSources(mirrorStatus) };
  const canMirror = !model && !torrent && /^https?:\/\//i.test(url.trim());

  const submit = async () => {
    if (!valid || busy) return;
    setBusy(true);
    setError("");
    try {
      if (model) await api.openWindow("model", hexEncode(url.trim()));
      else if (torrent) await api.openWindow("torrent", hexEncode(url.trim()));
      else
        await api.addUrl({
          url: url.trim(),
          username: auth ? user : undefined,
          password: auth ? pass : undefined,
          mirrors: canMirror && showMirrors ? mirrors.valid : undefined,
        });
      await win.close();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <WindowFrame kind="addurl" title={t("Add URL")} icon={<LogoMark size={18} glass="indigo" />} className="addurl">
      <div className="wbody">
        <div className="field">
          <span className="field__label">{t("Address")}</span>
          <TextField
            value={url}
            onChange={(v) => {
              setUrl(v);
              setError("");
            }}
            label={t("Download address")}
            icon={torrent ? "magnet" : "link"}
            mono
            autoFocus
            placeholder={t("https://… , ftp://… or magnet:?…")}
            invalid={!!error}
            onEnter={submit}
          />
          <span className={`field__hint${error ? " text-danger" : ""}`}>
            {error || (torrent ? t("Torrent — you will choose the files next.") : t("Prism checks the address and shows the Download File dialog."))}
          </span>
        </div>
        <button type="button" className="disclose" aria-expanded={auth} onClick={() => setAuth(!auth)}>
          <Icon name={auth ? "chevron-down" : "chevron-right"} size={12} strokeWidth={2.2} /> {t("Use a user name and password")}
        </button>
        {auth && (
          <div className="row2">
            <TextField value={user} onChange={setUser} label={t("User name")} placeholder={t("User name")} icon="user" />
            <TextField value={pass} onChange={setPass} label={t("Password")} placeholder={t("Password")} type="password" icon="key" onEnter={submit} />
          </div>
        )}
        {canMirror && (
          <>
            <button type="button" className="disclose" aria-expanded={showMirrors} onClick={() => setShowMirrors(!showMirrors)}>
              <Icon name={showMirrors ? "chevron-down" : "chevron-right"} size={12} strokeWidth={2.2} /> {t("Download from mirrors too")}
              {mirrors.valid.length > 0 && ` (${mirrors.valid.length})`}
            </button>
            {showMirrors && (
              <div className="field">
                <textarea
                  className="textarea"
                  aria-label={t("Mirrors")}
                  rows={3}
                  spellCheck={false}
                  value={mirrorText}
                  placeholder={"https://mirror1.example.org/file.iso\nhttps://mirror2.example.org/file.iso"}
                  onChange={(e) => setMirrorText(e.target.value)}
                />
                <MirrorList list={mirrorStatus} />
              </div>
            )}
          </>
        )}
      </div>
      <footer className="dialog__footer">
        <span className="spacer" />
        <button type="button" className="btn btn--ghost" onClick={() => void win.close()}>
          {t("Cancel")}
        </button>
        <button type="button" className="btn btn--primary" disabled={!valid || busy} onClick={submit}>
          {busy ? t("Checking…") : t("Continue")}
        </button>
      </footer>
    </WindowFrame>
  );
}
