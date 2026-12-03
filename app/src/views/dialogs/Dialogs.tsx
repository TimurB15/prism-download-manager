import { useEffect, useState } from "react";
import { Checkbox, Field, RateField, Segmented, Select, Stepper, TextArea, TextField } from "../../components/Controls";
import { Modal } from "../../components/Modal";
import { FileTile } from "../../components/Visuals";
import { Icon, type IconName } from "../../design/icons";
import { actions } from "../../lib/actions";
import { api, type ItemPatch, type WebSourceCheck } from "../../lib/api";
import { formatBytes } from "../../lib/format";
import { t, tr } from "../../lib/i18n";
import { CATEGORY_ICON_CHOICES, categoryIcon, displayName } from "../../lib/present";
import { useApp, useCategoriesShown } from "../../lib/store";
import type { Category } from "../../lib/types";
import { attempt, toast, useUi } from "../../lib/ui";
import { pickFolder } from "../../lib/win";
import { propertiesTitle, showInFolderLabel } from "../../lib/platform";
import { checkMirrors, mirrorSources } from "../../lib/mirrors";
import { MirrorList } from "../../components/MirrorList";

/** Renders whichever small in-window dialog is open. */
export function Dialogs() {
  const dialog = useUi((s) => s.dialog);
  const close = useUi((s) => s.closeDialog);
  return (
    <>
      <CategoryDialog open={dialog?.kind === "category"} category={dialog?.kind === "category" ? dialog.category : undefined} onClose={close} />
      <PropertiesDialog id={dialog?.kind === "properties" ? dialog.id : null} onClose={close} />
      <DeleteDialog state={dialog?.kind === "delete" ? dialog : null} onClose={close} />
      <BatchDialog open={dialog?.kind === "batch"} onClose={close} />
      <SpeedLimitDialog ids={dialog?.kind === "speedLimit" ? dialog.ids : null} onClose={close} />
      <RefreshUrlDialog id={dialog?.kind === "refreshUrl" ? dialog.id : null} onClose={close} />
      <AddSourcesDialog id={dialog?.kind === "addSources" ? dialog.id : null} onClose={close} />
      <RedownloadDialog ids={dialog?.kind === "redownload" ? dialog.ids : null} onClose={close} />
    </>
  );
}

async function browse(current: string, set: (v: string) => void) {
  const p = await pickFolder(current || undefined);
  if (p) set(p);
}

// ---------------------------------------------------------------------------------------

