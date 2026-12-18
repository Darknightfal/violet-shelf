import { useEffect, useRef, useState, type DragEvent, type FormEvent } from "react";
import { invoke } from "@tauri-apps/api/core";

type Group = { id: number; name: string; protected: boolean; locked: boolean; };
type Summary = { id: number; group: number; title: string; game_id: number | null; pinned: boolean; trashed: boolean; };
type Content = { title: string; body: string; game_id: number | null; };
type Note = { id: number; group: number; content: Content; revision: number; pinned: boolean; trashed: boolean; };
type Game = { id: number; name: string; };
type Menu = { x: number; y: number; group?: Group; note?: Summary; };
type DragItem = { kind: "group" | "note"; id: number; group?: number; };
type DropTarget = DragItem & { before: boolean; };
const uncategorised: Group = { id: 0, name: "Uncategorised", protected: false, locked: false };
type Confirmation = { kind: "empty_trash"; } | { kind: "delete_group"; group: Group; };
type PasswordAction = { group: Group; kind: "protect" | "unlock" | "unprotect" | "change_password"; };
const command = <T,>(kind: string, fields = {}) => invoke<T>("notebook", { action: { kind, ...fields } });

function Disclaimer() {
  return <><h3>Disclaimer</h3><ul>
    <li>Protected notes are encrypted on disk. Malware or spyware could capture your password or read your notes while they’re unlocked.</li>
    <li>NYX cannot reset or recover your notes password. If you forget it, you’ll lose access to that category. Keep the password in a trusted password manager you can access from another device, or write it down and store it somewhere safe.</li>
  </ul></>;
}

function PasswordDialog({ action, onClose, onComplete }: {
  action: PasswordAction; onClose: () => void; onComplete: () => Promise<void>;
}) {
  const { kind, group } = action;
  const [password, setPassword] = useState("");
  const [next, setNext] = useState("");
  const [confirmation, setConfirmation] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const setting = kind === "protect" || kind === "change_password";
  const chosen = kind === "protect" ? password : next;
  const label = { protect: "Protect category", unlock: "Unlock category", unprotect: "Remove password protection", change_password: "Change password" }[kind];
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => { dialog.current?.showModal(); }, []);
  async function submit(event: FormEvent) {
    event.preventDefault();
    if (setting && (Array.from(chosen).length < 12 || chosen !== confirmation)) {
      setError("Enter matching passwords of at least 12 characters.");
      return;
    }
    setBusy(true);
    setError("");
    try {
      await command(kind, { group: group.id, password, new_password: next });
      await onComplete();
      onClose();
    } catch (failure) { setError(String(failure)); }
    finally { setBusy(false); }
  }
  return <dialog ref={dialog} className="notes-dialog" onCancel={event => { event.preventDefault(); if (!busy) onClose(); }}
  >
    <form onSubmit={event => void submit(event)}>
      <h2>{label}</h2><p>{group.name}</p>
      {kind === "protect" && <><Disclaimer /><p>Any older copies of these notes made before protection was enabled may still be readable.</p></>}
      {kind === "unprotect" && <p>This will save the category’s notes as readable text on this PC, including its notes in Trash.</p>}
      <label>{kind === "protect" ? "New password" : "Category password"}
        <input value={password} onChange={event => setPassword(event.target.value)} type="password" autoComplete={kind === "protect" ? "new-password" : "current-password"} required maxLength={256} disabled={busy} autoFocus />
      </label>
      {kind === "change_password" && <label>New password
        <input value={next} onChange={event => setNext(event.target.value)} type="password" autoComplete="new-password" required maxLength={256} disabled={busy} />
      </label>}
      {setting && <label>Confirm new password
        <input value={confirmation} onChange={event => setConfirmation(event.target.value)} type="password" autoComplete="new-password" required maxLength={256} disabled={busy} />
      </label>}
      {error && <p role="alert">{error}</p>}
      <footer><button type="button" disabled={busy} onClick={onClose}>Cancel</button>
        <button type="submit" disabled={busy}>{busy ? "Working…" : label}</button></footer>
    </form>
  </dialog>;
}

