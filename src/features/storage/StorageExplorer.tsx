import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { capacity, type Drive } from "./storageFormat";

type Folder = { id: number; name: string; bytes: number; files: number; children: number; unreadable: boolean; path: string | null; };
type Crumb = { id: number; name: string; };
type TopFolder = Folder & { trail: Crumb[]; };
type Progress = { folders: number; files: number; bytes: number; skipped_links: number; unreadable: number; };
type Snapshot = {
  id: number; root: string; phase: "scanning" | "complete" | "cancelled" | "limited" | "failed";
  progress: Progress; largest: TopFolder[]; error: string | null;
};
type Sort = { sort: "size" | "name" | "files"; descending: boolean; };
type Page = { rows: Folder[]; total: number; };

const count = (value: number) => value.toLocaleString();
const size = (bytes: number) => bytes ? capacity(bytes) : "0 B";

function FolderChildren({ scanId, parent, order, trail, onBrowse, depth = 0 }: {
  scanId: number; parent: number; order: Sort; trail: Crumb[]; onBrowse: (trail: Crumb[]) => void; depth?: number;
}) {
  const [page, setPage] = useState<Page>();
  const [expanded, setExpanded] = useState<number[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const active = useRef(true);
  const fetching = useRef(false);
  const load = useCallback(async (offset: number) => {
    if (fetching.current) return;
    fetching.current = true;
    setLoading(true);
    setError("");
    try {
      const next = await invoke<Page>("storage_scan_folders", { id: scanId, parent, ...order, offset });
      if (active.current) setPage(current => ({ total: next.total, rows: offset ? [...current?.rows ?? [], ...next.rows] : next.rows }));
    } catch (failure) {
      if (active.current) setError(String(failure));
    } finally {
      fetching.current = false;
      if (active.current) setLoading(false);
    }
  }, [scanId, parent, order]);

  useEffect(() => {
    active.current = true;
    void load(0);
    return () => { active.current = false; };
  }, [load]);

  if (!page && !error) return <p>Reading folders…</p>;
  return <>
    {page?.rows.length === 0 && <p>No subfolders.</p>}
    <ul className="explorer-tree-list">
      {page?.rows.map(folder => {
        const open = expanded.includes(folder.id);
        const folderTrail = [...trail, { id: folder.id, name: folder.name }];
        return <li key={folder.id}>
          <div className="explorer-folder-row">
            <div className="explorer-folder-cell" style={{ paddingLeft: Math.min(depth, 8) * 14 }}>
              {folder.children > 0 ? <button className="explorer-branch-toggle" type="button" aria-expanded={open}
                aria-label={`${open ? "Collapse" : "Expand"} ${folder.name}`}
                onClick={() => setExpanded(current => open ? current.filter(id => id !== folder.id) : [...current, folder.id])}>
                <span aria-hidden="true">{open ? "⌄" : "›"}</span>
              </button> : <span className="explorer-branch-spacer" aria-hidden="true" />}
              <button className="explorer-folder-name" type="button" title={folder.name} onClick={() => onBrowse(folderTrail)}>
                {folder.name}
              </button>
            </div>
            <span>{folder.unreadable ? <small title="Some entries in this folder could not be read">Partial · </small> : null}{size(folder.bytes)}</span>
            <span>{count(folder.files)}</span>
          </div>
          {open && <FolderChildren scanId={scanId} parent={folder.id} order={order} trail={folderTrail} onBrowse={onBrowse} depth={depth + 1} />}
        </li>;
      })}
    </ul>
    {error && <p role="status">{error}</p>}
    {(error || (page && page.rows.length < page.total)) && <button className="explorer-more" type="button" disabled={loading}
      onClick={() => void load(page?.rows.length ?? 0)}>{error ? "Retry folders" : loading ? "Reading…" : "Show more folders"}</button>}
  </>;
}

export function StorageExplorer({ drives }: { drives: Drive[] | null; }) {
  const [target, setTarget] = useState("");
  const [job, setJob] = useState<Snapshot | null>(null);
  const [order, setOrder] = useState<Sort>({ sort: "size", descending: true });
  const [busy, setBusy] = useState(false);
  const [cancelling, setCancelling] = useState(false);
  const [error, setError] = useState("");
  const [location, setLocation] = useState<{ scanId: number; trail: Crumb[]; }>();
  const treeHeading = useRef<HTMLHeadingElement>(null);
  const breadcrumbs = useRef<HTMLElement>(null);
  const mounted = useRef(false);
  const reading = useRef(false);
  const newest = useRef(0);
  const running = job?.phase === "scanning";

  const refresh = useCallback(async () => {
    if (reading.current) return;
    reading.current = true;
    try {
      const snapshot = await invoke<Snapshot | null>("storage_scan_status");
      if (mounted.current && (snapshot?.id ?? 0) >= newest.current) {
        newest.current = snapshot?.id ?? 0;
        setJob(snapshot);
        if (snapshot?.phase !== "scanning") setCancelling(false);
      }
    } catch (failure) {
      if (mounted.current) setError(String(failure));
    } finally {
      reading.current = false;
    }
  }, []);

  useEffect(() => {
    mounted.current = true;
    void refresh();
    return () => { mounted.current = false; };
  }, [refresh]);

  useEffect(() => {
    if (!running) return;
    const timer = window.setInterval(() => { void refresh(); }, 500);
    return () => window.clearInterval(timer);
  }, [running, refresh]);

  async function chooseFolder() {
    setError("");
    setBusy(true);
    try {
      const path = await invoke<string | null>("pick_storage_folder");
      if (path && mounted.current) setTarget(path);
    } catch (failure) {
      if (mounted.current) setError(String(failure));
    } finally {
      if (mounted.current) setBusy(false);
    }
  }

  async function startScan() {
    if (!target || busy || running) return;
    setError("");
    setBusy(true);
    try {
      const id = await invoke<number>("start_storage_scan", { root: target });
      if (!mounted.current) return;
      newest.current = id;
      setJob({
        id, root: target, phase: "scanning", largest: [], error: null,
        progress: { folders: 0, files: 0, bytes: 0, skipped_links: 0, unreadable: 0 }
      });
      await refresh();
    } catch (failure) {
      if (mounted.current) setError(String(failure));
    } finally {
      if (mounted.current) setBusy(false);
    }
  }

  async function cancelScan() {
    if (!job || cancelling) return;
    setCancelling(true);
    setError("");
    try {
      await invoke("cancel_storage_scan", { id: job.id });
      await refresh();
    } catch (failure) {
      if (mounted.current) { setError(String(failure)); setCancelling(false); }
    }
  }

  const results = job && ["complete", "cancelled", "limited"].includes(job.phase);
  const status = job?.phase === "complete" ? "Scan complete" : job?.phase === "cancelled" ? "Cancelled · Partial results"
    : job?.phase === "limited" ? "Scan limit reached · Partial results" : job?.phase === "failed" ? "Scan failed"
      : cancelling ? "Cancelling…" : "Scanning…";
  const isDrive = drives?.some(disk => disk.mount === target);
  const trail = location && location.scanId === job?.id ? location.trail : [];
  const folderId = trail.at(-1)?.id ?? 0;
  useEffect(() => {
    if (breadcrumbs.current) breadcrumbs.current.scrollLeft = breadcrumbs.current.scrollWidth;
  }, [folderId, job?.id]);

  function browse(next: Crumb[]) {
    if (!job) return;
    setLocation({ scanId: job.id, trail: next });
    treeHeading.current?.focus({ preventScroll: true });
    treeHeading.current?.scrollIntoView({ block: "nearest" });
  }

  return <div className="storage-dashboard explorer-dashboard">
    <section className="storage-panel">
      <header><h2>Storage Explorer</h2><div className="explorer-controls">
        <label>Drive <select value={isDrive ? target : ""} onChange={event => setTarget(event.target.value)} disabled={busy || running}>
          <option value="">Select a drive</option>
          {drives?.map(disk => <option key={disk.mount} value={disk.mount}>{disk.mount}</option>)}
        </select></label>
        <button type="button" onClick={() => void chooseFolder()} disabled={busy || running}>Choose folder</button>
        {running ? <button type="button" onClick={() => void cancelScan()} disabled={cancelling}>{cancelling ? "Cancelling…" : "Cancel"}</button>
          : <button type="button" className="primary-action" disabled={!target || busy} onClick={() => void startScan()}>Scan</button>}
      </div></header>
      {target && <p className="explorer-path" title={target}>{target}</p>}
      {error && <p role="status">{error}</p>}
      {job ? <div className="explorer-progress">
        <div><strong>{status}</strong>{target !== job.root && <small title={job.root}>{job.root}</small>}</div>
        <span>{count(job.progress.files)} files · {count(job.progress.folders)} folders · {size(job.progress.bytes)}</span>
        {running && <progress aria-label="Scan in progress" />}
        {job.error && <p role="status">{job.error}</p>}
        {job.progress.skipped_links + job.progress.unreadable > 0 && <small>
          {count(job.progress.skipped_links)} links or offline items skipped · {count(job.progress.unreadable)} unreadable
        </small>}
      </div> : <p>Choose a drive or folder to see what takes up space.</p>}
    </section>
    {results && <div className={job.largest.length ? "explorer-results" : "explorer-results explorer-results-single"}>
      <section className="storage-panel explorer-tree">
        <header><h2 tabIndex={-1} ref={treeHeading}>Folder tree</h2><small>Logical size</small></header>
        <div className="explorer-location">
          {trail.length > 0 && <button type="button" onClick={() => browse(trail.slice(0, -1))} aria-label="Up one folder">↑ Up</button>}
          <nav ref={breadcrumbs} className="explorer-breadcrumbs" aria-label="Folder location">
            <button type="button" aria-current={trail.length === 0 ? "location" : undefined}
              title={job.root} onClick={() => browse([])}>Scan root</button>
            {trail.map((crumb, index) => <div key={crumb.id}>
              <span aria-hidden="true">›</span><button type="button" title={crumb.name}
                aria-current={index === trail.length - 1 ? "location" : undefined}
                onClick={() => browse(trail.slice(0, index + 1))}>{crumb.name}</button>
            </div>)}
          </nav>
        </div>
        <div className="explorer-folder-row explorer-tree-header" role="group" aria-label="Sort folders">
          {([{ key: "name", label: "Folder" }, { key: "size", label: "Size" }, { key: "files", label: "Files" }] as const).map(({ key, label }) =>
            <button type="button" key={key} aria-pressed={order.sort === key}
              onClick={() => setOrder(current => ({ sort: key, descending: current.sort === key ? !current.descending : key !== "name" }))}>
              {label} {order.sort === key && <span aria-hidden="true">{order.descending ? "↓" : "↑"}</span>}
            </button>)}
        </div>
        <FolderChildren key={`${job.id}-${folderId}-${order.sort}-${order.descending}`}
          scanId={job.id} parent={folderId} order={order} trail={trail} onBrowse={browse} />
      </section>
      {job.largest.length > 0 && <section className="storage-panel explorer-largest">
        <header><h2>Top folders</h2></header>
        <ol>{job.largest.map(folder => <li key={folder.id}>
          <button type="button" className="explorer-largest-folder" title={folder.path ?? folder.name} onClick={() => browse(folder.trail)}>
            <span><strong>{folder.name}</strong><small>{folder.path}</small></span><span>{size(folder.bytes)}</span>
          </button>
        </li>)}</ol>
      </section>}
    </div>}
    {results && <p className="explorer-footnote">Sizes use file lengths. A hard-linked file is counted at each path.</p>}
  </div>;
}