function CategoryDialog({ open, category, onClose }: { open: boolean; category?: Category; onClose: () => void }) {
  const [name, setName] = useState("");
  const [exts, setExts] = useState("");
  const [dir, setDir] = useState("");
  const [icon, setIcon] = useState<IconName>("custom-folder");
  useEffect(() => {
    if (!open) return;
    setIcon(category ? categoryIcon(category) : "custom-folder");
    setName(category?.name ?? "");
    setExts(category?.extensions.join(" ") ?? "");
    setDir(category?.saveDir ?? "");
  }, [open, category]);
  const save = async () => {
    if (!name.trim()) return;
    const cats = useApp.getState().categories;
    const c: Category = {
      id: category?.id ?? (name.trim().toLowerCase().replace(/[^a-z0-9]+/g, "-") || `cat-${Date.now()}`),
      name: name.trim(),
      // A built-in category left on its own icon keeps the core's name for it.
      icon: category && icon === categoryIcon({ id: category.id, builtin: category.builtin }) ? category.icon : icon,
      extensions: exts.split(/[\s,;]+/).map((e) => e.replace(/^\./, "").toLowerCase()).filter(Boolean),
      saveDir: dir.trim() || null,
      builtin: category?.builtin ?? false,
      position: category?.position ?? cats.length,
    };
    const res = await attempt(api.upsertCategory(c), t("Could not save the category"));
    if (res) {
      useApp.setState({ categories: res });
      onClose();
    }
  };
  return (
    <Modal
      open={open}
      onClose={onClose}
      title={category ? t("Edit category") : t("New category")}
      icon={<Icon name="custom-folder" size={18} className="text-accent" />}
      footer={
        <>
          {category && !category.builtin && (
            <button
              type="button"
              className="btn btn--danger"
              onClick={async () => {
                const res = await attempt(api.deleteCategory(category.id), t("Could not delete the category"));
                if (res) {
                  useApp.setState({ categories: res });
                  onClose();
                }
              }}
            >
              {t("Delete")}
            </button>
          )}
          <span className="spacer" />
          <button type="button" className="btn btn--ghost" onClick={onClose}>
            {t("Cancel")}
          </button>
          <button type="button" className="btn btn--primary" disabled={!name.trim()} onClick={save}>
            {category ? t("Save") : t("Create category")}
          </button>
        </>
      }
    >
      <Field label={t("Name")}>
        <TextField value={name} onChange={setName} label={t("Category name")} placeholder={t("e.g. Fonts")} autoFocus onEnter={save} />
      </Field>
      <Field label={t("Icon")}>
        <div className="iconpick" role="radiogroup" aria-label={t("Icon")}>
          {CATEGORY_ICON_CHOICES.map((n) => (
            <button key={n} type="button" role="radio" aria-checked={icon === n} aria-label={n} className={`iconpick__btn${icon === n ? " on" : ""}`} onClick={() => setIcon(n)}>
              <Icon name={n} size={16} />
            </button>
          ))}
        </div>
      </Field>
      <Field label={t("File extensions")} hint={t("Separated by spaces. New downloads with these extensions go to this category.")}>
        <TextField value={exts} onChange={setExts} label={t("Extensions")} placeholder="ttf otf woff2" mono />
      </Field>
      <Field label={t("Save folder")} hint={t("Leave empty to use the default download folder.")}>
        <div className="withbtn">
          <TextField value={dir} onChange={setDir} icon="folder" label={t("Save folder")} placeholder={t("Default folder")} />
          <button type="button" className="btn" onClick={() => void browse(dir, setDir)}>
            {t("Browse…")}
          </button>
        </div>
      </Field>
    </Modal>
  );
}

// ---------------------------------------------------------------------------------------

