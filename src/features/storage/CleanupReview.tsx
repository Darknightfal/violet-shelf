import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { capacity } from "./storageFormat";

type Group = { id: string; label: string; count: number; bytes: number; manual: boolean; };
type Report = { scan_id: number; groups: Group[]; skipped: number; limited: boolean; duplicates_limited: boolean; recycle_bins: { drive: string; bytes: number; items: number; }[]; };
type Entry = { path: string; bytes: number; match_number?: number; index?: number; };
type EntryPage = { entries: Entry[]; total: number; };
type Preview = { id: number; count: number; bytes: number; skipped: number; paths: string[]; };
type Outcome = { removed: number; bytes: number; skipped: number; errors: string[]; report: Report; };
type Mode = "recycle" | "permanent";
const size = (bytes: number) => bytes === 0 ? "0 B" : capacity(bytes);

function ReviewPaths({ group, wholeGroup, selected, disabled, onToggle }: {
  group: Group; wholeGroup: boolean; selected: number[]; disabled: boolean; onToggle: (index: number) => void;
}) {
  const [entries, setEntries] = useState<Entry[]>([]);
  const [total, setTotal] = useState(group.count);
  const [error, setError] = useState("");
  const [loading, setLoading] = useState(false);
  const mounted = useRef(true);
  const fetching = useRef(false);

  async function load(offset: number) {
    if (fetching.current) return;
    fetching.current = true;
    setLoading(true);
    setError("");
    try {
      const page = await invoke<EntryPage>("cleanup_review_entries", { group: group.id, offset });
      if (mounted.current) {
        setEntries(current => offset ? [...current, ...page.entries] : page.entries);
        setTotal(page.total);
      }
    } catch (failure) {
      if (mounted.current) setError(String(failure));
    } finally {
      fetching.current = false;
      if (mounted.current) setLoading(false);
    }
  }

  useEffect(() => {
    mounted.current = true;
    void load(0);
    return () => { mounted.current = false; };
  }, []);

  return <div className="cleanup-paths">
    {entries.length > 0 && <ul aria-label={`Paths for ${group.label}`}>{entries.map(entry =>
      <li key={entry.path}>{entry.index !== undefined && <input type="checkbox" aria-label={"Select " + entry.path}
        checked={wholeGroup || selected.includes(entry.index)} disabled={wholeGroup || disabled} onChange={() => onToggle(entry.index!)} />}
        <code title={entry.path}>{entry.match_number && <small>Match {entry.match_number} · </small>}{entry.path}</code>
        <span>{size(entry.bytes)}</span></li>)}</ul>}
    {loading && <p role="status">Reading paths…</p>}
    {error && <p role="status">{error}</p>}
    {entries.length < total && !loading && <button type="button" onClick={() => void load(entries.length)}>
      {error ? "Retry paths" : `Show more paths (${entries.length.toLocaleString()} of ${total.toLocaleString()})`}
    </button>}
  </div>;
}