function ConfirmNotesAction({ action, onClose, onConfirm }: {
  action: Confirmation; onClose: () => void; onConfirm: () => Promise<void>;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const empty = action.kind === "empty_trash";
  const locked = !empty && action.group.locked;
  const [finalStep, setFinalStep] = useState(false);
  const [confirmedName, setConfirmedName] = useState("");
  useEffect(() => { dialog.current?.showModal(); }, []);

  async function confirm() {
    if (locked && !finalStep) { setFinalStep(true); return; }
    if (locked && confirmedName !== action.group.name) return;
    setBusy(true);
    setError("");
    try { await onConfirm(); onClose(); }
    catch (failure) { setError(String(failure)); }
    finally { setBusy(false); }
  }

  return <dialog ref={dialog} className="notes-dialog notes-confirmation" aria-labelledby="notes-confirm-title"
    onCancel={event => { event.preventDefault(); if (!busy) onClose(); }}>
    <form onSubmit={event => { event.preventDefault(); void confirm(); }}>
      <h2 id="notes-confirm-title">{empty ? "Empty Trash?" : "Delete category?"}</h2>
      <p>{action.kind === "empty_trash"
        ? "Permanently delete notes in Trash, including notes hidden by a filter. Notes in locked categories stay in Trash until you unlock them."
        : locked
          ? <>Permanently delete <strong>{action.group.name}</strong> and all its notes, including notes in Trash?</>
          : <>Delete <strong>{action.group.name}</strong>? Move or remove its notes, including any in Trash, before deleting it.</>}</p>
      {locked && finalStep && <label>Type the category name to confirm permanent deletion
        <input autoFocus value={confirmedName} onChange={event => setConfirmedName(event.target.value)} disabled={busy} />
      </label>}
      {error && <p className="notes-danger" role="alert">{error}</p>}
      <footer>
        <button type="button" disabled={busy} onClick={onClose} autoFocus>Cancel</button>
        <button type="submit" className="notes-danger" disabled={busy || (locked && finalStep && confirmedName !== action.group.name)}>
          {empty ? "Empty Trash" : locked ? finalStep ? "Delete permanently" : "Continue" : "Delete category"}
        </button>
      </footer>
    </form>
  </dialog>;
}

export function NotesPage({ desktop, visible, games, gameFilter, clearGameFilter, openGame }: {
  desktop: boolean; visible: boolean; games: Game[]; gameFilter: number | null; clearGameFilter: () => void; openGame: (id: number) => void;
}) {
  const [groups, setGroups] = useState<Group[]>([]);
  const [items, setItems] = useState<Summary[]>([]);
  const [collapsed, setCollapsed] = useState<number[]>([]);
  const [open, setOpen] = useState<Note | null>(null);
  const [groupId, setGroupId] = useState<number | null>(null);
  const [newGroup, setNewGroup] = useState<string | null>(null);
  const [rename, setRename] = useState<{ group: number; name: string; } | null>(null);
  const [password, setPassword] = useState<PasswordAction | null>(null);
  const [menu, setMenu] = useState<Menu | null>(null);
  const drag = useRef<DragItem | null>(null);
  const [dragging, setDragging] = useState<DragItem | null>(null);
  const [drop, setDrop] = useState<DropTarget | null>(null);
  const [query, setQuery] = useState("");
  const [find, setFind] = useState<string | null>(null);
  const [findStatus, setFindStatus] = useState("");
  const [trash, setTrash] = useState(false);
  const [error, setError] = useState("");
  const [about, setAbout] = useState(false);
  const aboutPanel = useRef<HTMLElement>(null);
  const [saveStatus, setSaveStatus] = useState("Saved");
  const [scroll, setScroll] = useState(0);
  const [moveNote, setMoveNote] = useState<Summary | null>(null);
  const [confirmation, setConfirmation] = useState<Confirmation | null>(null);
  const [trashStatus, setTrashStatus] = useState("");
  const editor = useRef<HTMLTextAreaElement>(null);
  const search = useRef<HTMLInputElement>(null);
  const findInput = useRef<HTMLInputElement>(null);
  const current = useRef<Note | null>(null);
  const dirty = useRef(false);
  const saves = useRef<Promise<boolean>>(Promise.resolve(true));
  const timer = useRef<number | undefined>(undefined);
  const listRequest = useRef(0);
  const readRequest = useRef(0);
  const lastTouch = useRef(0);
  const filters = useRef({ query, trash });
  filters.current = { query, trash };

  function show(note: Note | null) {
    current.current = note;
    dirty.current = false;
    setOpen(note);
    setSaveStatus("Saved");
    setFind(null);
    setFindStatus("");
    setScroll(0);
  }

  async function refresh() {
    const request = ++listRequest.current;
    const status = await command<Group[]>("status");
    if (request !== listRequest.current) return;
    setGroups(status);
    const selected = current.current;
    if (selected && status.find(group => group.id === selected.group)?.locked) show(null);
    const results = await command<Summary[]>("list", filters.current);
    if (request === listRequest.current) setItems(results);
  }

  function report(failure: unknown) { setError(String(failure)); }

  function flush(): Promise<boolean> {
    window.clearTimeout(timer.current);
    saves.current = saves.current.then(async () => {
      const note = current.current;
      if (!note || !dirty.current) return true;
      dirty.current = false;
      try {
        const revision = await command<number>("save", { note: note.id, revision: note.revision, content: note.content });
        if (current.current?.id === note.id) {
          current.current = { ...current.current, revision };
          setOpen(current.current);
          if (!dirty.current) setSaveStatus("Saved");
        }
        void refresh().catch(report);
        return true;
      } catch (failure) {
        if (current.current?.id === note.id) {
          dirty.current = true;
          setSaveStatus("Could not save");
        }
        report(failure);
        return false;
      }
    });
    return saves.current;
  }

  function change(patch: Partial<Content>) {
    const note = current.current;
    if (!note || note.trashed) return;
    current.current = { ...note, content: { ...note.content, ...patch } };
    dirty.current = true;
    setOpen(current.current);
    setSaveStatus("Saving…");
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => void flush(), 450);
  }

  useEffect(() => {
    if (!visible || !desktop) return;
    void refresh().catch(report);
    const tick = window.setInterval(() => {
      if (!document.hidden) {
        void command<Group[]>("status").then(status => {
          if (document.hidden) return;
          setGroups(status);
          setItems(previous => previous.filter(note => !status.some(group => group.id === note.group && group.locked)));
          const note = current.current;
          if (note && status.some(group => group.id === note.group && group.locked)) show(null);
        }).catch(report);
      }
    }, 3000);
    return () => window.clearInterval(tick);
  }, [visible, desktop]);

  useEffect(() => {
    if (!desktop || !visible) return;
    const id = window.setTimeout(() => void refresh().catch(report), 140);
    return () => window.clearTimeout(id);
  }, [query, trash, desktop, visible]);

  useEffect(() => {
    if (!desktop || visible) return;
    let cancelled = false;
    void flush().then(async () => {
      if (cancelled) return;
      ++listRequest.current;
      ++readRequest.current;
      await command("lock_all");
      if (!cancelled) await refresh();
    }).catch(report);
    return () => { cancelled = true; };
  }, [desktop, visible]);

  useEffect(() => {
    if (!desktop) return;
    function visibility() {
      if (document.hidden) {
        ++listRequest.current;
        ++readRequest.current;
        const note = current.current;
        if (note && groups.some(group => group.id === note.group && group.protected)) show(null);
        setItems(previous => previous.filter(item => !groups.some(group => group.id === item.group && group.protected)));
        setGroups(previous => previous.map(group => group.protected ? { ...group, locked: true } : group));
        setPassword(null);
        setMenu(null);
        setMoveNote(null);
        setQuery("");
        void command("lock_all").catch(report);
      } else if (visible) {
        void refresh().catch(report);
      }
    }
    async function beforeHide(event: Event) {
      const finish = (event as CustomEvent<(saved: boolean) => void>).detail;
      finish(await flush());
    }
    document.addEventListener("visibilitychange", visibility);
    window.addEventListener("nyx-notes-flush", beforeHide);
    return () => {
      document.removeEventListener("visibilitychange", visibility);
      window.removeEventListener("nyx-notes-flush", beforeHide);
    };
  }, [desktop, groups, visible]);

  useEffect(() => {
    if (!menu) return;
    const outside = (event: PointerEvent) => {
      if (!(event.target instanceof Element) || !event.target.closest(".notes-menu")) setMenu(null);
    };
    const escape = (event: KeyboardEvent) => { if (event.key === "Escape") setMenu(null); };
    document.addEventListener("pointerdown", outside);
    document.addEventListener("keydown", escape);
    return () => {
      document.removeEventListener("pointerdown", outside);
      document.removeEventListener("keydown", escape);
    };
  }, [menu]);

  useEffect(() => {
    if (!about) return;
    const outside = (event: PointerEvent) => {
      if (event.target instanceof Element && !aboutPanel.current?.contains(event.target) && !event.target.closest(".notes-about-toggle")) setAbout(false);
    };
    const escape = (event: KeyboardEvent) => { if (event.key === "Escape") setAbout(false); };
    document.addEventListener("pointerdown", outside);
    document.addEventListener("keydown", escape);
    return () => { document.removeEventListener("pointerdown", outside); document.removeEventListener("keydown", escape); };
  }, [about]);

  async function act<T>(kind: string, fields = {}): Promise<T | undefined> {
    setMenu(null);
    setError("");
    try {
      return await command<T>(kind, fields);
    } catch (failure) { report(failure); return undefined; }
  }

  async function selectNote(id: number) {
    if (!await flush()) return;
    const request = ++readRequest.current;
    const note = await act<Note>("read", { note: id });
    if (note && request === readRequest.current) {
      setGroupId(note.group);
      show(note);
    }
  }

  async function addNote(group: Group) {
    if (group.locked || !await flush()) return;
    const id = await act<number>("create", { group: group.id, title: "Untitled note" });
    if (!id) return;
    setCollapsed(before => before.filter(value => value !== group.id));
    setTrash(false);
    setQuery("");
    await selectNote(id);
    if (gameFilter !== null) change({ game_id: gameFilter });
    await refresh().catch(report);
  }

  async function updateAndRefresh(kind: string, fields = {}, clear = false) {
    if (!await flush()) return;
    if (await act(kind, fields) === undefined) return;
    if (clear) show(null);
    if (kind === "lock") { setQuery(""); setMoveNote(null); }
    await refresh().catch(report);
  }

  function toggle(group: Group) {
    setGroupId(group.id);
    if (group.locked) { setPassword({ group, kind: "unlock" }); return; }
    setCollapsed(before => before.includes(group.id) ? before.filter(id => id !== group.id) : [...before, group.id]);
  }

  function touch() {
    const selected = current.current;
    if (selected && groups.some(group => group.id === selected.group && group.protected) && Date.now() - lastTouch.current > 20_000) {
      lastTouch.current = Date.now();
      void command("touch", { group: selected.group }).catch(report);
    }
  }

  const activeGroup = groups.find(group => group.id === groupId);
  const available = items.filter(note => gameFilter === null || note.game_id === gameFilter);
  const movable = groups.filter(group => group.id !== moveNote?.group && !group.locked);
  const linked = open?.content.game_id == null ? undefined : games.find(game => game.id === open.content.game_id);
  const lineNumbers = open?.content.body.split("\n") ?? [];

  async function saveCategory(event: FormEvent, name: string, id?: number) {
    event.preventDefault();
    if (!name.trim()) return;
    if (id !== undefined) {
      if (await act("rename_group", { group: id, name }) === undefined) return;
      setRename(null);
    } else {
      const created = await act<number>("create_group", { name });
      if (!created) return;
      setGroupId(created);
      setNewGroup(null);
    }
    await refresh().catch(report);
  }

  function finishDrag() {
    drag.current = null;
    setDragging(null);
    setDrop(null);
  }

  function startDrag(event: DragEvent, item: DragItem) {
    event.dataTransfer.setData("text/plain", String(item.id));
    event.dataTransfer.effectAllowed = "move";
    drag.current = item;
    setDragging(item);
    setMenu(null);
  }

  function dropTarget(event: DragEvent, item: DragItem): DropTarget | null {
    const source = drag.current;
    if (!source || source.kind !== item.kind || source.id === item.id || source.group !== item.group) return null;
    const rect = event.currentTarget.getBoundingClientRect();
    return { ...item, before: event.clientY - rect.top < rect.height / 2 };
  }

  function previewDrop(event: DragEvent, item: DragItem) {
    if (drag.current?.kind !== item.kind) return;
    event.stopPropagation();
    const target = dropTarget(event, item);
    if (!target) { setDrop(null); return; }
    event.preventDefault();
    event.dataTransfer.dropEffect = "move";
    setDrop(previous => previous?.kind === target.kind && previous.id === target.id && previous.before === target.before ? previous : target);
  }

  async function reorder(source: DragItem, target: DropTarget) {
    if (source.kind === "note") {
      await updateAndRefresh("reorder_note", { note: source.id, anchor: target.id, before: target.before });
      return;
    }
    const order = groups.map(group => group.id).filter(id => id !== source.id);
    const index = order.indexOf(target.id);
    if (index < 0) return;
    order.splice(index + (target.before ? 0 : 1), 0, source.id);
    await updateAndRefresh("reorder", { order });
  }

  function handleDrop(event: DragEvent, item: DragItem) {
    const source = drag.current;
    if (!source || source.kind !== item.kind) return;
    event.stopPropagation();
    const target = dropTarget(event, item);
    finishDrag();
    if (!target) return;
    event.preventDefault();
    void reorder(source, target);
  }

  function dragAttributes(item: DragItem) {
    return {
      "data-dragging": dragging?.kind === item.kind && dragging.id === item.id || undefined,
      "data-drop": drop?.kind === item.kind && drop.id === item.id ? (drop.before ? "before" : "after") : undefined,
    };
  }

  function noteRows(group: Group) {
    return <ul>{available.filter(note => note.group === group.id).map(note => {
      const item: DragItem = { kind: "note", id: note.id, group: group.id };
      return <li key={note.id} className="notes-note-row" {...dragAttributes(item)}
        onDragOver={event => previewDrop(event, item)} onDrop={event => handleDrop(event, item)}>
        <button type="button" draggable={!trash && !query && gameFilter === null}
          onDragStart={event => { event.stopPropagation(); startDrag(event, item); }} onDragEnd={finishDrag}
          aria-current={open?.id === note.id ? "true" : undefined} onClick={() => void selectNote(note.id)}
          onContextMenu={event => context(event, { note })}>
          {note.pinned && <span aria-label="Pinned">★</span>}<span>{note.title}</span>
        </button>
      </li>;
    })}</ul>;
  }

  function orderButtons(item: DragItem, siblings: number[]) {
    if (trash || (item.kind === "note" && (query || gameFilter !== null))) return null;
    const index = siblings.indexOf(item.id);
    return <>
      <button type="button" disabled={index < 1} onClick={() => void reorder(item, { ...item, id: siblings[index - 1], before: true })}>Move up</button>
      <button type="button" disabled={index < 0 || index >= siblings.length - 1} onClick={() => void reorder(item, { ...item, id: siblings[index + 1], before: false })}>Move down</button>
    </>;
  }
  function context(event: React.MouseEvent, value: { group?: Group; note?: Summary; }) {
    event.preventDefault();
    event.stopPropagation();
    setMenu({ ...value, x: Math.min(event.clientX, window.innerWidth - 210), y: Math.min(event.clientY, window.innerHeight - 285) });
  }

  function findNext(event: FormEvent) {
    event.preventDefault();
    const textarea = editor.current;
    if (!textarea || !find) return;
    const literal = find.replace(/[.*+?^${}()|[\]\\]/g, character => "\\" + character);
    const matcher = new RegExp(literal, "giu");
    matcher.lastIndex = textarea.selectionEnd;
    const result = matcher.exec(textarea.value) ?? matcher.exec(textarea.value);
    if (!result) { setFindStatus("No matches"); return; }
    setFindStatus("");
    textarea.focus();
    textarea.setSelectionRange(result.index, result.index + result[0].length);
  }

  return <div className="notes-page" hidden={!visible} onKeyDown={event => {
    touch();
    if (!(event.ctrlKey || event.metaKey)) return;
    if (event.key.toLowerCase() === "n" && !trash) {
      event.preventDefault(); void addNote(uncategorised);
    }
    if (event.key.toLowerCase() === "f") {
      event.preventDefault();
      if (!open) { search.current?.focus(); return; }
      const textarea = editor.current;
      setFind(textarea?.value.slice(textarea.selectionStart, textarea.selectionEnd) || find || "");
      setFindStatus("");
      requestAnimationFrame(() => findInput.current?.select());
    }
  }}>
    <div className="workspace-page-heading notes-heading"><h1>Notes</h1></div>
    {about && <aside ref={aboutPanel} className="notes-info">
      <header><h2>About Notes</h2><button type="button" onClick={() => setAbout(false)} aria-label="Close information">×</button></header>
      <p>Notes are stored on this PC. Organise them into categories, link them to games, and protect individual categories with a password.</p>
      <Disclaimer />
    </aside>}
    {error && <div className="notes-error" role="alert"><span>{error}</span><button type="button" onClick={() => setError("")} aria-label="Dismiss error">×</button></div>}
    {!desktop ? <p>Open the Windows app to use Notes.</p> : <div className="notes-layout">
      <aside className="library-sidebar notes-sidebar" aria-label="Note categories">
        <div className="notes-sidebar-heading"><div className="notes-category-title"><strong>Categories</strong>
          <button type="button" className="notes-about-toggle" aria-label="About Notes" aria-expanded={about} title="About Notes" onClick={() => setAbout(before => !before)}>ⓘ</button></div>
          <button type="button" className="notes-plus" aria-label="Add category" title="Add category" onClick={() => { setNewGroup(""); setRename(null); }}>+</button>
        </div>
        {newGroup !== null && <form onSubmit={event => void saveCategory(event, newGroup)}>
          <input autoFocus placeholder="New category…" aria-label="New category name" maxLength={70} value={newGroup}
            onChange={event => setNewGroup(event.target.value)} onBlur={() => setNewGroup(null)}
            onKeyDown={event => { if (event.key === "Escape") setNewGroup(null); }} />
        </form>}
        <input ref={search} className="library-sidebar-search" value={query} onChange={event => setQuery(event.target.value)} placeholder="Find notes…" aria-label="Find notes" />
        {gameFilter !== null && <button type="button" className="notes-game-filter" onClick={clearGameFilter}>
          {games.find(game => game.id === gameFilter)?.name ?? "Linked game"} ×
        </button>}
        <div className="library-sidebar-scroll notes-tree" onScroll={() => setMenu(null)}>
          {groups.map(group => {
            const expanded = !collapsed.includes(group.id) || !!query;
            const entries = available.filter(note => note.group === group.id);
            if (trash && !group.locked && entries.length === 0) return null;
            const item: DragItem = { kind: "group", id: group.id };
            return <div key={group.id} className={group.id === 0 ? "notes-group notes-uncategorised" : "notes-group"} onDragOver={event => previewDrop(event, item)}
              onDrop={event => handleDrop(event, item)}>
              {rename?.group === group.id ? <form onSubmit={event => void saveCategory(event, rename.name, group.id)}>
                <input autoFocus aria-label="Category name" maxLength={70} value={rename.name}
                  onChange={event => setRename({ group: group.id, name: event.target.value })}
                  onBlur={() => setRename(null)} onKeyDown={event => { if (event.key === "Escape") setRename(null); }} />
              </form> : <div className="notes-group-row" {...dragAttributes(item)}>
                <button type="button" className="notes-group-toggle" aria-expanded={!group.locked && expanded}
                  draggable={!trash && !query} onDragStart={event => startDrag(event, item)} onDragEnd={finishDrag}
                  onClick={() => toggle(group)} onContextMenu={event => context(event, { group })}>
                  <span aria-hidden="true">{group.locked || !expanded ? "›" : "⌄"}</span><strong>{group.name}</strong>
                  {group.protected && <svg role="img" aria-label={group.locked ? "Locked" : "Protected"} width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7"><rect x="5" y="11" width="14" height="10" rx="2" /><path d={group.locked ? "M8 11V7a4 4 0 0 1 8 0v4" : "M8 11V7a4 4 0 0 1 8 0"} /></svg>}
                </button>
                <button type="button" className="notes-group-tools" onClick={event => {
                  const rect = event.currentTarget.getBoundingClientRect();
                  setMenu({ group, x: Math.min(rect.right, window.innerWidth - 210), y: Math.min(rect.bottom, window.innerHeight - 285) });
                }} aria-label={group.name + " actions"}>⋯</button>
              </div>}
              {!group.locked && expanded && noteRows(group)}
            </div>;
          })}
          {trash && available.length === 0 && <p className="notes-hint">No visible notes in Trash.</p>}
          {!trash && groups.length <= 1 && available.length === 0 && <p className="notes-hint">Create a note or use + to add a category.</p>}
        </div>
        <footer>
          <button type="button" aria-pressed={trash} onClick={async () => {
            if (!await flush()) return;
            show(null); setTrash(before => !before); setQuery(""); setTrashStatus("");
          }}>{trash ? "Back to notes" : "Trash"}</button>
          {trash ? <button type="button" className="notes-danger" onClick={() => setConfirmation({ kind: "empty_trash" })}>Empty Trash</button>
            : <button type="button" onClick={() => void addNote(uncategorised)}>New note</button>}
        </footer>
      </aside>
      <section className="notes-editor" aria-label="Note editor" onPointerDown={touch}>
        {trash && trashStatus && <p className="notes-trash-status" role="status">{trashStatus}</p>}
        {open ? <>
          <header className="notes-editor-heading">
            <input aria-label="Note title" value={open.content.title} onChange={event => change({ title: event.target.value })}
              maxLength={120} readOnly={open.trashed} data-note-editor="" spellCheck />
            <span role="status">{open.trashed ? "In Trash" : saveStatus}{saveStatus === "Could not save" && !open.trashed &&
              <button type="button" onClick={() => void flush()}>Retry</button>}</span>
          </header>
          <div className="notes-editor-toolbar">
            {!open.trashed && <select aria-label="Link to game" value={open.content.game_id ?? ""} onChange={event => change({ game_id: event.target.value ? Number(event.target.value) : null })}>
              <option value="">Link to game…</option>
              {open.content.game_id !== null && !linked && <option value={open.content.game_id}>Unavailable game</option>}
              {games.map(game => <option key={game.id} value={game.id}>{game.name}</option>)}
            </select>}
            {linked && <button type="button" onClick={async () => { if (await flush()) openGame(linked.id); }}>Open game</button>}
          </div>
          {find !== null && <form className="notes-editor-toolbar notes-find" onSubmit={findNext}>
            <input ref={findInput} aria-label="Find in note" value={find} onChange={event => { setFind(event.target.value); setFindStatus(""); }}
              onKeyDown={event => { if (event.key === "Escape") { setFind(null); editor.current?.focus(); } }} />
            <button type="submit">Find next</button><button type="button" aria-label="Close find" onClick={() => { setFind(null); editor.current?.focus(); }}>×</button>
            <span role="status">{findStatus}</span>
          </form>}
          <div className="notes-writing">
            <div className="notes-gutter" aria-hidden="true"><div style={{ top: -scroll }}>
              {lineNumbers.map((_, index) => <div key={index} className="notes-line">{index + 1}</div>)}
            </div></div>
            <textarea data-note-editor="" spellCheck key={open.id} ref={editor} aria-label="Note text" value={open.content.body} readOnly={open.trashed}
              wrap="off" onChange={event => change({ body: event.target.value })}
              onScroll={event => setScroll(event.currentTarget.scrollTop)}
              onBlur={() => { if (dirty.current) void flush(); }} />
          </div>
        </> : <div className="notes-empty">
          <h2>{activeGroup?.locked ? "Category locked" : trash ? "Trash" : "Notes"}</h2>
          {activeGroup?.locked ? <button type="button" onClick={() => setPassword({ group: activeGroup, kind: "unlock" })}>Unlock category</button>
            : <p>{trash ? "Select a note to review it." : "Select a note or create one to start writing."}</p>}
        </div>}
      </section>
    </div>}
    {menu && <div className="notes-menu" style={{ left: menu.x, top: menu.y }} onContextMenu={event => event.preventDefault()}>
      {menu.group && (() => {
        const group = menu.group;
        const ordering = orderButtons({ kind: "group", id: group.id }, groups.map(item => item.id));
        if (group.id === 0) return <>
          {!trash && <button type="button" onClick={() => { setMenu(null); void addNote(group); }}>New note</button>}
          {ordering}
        </>;
        return group.locked ? <>
          <button type="button" onClick={() => { setMenu(null); setPassword({ group, kind: "unlock" }); }}>Unlock category</button>{ordering}
          <button type="button" className="notes-danger" onClick={() => {
            setMenu(null);
            setConfirmation({ kind: "delete_group", group });
          }}>Delete locked category…</button>
        </>
          : <>
            {!trash && <button type="button" onClick={() => { setMenu(null); void addNote(group); }}>New note</button>}
            <button type="button" onClick={() => { setMenu(null); setRename({ group: group.id, name: group.name }); }}>Rename category</button>
            {group.protected ? <>
              <button type="button" onClick={() => void updateAndRefresh("lock", { group: group.id }, open?.group === group.id)}>Lock category</button>
              <button type="button" onClick={async () => { setMenu(null); if (await flush()) setPassword({ group, kind: "change_password" }); }}>Change password</button>
              <button type="button" onClick={async () => { setMenu(null); if (await flush()) setPassword({ group, kind: "unprotect" }); }}>Remove protection</button>
            </> : <button type="button" onClick={async () => { setMenu(null); if (await flush()) setPassword({ group, kind: "protect" }); }}>Password protect</button>}
            {ordering}
            <button type="button" className="notes-danger" onClick={() => {
              setMenu(null);
              setConfirmation({ kind: "delete_group", group });
            }}>Delete category</button>
          </>;
      })()}
      {menu.note && (() => {
        const note = menu.note;
        return note.trashed ? <>
          <button type="button" onClick={() => void updateAndRefresh("trash", { note: note.id, trashed: false }, open?.id === note.id)}>Restore note</button>
          <button type="button" className="notes-danger" onClick={() => {
            setMenu(null);
            if (window.confirm("Permanently delete this note from Trash?")) void updateAndRefresh("purge", { note: note.id }, open?.id === note.id);
          }}>Delete permanently</button>
        </> : <>
          <button type="button" onClick={async () => {
            await selectNote(note.id);
            const title = document.querySelector<HTMLInputElement>(".notes-editor-heading input");
            title?.focus(); title?.select();
          }}>Rename note</button>
          <button type="button" onClick={() => void updateAndRefresh("pin", { note: note.id, pinned: !note.pinned })}>{note.pinned ? "Unpin note" : "Pin note"}</button>
          <button type="button" onClick={() => { setMenu(null); setMoveNote(note); }}>Move to category</button>
          {orderButtons({ kind: "note", id: note.id, group: note.group }, items.filter(item => item.group === note.group).map(item => item.id))}
          <button type="button" className="notes-danger" onClick={() => void updateAndRefresh("trash", { note: note.id, trashed: true }, open?.id === note.id)}>Move to Trash</button>
        </>;
      })()}
    </div>}
    {confirmation && visible && <ConfirmNotesAction action={confirmation} onClose={() => setConfirmation(null)} onConfirm={async () => {
      if (!await flush()) throw new Error("Save the current note before continuing.");
      if (confirmation.kind === "delete_group") {
        const group = confirmation.group;
        if (group.locked) await command("delete_locked_group", { group: group.id, confirmed_name: group.name });
        else await command("delete_group", { group: group.id });
        if (groupId === confirmation.group.id) setGroupId(null);
      } else {
        const result = await command<{ removed: number; remaining: number; }>("empty_trash");
        if (current.current?.trashed) show(null);
        setTrashStatus(result.remaining ? "Notes in locked categories are still in Trash." : result.removed ? "Trash emptied." : "Trash is already empty.");
      }
      await refresh().catch(report);
    }} />}
    {password && visible && <PasswordDialog key={password.group.id + password.kind} action={password} onClose={() => setPassword(null)}
      onComplete={async () => { setGroupId(password.group.id); setCollapsed(before => before.filter(id => id !== password.group.id)); await refresh(); }} />}
    {moveNote && visible && <div className="notes-move" role="dialog" aria-label="Move note">
      <h2>Move note</h2>
      {movable.length === 0 && <p>Unlock or create another category first.</p>}
      {movable.map(target => <button type="button" key={target.id} onClick={async () => {
        const clear = groups.some(group => group.id === moveNote.group && group.protected) && !target.protected;
        if (clear && !window.confirm("The note will be readable on disk in this category. Continue?")) return;
        await updateAndRefresh("move", { note: moveNote.id, target: target.id, allow_plaintext: clear }, open?.id === moveNote.id);
        setMoveNote(null);
      }}>{target.name}</button>)}
      <button type="button" onClick={() => setMoveNote(null)}>Cancel</button>
    </div>}
  </div>;
}