function PropertiesDialog({ id, onClose }: { id: string | null; onClose: () => void }) {
  const item = useApp((s) => (id ? s.items[id] : undefined));
  const categories = useApp((s) => s.categories);
  const showCats = useCategoriesShown();
  const maxConn = useApp((s) => s.settings?.downloads.maxConnections ?? 32);
  const [f, setF] = useState<Required<Pick<ItemPatch, "fileName" | "saveDir" | "description" | "category" | "connections" | "url">> & { checksum: string; username: string; password: string }>({
    fileName: "",
    saveDir: "",
    description: "",
    category: "",
    connections: 8,
    url: "",
    checksum: "",
    username: "",
    password: "",
  });
  useEffect(() => {
    if (item)
      setF({ fileName: item.fileName, saveDir: item.saveDir, description: item.description, category: item.category, connections: item.connections, url: item.url, checksum: item.checksum ?? "", username: "", password: "" });
    // reset the form only when another item is opened
  }, [id]);
  if (!item) return <Modal open={false} onClose={onClose}>{null}</Modal>;
  const set = <K extends keyof typeof f>(k: K, v: (typeof f)[K]) => setF((o) => ({ ...o, [k]: v }));
  const save = async () => {
    const patch: ItemPatch = {};
    if (f.fileName !== item.fileName) patch.fileName = f.fileName;
    if (f.saveDir !== item.saveDir) patch.saveDir = f.saveDir;
    if (f.description !== item.description) patch.description = f.description;
    if (f.category !== item.category) patch.category = f.category;
    if (f.connections !== item.connections) patch.connections = f.connections;
    if (f.url !== item.url) patch.url = f.url;
    if (f.checksum !== (item.checksum ?? "")) patch.checksum = f.checksum || null;
    if (f.username) {
      patch.username = f.username;
      patch.password = f.password;
    }
    if (Object.keys(patch).length) {
      const r = await attempt(api.updateItem(item.id, patch), t("Could not save the changes"));
      if (!r) return;
    }
    onClose();
  };
  return (
    <Modal
      open={!!id}
      onClose={onClose}
      width={560}
      title={propertiesTitle()}
      icon={<FileTile item={item} size={24} thumbWidth={36} />}
      footer={
        <>
          <button type="button" className="btn btn--ghost" onClick={() => actions.reveal(item.id)}>
            <Icon name="folder-open" size={15} /> {showInFolderLabel()}
          </button>
          <span className="spacer" />
          <button type="button" className="btn btn--ghost" onClick={onClose}>
            {t("Cancel")}
          </button>
          <button type="button" className="btn btn--primary" onClick={save}>
            {t("Save")}
          </button>
        </>
      }
    >
      <Field label={t("File name")}>
        <TextField value={f.fileName} onChange={(v) => set("fileName", v)} label={t("File name")} />
      </Field>
      <Field label={t("Address")}>
        <TextField value={f.url} onChange={(v) => set("url", v)} label={t("Address")} mono icon="link" />
      </Field>
      <Field label={t("Save to")}>
        <div className="withbtn">
          <TextField value={f.saveDir} onChange={(v) => set("saveDir", v)} icon="folder" label={t("Save folder")} />
          <button type="button" className="btn" onClick={() => void browse(f.saveDir, (v) => set("saveDir", v))}>
            {t("Browse…")}
          </button>
        </div>
      </Field>
      <div className="row2">
        {showCats && (
          <Field label={t("Category")}>
            <Select value={f.category} label={t("Category")} onChange={(v) => set("category", v)} options={categories.map((c) => ({ value: c.id, label: displayName(c.name), icon: categoryIcon(c) }))} />
          </Field>
        )}
        <Field label={t("Connections")}>
          <Stepper value={f.connections} min={1} max={maxConn} label={t("connections")} onChange={(v) => set("connections", v)} />
        </Field>
      </div>
      <Field label={t("Checksum")} hint={t("md5:…, sha1:… or sha256:… — verified when the download finishes.")}>
        <TextField value={f.checksum} onChange={(v) => set("checksum", v)} label={t("Checksum")} mono placeholder="sha256:…" />
      </Field>
      <div className="row2">
        <Field label={t("User name")}>
          <TextField value={f.username} onChange={(v) => set("username", v)} label={t("User name")} icon="user" placeholder={t("Unchanged")} />
        </Field>
        <Field label={t("Password")}>
          <TextField value={f.password} onChange={(v) => set("password", v)} label={t("Password")} type="password" icon="key" placeholder={t("Unchanged")} />
        </Field>
      </div>
      <Field label={t("Description")}>
        <TextArea value={f.description} onChange={(v) => set("description", v)} label={t("Description")} placeholder={t("Optional note")} />
      </Field>
    </Modal>
  );
}

// ---------------------------------------------------------------------------------------

/** "Download again" for finished downloads whose file is still on disk: the new download replaces it. */
function RedownloadDialog({ ids, onClose }: { ids: string[] | null; onClose: () => void }) {
  const first = useApp((s) => (ids ? s.items[ids[0]] : undefined));
  const n = ids?.length ?? 0;
  const run = () => {
    if (!ids) return;
    onClose();
    actions.redownload(ids);
  };
  return (
    <Modal
      open={!!ids}
      onClose={onClose}
      width={440}
      title={t("Download again?")}
      icon={<Icon name="download-again" size={18} className="text-accent" />}
      initialFocus="[data-autofocus]"
      footer={
        <>
          <span className="spacer" />
          <button type="button" className="btn btn--ghost" onClick={onClose}>
            {t("Cancel")}
          </button>
          <button type="button" className="btn btn--primary" data-autofocus onClick={run}>
            <Icon name="download-again" size={15} />
            {t("Download again")}
          </button>
        </>
      }
    >
      <p className="dialog-text">
        {n === 1
          ? t("“{name}” downloads again from the start, and the new file replaces the one on disk.", { name: first?.fileName ?? "" })
          : t("{count} downloads start again from the beginning, and the new files replace the ones on disk.", { count: n })}
      </p>
    </Modal>
  );
}