export function CleanupReview() {
  const [report, setReport] = useState<Report>();
  const [expanded, setExpanded] = useState<string[]>([]);
  const [loading, setLoading] = useState(false);
  const [compareDuplicates, setCompareDuplicates] = useState(false);
  const [error, setError] = useState("");
  const [selectedGroups, setSelectedGroups] = useState<string[]>([]);
  const [selectedFiles, setSelectedFiles] = useState<Record<string, number[]>>({});
  const [preparing, setPreparing] = useState(false);
  const [preview, setPreview] = useState<Preview>();
  const [mode, setMode] = useState<Mode>("recycle");
  const [confirmation, setConfirmation] = useState("");
  const [applying, setApplying] = useState(false);
  const [result, setResult] = useState<{ outcome: Outcome; mode: Mode; }>();
  const mounted = useRef(true);
  const dialog = useRef<HTMLDialogElement>(null);
  const outcomePanel = useRef<HTMLDivElement>(null);
  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);

  useEffect(() => {
    if (preview && !dialog.current?.open) dialog.current?.showModal();
  }, [preview]);

  useEffect(() => {
    if (result) outcomePanel.current?.focus();
  }, [result]);

  function clearSelection() { setSelectedGroups([]); setSelectedFiles({}); }

  async function scan() {
    if (loading || preparing || applying) return;
    setLoading(true);
    setError("");
    setExpanded([]);
    clearSelection();
    setResult(undefined);
    setReport(undefined);
    try {
      const result = await invoke<Report>("scan_cleanup_review", { compareDuplicates });
      if (mounted.current) setReport(result);
    } catch (failure) {
      if (mounted.current) setError(String(failure));
    } finally {
      if (mounted.current) setLoading(false);
    }
  }

  async function reviewSelection() {
    if (!report || preparing) return;
    setError("");
    setPreparing(true);
    try {
      const selected = [
        ...selectedGroups.map(group => ({ group, index: null })),
        ...Object.entries(selectedFiles).filter(([group]) => !selectedGroups.includes(group))
          .flatMap(([group, indices]) => indices.map(index => ({ group, index }))),
      ];
      const next = await invoke<Preview>("prepare_cleanup", { scanId: report.scan_id, selected });
      if (!mounted.current) { void invoke("discard_cleanup", { id: next.id }).catch(() => { }); return; }
      setMode("recycle");
      setConfirmation("");
      setPreview(next);
    } catch (failure) {
      if (mounted.current) setError(String(failure));
    } finally { if (mounted.current) setPreparing(false); }
  }

  function dismissReview() {
    if (preview) void invoke("discard_cleanup", { id: preview.id }).catch(() => { });
    setPreview(undefined);
    setError("");
  }

  async function applySelection() {
    if (!preview || applying || (mode === "permanent" && confirmation !== "DELETE")) return;
    setError("");
    setResult(undefined);
    setApplying(true);
    try {
      const outcome = await invoke<Outcome>("apply_cleanup", { id: preview.id, mode, confirmation });
      if (!mounted.current) return;
      setResult({ outcome, mode });
      setReport(outcome.report);
      setExpanded([]);
      clearSelection();
      setPreview(undefined);
    } catch (failure) {
      if (mounted.current) setError(String(failure));
    } finally { if (mounted.current) setApplying(false); }
  }

  const recognised = report?.groups.filter(group => !group.manual) ?? [];
  const files = recognised.reduce((sum, group) => sum + group.count, 0);
  const bytes = recognised.reduce((sum, group) => sum + group.bytes, 0);
  const selectedCount = recognised.reduce((sum, group) => sum + (selectedGroups.includes(group.id)
    ? group.count : selectedFiles[group.id]?.length ?? 0), 0);
  const busy = loading || preparing || applying;
  return <section className="storage-panel cleanup-review">
    <header><div><h2>Clean up review</h2>
      <p>Review recognised caches and crash dumps before choosing what to remove.</p></div>
      <div className="cleanup-controls">
        <label title="Reads matching-size installer candidates in Downloads to compare their content">
          <input type="checkbox" disabled={busy} checked={compareDuplicates} onChange={event => setCompareDuplicates(event.target.checked)} />
          Compare duplicate installers
        </label>
        <button type="button" disabled={busy} onClick={() => void scan()}>
          {loading ? "Scanning…" : report ? "Scan again" : "Scan"}
        </button>
      </div>
    </header>
    {loading && <progress aria-label="Cleanup review in progress" />}
    {error && !preview && <p role="status">{error}</p>}
    {result && <div className="cleanup-summary" role="status" ref={outcomePanel} tabIndex={-1}>
      <strong>{result.outcome.removed.toLocaleString()} {result.mode === "recycle" ? "sent to Recycle Bin" : "permanently deleted"}</strong>
      <span>{size(result.outcome.bytes)} in files · {result.outcome.skipped.toLocaleString()} skipped</span>
      {result.outcome.errors.length > 0 && <details open={result.outcome.removed === 0}><summary>Skipped files</summary>
        <ul>{result.outcome.errors.map(message => <li key={message}>{message}</li>)}</ul></details>}
    </div>}
    {report && <>
      <div className="cleanup-summary"><strong>{size(bytes)} in recognised caches and dumps</strong>
        <span>{files.toLocaleString()} {files === 1 ? "file" : "files"}</span>
        {report.skipped > 0 && <span>{report.skipped.toLocaleString()} unreadable or protected locations or entries skipped</span>}
        {report.limited && <span>Scan limit reached · Partial results</span>}
        {report.duplicates_limited && <span>Duplicate comparison reached its 1 GiB read limit</span>}
      </div>
      <div className="cleanup-selection">
        <button type="button" disabled={busy || !files} onClick={() => {
          if (selectedCount === files) clearSelection();
          else { setSelectedGroups(recognised.filter(group => group.count > 0).map(group => group.id)); setSelectedFiles({}); }
        }}>{files > 0 && selectedCount === files ? "Clear selection" : "Select all eligible"}</button>
        <span>{selectedCount.toLocaleString()} selected</span>
        <button type="button" className="primary-action" disabled={busy || !selectedCount}
          onClick={() => void reviewSelection()}>{preparing ? "Checking files…" : "Review cleanup"}</button>
      </div>
      <ul className="cleanup-groups">{report.groups.map(group => {
        const open = expanded.includes(group.id);
        const wholeGroup = selectedGroups.includes(group.id);
        return <li key={group.id}>
          <div className="cleanup-group-row">
            {!group.manual ? <input type="checkbox" aria-label={"Select all " + group.label} disabled={busy || !group.count}
              checked={wholeGroup} onChange={() => {
                setSelectedFiles(current => ({ ...current, [group.id]: [] }));
                setSelectedGroups(current => wholeGroup ? current.filter(id => id !== group.id) : [...current, group.id]);
              }} /> : <span aria-hidden="true" />}
            <button type="button" aria-expanded={open} disabled={!group.count || busy} onClick={() =>
              setExpanded(current => open ? current.filter(id => id !== group.id) : [...current, group.id])}>
              <span aria-hidden="true">{open ? "⌄" : "›"}</span><strong>{group.label}{group.manual && <small> · Review only</small>}</strong>
              <span>{group.count.toLocaleString()} {group.count === 1 ? "file" : "files"}</span><span>{size(group.bytes)}</span>
            </button>
          </div>
          {open && <ReviewPaths key={report.scan_id + group.id} group={group} wholeGroup={wholeGroup}
            selected={selectedFiles[group.id] ?? []} disabled={busy} onToggle={index => setSelectedFiles(current => {
              const existing = current[group.id] ?? [];
              return { ...current, [group.id]: existing.includes(index) ? existing.filter(id => id !== index) : [...existing, index] };
            })} />}
        </li>;
      })}</ul>
      <div className="cleanup-recycle">
        <h3>Recycle Bin</h3>
        {report.recycle_bins.length ? <ul aria-label="Recycle Bin usage per drive">{report.recycle_bins.map(bin =>
          <li key={bin.drive}><strong>{bin.drive}</strong><span>{size(bin.bytes)} · {bin.items.toLocaleString()} {bin.items === 1 ? "item" : "items"}</span></li>)}</ul>
          : <p>Windows did not report Recycle Bin usage for these drives.</p>}
      </div>
      <p>Download candidates and Recycle Bin totals are separate from the cache estimate. Only installer-like downloads are reviewed. Windows system locations, game saves, and settings are outside the review.</p>
    </>}
    {preview && <dialog className="category-dialog cleanup-confirmation" ref={dialog} aria-labelledby="cleanup-confirmation-title"
      onClose={dismissReview} onCancel={event => { if (applying) event.preventDefault(); }}>
      <h2 id="cleanup-confirmation-title">Confirm cleanup</h2>
      <p>{preview.count.toLocaleString()} {preview.count === 1 ? "file" : "files"} · {size(preview.bytes)}</p>
      {preview.skipped > 0 && <p>{preview.skipped.toLocaleString()} changed or unavailable files were excluded.</p>}
      <ul aria-label="Reviewed file paths">{preview.paths.map(path => <li key={path}><code>{path}</code></li>)}</ul>
      {preview.paths.length < preview.count && <p>Showing {preview.paths.length} of {preview.count.toLocaleString()} selected paths.</p>}
      <fieldset><legend>Remove using</legend>
        <label><input type="radio" name="cleanup-mode" checked={mode === "recycle"} disabled={applying}
          onChange={() => setMode("recycle")} /> Send to Recycle Bin</label>
        <label><input type="radio" name="cleanup-mode" checked={mode === "permanent"} disabled={applying}
          onChange={() => setMode("permanent")} /> Permanently delete all selected files</label>
      </fieldset>
      {mode === "recycle" ? <p>Files Windows can’t recycle will be skipped.</p> : <label className="cleanup-delete-confirm">
        This bypasses the Recycle Bin. Type DELETE to confirm.
        <input value={confirmation} disabled={applying} onChange={event => setConfirmation(event.target.value)} autoComplete="off" />
      </label>}
      {error && <p role="alert">{error}</p>}
      <div className="game-actions">
        <button type="button" disabled={applying} onClick={() => dialog.current?.close()}>Cancel</button>
        <button type="button" className={mode === "recycle" ? "primary-action" : "destructive-label"}
          disabled={applying || (mode === "permanent" && confirmation !== "DELETE")} onClick={() => void applySelection()}>
          {applying ? "Removing…" : mode === "recycle" ? "Send to Recycle Bin" : "Delete permanently"}
        </button>
      </div>
    </dialog>}
  </section>;
}