function DeleteDialog({ state, onClose }: { state: { ids: string[]; trash: boolean; withFiles?: boolean } | null; onClose: () => void }) {
  const useTrash = useApp((s) => s.settings?.general.useTrash ?? true);
  const first = useApp((s) => (state ? s.items[state.ids[0]] : undefined));
  const [files, setFiles] = useState(false);
  useEffect(() => setFiles(!!state?.withFiles), [state]);
  const n = state?.ids.length ?? 0;
  const permanent = !!state?.trash || !useTrash;
  const name = first?.fileName ?? t("this download");
  // Chosen as "Delete with files…": the dialog only confirms that (no checkbox asking again).
  const chosenWithFiles = !!state?.withFiles;
  const run = async () => {
    if (!state) return;
    onClose();
    await actions.delete(state.ids, files, permanent);
  };
  return (
    <Modal
      open={!!state}
      onClose={onClose}
      width={460}
      title={chosenWithFiles ? t("Delete with files?") : permanent ? t("Delete permanently?") : t("Move to trash?")}
      icon={<Icon name="delete" size={18} className="text-danger" />}
      initialFocus="[data-autofocus]"
      footer={
        <>
          <span className="spacer" />
          <button type="button" className="btn btn--ghost" onClick={onClose}>
            {t("Cancel")}
          </button>
          <button type="button" className="btn btn--danger-solid" data-autofocus onClick={run}>
            <Icon name="delete" size={15} />
            {files ? t("Delete with files") : permanent ? t("Delete") : t("Move to trash")}
          </button>
        </>
      }
    >
      <p className="dialog-text">
        {chosenWithFiles
          ? n === 1
            ? t("“{name}” and its downloaded file will be deleted. The file can't be restored.", { name })
            : t("{count} downloads and their files will be deleted. The files can't be restored.", { count: n })
          : n === 1
          ? permanent
            ? t("“{name}” will be removed from the list.", { name })
            : t("“{name}” will move to the trash. You can restore it from there.", { name })
          : permanent
            ? t("{count} downloads will be removed from the list.", { count: n })
            : t("{count} downloads will move to the trash. You can restore it from there.", { count: n })}
      </p>
      {!chosenWithFiles && (
        <Checkbox checked={files} onChange={setFiles}>
          {t("Also delete the downloaded files from disk")}
        </Checkbox>
      )}
      {!state?.trash && !chosenWithFiles && (
        <p className="field__hint">
          {tr("Turn confirmation off in Settings → General → {option}.", { option: <i>{t("Confirm before deleting")}</i> })}
        </p>
      )}
    </Modal>
  );
}

// ---------------------------------------------------------------------------------------

function BatchDialog({ open, onClose }: { open: boolean; onClose: () => void }) {
  const [mode, setMode] = useState<"pattern" | "text">("pattern");
  const [pattern, setPattern] = useState("");
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    if (open) {
      setPattern("https://example.com/files/photo-[001-120].jpg");
      setText("");
    }
  }, [open]);
  const go = async () => {
    setBusy(true);
    const b = await attempt(mode === "pattern" ? api.batchFromPattern(pattern) : api.batchFromText(text), t("Could not build the list"));
    setBusy(false);
    // The core opens the Download Links window for the batch itself (#37).
    if (b) onClose();
  };
  const preview = mode === "pattern" ? expandPreview(pattern) : null;
  return (
    <Modal
      open={open}
      onClose={onClose}
      width={580}
      title={t("Batch download")}
      icon={<Icon name="batch" size={18} className="text-accent" />}
      footer={
        <>
          <span className="spacer" />
          <button type="button" className="btn btn--ghost" onClick={onClose}>
            {t("Cancel")}
          </button>
          <button type="button" className="btn btn--primary" disabled={busy || (mode === "pattern" ? !pattern.trim() : !text.trim())} onClick={go}>
            {t("Continue")}
          </button>
        </>
      }
    >
      <Segmented
        label={t("Batch source")}
        value={mode}
        onChange={setMode}
        options={[
          { value: "pattern", label: t("Address pattern") },
          { value: "text", label: t("Paste a list") },
        ]}
      />
      {mode === "pattern" ? (
        <>
          <Field label={t("Pattern")} hint={tr("Use {numbers} for numbers (zero-padded), {letters} for letters.", { numbers: <code>[001-120]</code>, letters: <code>[a-z]</code> })}>
            <TextField value={pattern} onChange={setPattern} label={t("Address pattern")} mono icon="link" onEnter={go} />
          </Field>
          {preview && (
            <div className="batch-preview t-mono">
              <span>{preview.first}</span>
              <span className="text-tertiary">{t("… {count} files …", { count: preview.count })}</span>
              <span>{preview.last}</span>
            </div>
          )}
        </>
      ) : (
        <Field label={t("Addresses")} hint={t("Any text — every http(s), ftp and magnet address found is added.")}>
          <TextArea value={text} onChange={setText} label={t("Addresses")} rows={7} placeholder={t("Paste links, one per line")} />
        </Field>
      )}
    </Modal>
  );
}

/** Client-side preview of the first range in a pattern (the core does the real expansion). */
export function expandPreview(pattern: string): { first: string; last: string; count: number } | null {
  const m = pattern.match(/\[(\d+)-(\d+)\]|\[([a-z])-([a-z])\]/i);
  if (!m) return null;
  if (m[1] !== undefined) {
    const a = parseInt(m[1], 10);
    const b = parseInt(m[2], 10);
    const pad = m[1].length;
    const fmt = (n: number) => String(n).padStart(pad, "0");
    return { first: pattern.replace(m[0], fmt(Math.min(a, b))), last: pattern.replace(m[0], fmt(Math.max(a, b))), count: Math.abs(b - a) + 1 };
  }
  const a = m[3].charCodeAt(0);
  const b = m[4].charCodeAt(0);
  return { first: pattern.replace(m[0], String.fromCharCode(Math.min(a, b))), last: pattern.replace(m[0], String.fromCharCode(Math.max(a, b))), count: Math.abs(b - a) + 1 };
}

// ---------------------------------------------------------------------------------------

function SpeedLimitDialog({ ids, onClose }: { ids: string[] | null; onClose: () => void }) {
  const current = useApp((s) => (ids?.length ? s.items[ids[0]]?.speedLimit ?? 0 : 0));
  const [bps, setBps] = useState(0);
  useEffect(() => setBps(current), [current, ids]);
  const save = async () => {
    if (!ids) return;
    await Promise.all(ids.map((id) => attempt(api.updateItem(id, { speedLimit: bps }), t("Could not set the limit"))));
    toast(bps ? t("Limited to {speed}", { speed: `${formatBytes(bps)}/s` }) : t("Speed limit removed"), { ms: 2000 });
    onClose();
  };
  return (
    <Modal
      open={!!ids}
      onClose={onClose}
      width={420}
      title={t("Speed limit")}
      icon={<Icon name="speed-limiter" size={18} className="text-accent" />}
      footer={
        <>
          <button type="button" className="btn btn--ghost" onClick={() => setBps(0)}>
            {t("No limit")}
          </button>
          <span className="spacer" />
          <button type="button" className="btn btn--ghost" onClick={onClose}>
            {t("Cancel")}
          </button>
          <button type="button" className="btn btn--primary" onClick={save}>
            {t("Apply")}
          </button>
        </>
      }
    >
      <p className="dialog-text">{ids && ids.length > 1 ? t("Applies to {count} downloads.", { count: ids.length }) : t("Applies to this download only, on top of the global limiter.")}</p>
      <Field label={t("Maximum speed")} hint={t("e.g. 500k, 2M, 1.5 MB/s. Empty = unlimited.")}>
        <RateField value={bps} onCommit={setBps} label={t("Maximum speed")} width={200} />
      </Field>
      <div className="chips">
        {[256 * 1024, 1024 ** 2, 5 * 1024 ** 2, 10 * 1024 ** 2].map((v) => (
          <button key={v} type="button" className={`chip${bps === v ? " on" : ""}`} onClick={() => setBps(v)}>
            {formatBytes(v, 0)}/s
          </button>
        ))}
      </div>
    </Modal>
  );
}

// ---------------------------------------------------------------------------------------

/** More links to the same file for a download that's running or paused: each new server takes
 * part of the connections at once (after Prism checks it has the same file size). */
function AddSourcesDialog({ id, onClose }: { id: string | null; onClose: () => void }) {
  const kind = useApp((s) => (id ? s.items[id]?.kind : undefined));
  return kind === "torrent" ? <TorrentSourcesDialog id={id} onClose={onClose} /> : <WebSourcesDialog id={id} onClose={onClose} />;
}

/** Web links to a torrent's own files: pieces come from them too, next to the peers. */
function TorrentSourcesDialog({ id, onClose }: { id: string | null; onClose: () => void }) {
  const item = useApp((s) => (id ? s.items[id] : undefined));
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const [checks, setChecks] = useState<WebSourceCheck[] | null>(null);
  useEffect(() => {
    setText("");
    setChecks(null);
  }, [id]);
  const existing = item?.mirrors ?? [];
  const urls = [...new Set(text.split(/\s+/).map((u) => u.trim()).filter((u) => /^https?:\/\//i.test(u) && !existing.includes(u)))];
  const save = async () => {
    if (!item || urls.length === 0) return;
    setBusy(true);
    const r = await attempt(api.addTorrentSources(item.id, urls), t("The sources could not be added"));
    setBusy(false);
    if (!r) return;
    setChecks(r);
    setText("");
    const ok = r.filter((c) => c.file).length;
    if (ok > 0) {
      toast(ok === 1 ? t("1 source added") : t("{count} sources added", { count: ok }), {
        kind: "success",
        body: t("Pieces of the torrent now come from these links too. Each piece is checked, so a wrong link can't damage the download."),
      });
    }
  };
  return (
    <Modal
      open={!!item}
      onClose={onClose}
      width={640}
      title={t("Add web sources to the torrent")}
      icon={<Icon name="link" size={18} className="text-accent" />}
      footer={
        <>
          <span className="spacer" />
          <button type="button" className="btn btn--ghost" onClick={onClose}>
            {checks ? t("Done") : t("Cancel")}
          </button>
          <button type="button" className="btn btn--primary" disabled={busy || urls.length === 0} onClick={save}>
            {busy ? t("Checking…") : urls.length > 1 ? t("Add {count} sources", { count: urls.length }) : t("Add source")}
          </button>
        </>
      }
    >
      <p className="dialog-text">
        {t("Paste direct links to the files inside this torrent (one per line, any order). Prism matches each link to its file by size and downloads pieces from the links and the peers at once.")}
      </p>
      {existing.length > 0 && (
        <Field label={t("Sources now")}>
          <ul className="mirrorlist">
            {existing.map((u) => (
              <li key={u} className="mirrorlist__item mirrorlist__item--ok">
                <Icon name="check" size={12} strokeWidth={2.4} />
                <span className="mirrorlist__url" title={u}>
                  {u}
                </span>
              </li>
            ))}
          </ul>
        </Field>
      )}
      <Field label={t("New sources")}>
        <TextArea value={text} onChange={setText} label={t("New sources")} rows={5} placeholder={"https://server.example.org/files/part-01.bin\nhttps://other.example.org/part-02.bin"} />
      </Field>
      {checks && (
        <Field label={t("Checked")}>
          <ul className="mirrorlist">
            {checks.map((c) => (
              <li key={c.url} className={`mirrorlist__item ${c.file ? "mirrorlist__item--ok" : "mirrorlist__item--skip"}`}>
                <Icon name={c.file ? "check" : "warning"} size={12} strokeWidth={2.4} />
                <span className="mirrorlist__url" title={c.url}>
                  {c.url}
                </span>
                <span className="mirrorlist__note">{c.file ?? c.problem}</span>
              </li>
            ))}
          </ul>
        </Field>
      )}
    </Modal>
  );
}

function WebSourcesDialog({ id, onClose }: { id: string | null; onClose: () => void }) {
  const item = useApp((s) => (id ? s.items[id] : undefined));
  const [text, setText] = useState("");
  useEffect(() => setText(""), [id]);
  const existing = item?.mirrors ?? [];
  const list = item ? checkMirrors(item.url, text, existing) : [];
  const fresh = mirrorSources(list);
  const save = async () => {
    if (!item || fresh.length === 0) return;
    const n = await attempt(api.addMirrors(item.id, fresh), t("The sources could not be added"));
    if (n === undefined) return;
    const running = item.status === "downloading" || item.status === "connecting";
    toast(n === 1 ? t("1 source added") : t("{count} sources added", { count: n }), {
      kind: "success",
      body: running ? t("Prism checks each one and spreads the connections over them now.") : t("They're used when the download resumes."),
    });
    onClose();
  };
  return (
    <Modal
      open={!!item}
      onClose={onClose}
      width={600}
      title={t("Add sources")}
      icon={<Icon name="link" size={18} className="text-accent" />}
      footer={
        <>
          <span className="spacer" />
          <button type="button" className="btn btn--ghost" onClick={onClose}>
            {t("Cancel")}
          </button>
          <button type="button" className="btn btn--primary" disabled={fresh.length === 0} onClick={save}>
            {fresh.length > 1 ? t("Add {count} sources", { count: fresh.length }) : t("Add source")}
          </button>
        </>
      }
    >
      <p className="dialog-text">
        {t("Paste other links to the same file. Prism downloads different parts from every server at once — it keeps its progress, and skips links on a server it already uses.")}
      </p>
      <Field label={t("Sources now")}>
        <ul className="mirrorlist">
          {[item?.url ?? "", ...existing].map((u, i) => (
            <li key={u + i} className="mirrorlist__item mirrorlist__item--ok">
              <Icon name="check" size={12} strokeWidth={2.4} />
              <span className="mirrorlist__url" title={u}>
                {u}
              </span>
              <span className="mirrorlist__note">{i === 0 ? t("Main link") : t("Mirror")}</span>
            </li>
          ))}
        </ul>
      </Field>
      <Field label={t("New sources")}>
        <TextArea value={text} onChange={setText} label={t("New sources")} rows={4} placeholder={"https://mirror1.example.org/file.iso\nhttps://mirror2.example.org/file.iso"} />
      </Field>
      <MirrorList list={list} servers={1 + existing.length} />
    </Modal>
  );
}

function RefreshUrlDialog({ id, onClose }: { id: string | null; onClose: () => void }) {
  const item = useApp((s) => (id ? s.items[id] : undefined));
  const [url, setUrl] = useState("");
  useEffect(() => setUrl(""), [id]);
  const save = async () => {
    if (!item || !url.trim()) return;
    const r = await attempt(api.updateItem(item.id, { url: url.trim() }), t("The new address was rejected"));
    if (r) {
      toast(t("Address refreshed"), { kind: "success", body: t("The download resumes from where it stopped.") });
      actions.resume([item.id]);
      onClose();
    }
  };
  return (
    <Modal
      open={!!item}
      onClose={onClose}
      width={560}
      title={t("Refresh download address")}
      icon={<Icon name="refresh-url" size={18} className="text-accent" />}
      footer={
        <>
          <span className="spacer" />
          <button type="button" className="btn btn--ghost" onClick={onClose}>
            {t("Cancel")}
          </button>
          <button type="button" className="btn btn--primary" disabled={!url.trim()} onClick={save}>
            {t("Use new address")}
          </button>
        </>
      }
    >
      <p className="dialog-text">
        {t("Expired links (403 / 410) can be replaced without losing progress. Open the original page again, copy the fresh download link and paste it here — Prism checks that it is the same file.")}
      </p>
      <Field label={t("Current address")}>
        <div className="input input--readonly">
          <Icon name="link" size={15} />
          <span className="input__value t-mono">{item?.url}</span>
        </div>
      </Field>
      <Field label={t("New address")}>
        <TextField value={url} onChange={setUrl} label={t("New address")} mono icon="link" placeholder="https://…" autoFocus onEnter={save} />
      </Field>
    </Modal>
  );
}
