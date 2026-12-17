import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

type DataLocation = { directory: string; available: boolean; pending_directory: string | null; message: string | null; };

type StoredCategory = "launch_history" | "game_activity" | "play_history" | "steam_achievements";
type Category = StoredCategory | "notifications" | "steam_sync";
type Review = { rows: number; newest_id: number; newest_start: number; };
type Inventory = Record<StoredCategory, Review> & { database_bytes: number; };

const categories = [
  { id: "launch_history", label: "Activity logs", detail: "Game launch requests in Activity." },
  { id: "notifications", label: "Notification history", detail: "Messages saved in the notification panel." },
  { id: "game_activity", label: "Game Activity", detail: "Current entries for open games. Keeps playtime and statistics." },
  { id: "play_history", label: "Recorded playtime", detail: "Daily playtime, statistics, and current Game Activity entries." },
  { id: "steam_achievements", label: "Steam achievement cache", detail: "Locally saved progress. Turn off Steam achievements in Platforms to stop automatic syncing." },
] as const;

export function ApplicationData({ desktop, notificationIds, notificationBytes, clearNotifications, beforeRestart }: {
  desktop: boolean;
  notificationIds: number[];
  notificationBytes: number;
  clearNotifications: (ids: number[]) => void;
  beforeRestart: () => Promise<boolean>;
}) {
  const [location, setLocation] = useState<DataLocation>();
  const [destination, setDestination] = useState<string>();
  const [moveExisting, setMoveExisting] = useState(true);
  const [locationError, setLocationError] = useState("");
  const locationDialog = useRef<HTMLDialogElement>(null);
  const [steamConnected, setSteamConnected] = useState(false);
  const [inventory, setInventory] = useState<Inventory>();
  const [selected, setSelected] = useState<Category[]>([]);
  const [review, setReview] = useState<{ items: { id: Category; label: string; count: number; record?: Review; }[]; notifications: number[]; }>();
  const [loading, setLoading] = useState(false);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState("");
  const [error, setError] = useState("");
  const dialog = useRef<HTMLDialogElement>(null);
  const count = (id: Category) => id === "notifications" ? notificationIds.length
    : id === "steam_sync" ? Number(steamConnected) : inventory?.[id]?.rows;
  const available = categories.filter(group => count(group.id)).map(group => group.id);
  const chosen = available.filter(id => selected.includes(id));

  const refresh = useCallback(async () => {
    if (!desktop) return;
    setLoading(true);
    void invoke<DataLocation>("data_location").then(setLocation).catch(failure => setLocationError(String(failure)));
    try {
      setInventory(await invoke<Inventory>("application_data"));
      setSteamConnected(Boolean(await invoke<string | null>("steam_sync_account")));
    }
    catch (failure) { setInventory(undefined); setError(String(failure)); }
    finally { setLoading(false); }
  }, [desktop]);

  useEffect(() => { void refresh(); }, [refresh]);
  useEffect(() => {
    if (review && !dialog.current?.open) dialog.current?.showModal();
  }, [review]);

  useEffect(() => {
    if (destination && !locationDialog.current?.open) locationDialog.current?.showModal();
  }, [destination]);

  async function pickLocation() {
    setLocationError("");
    try {
      const parent = await invoke<string | null>("pick_data_folder");
      if (parent) { setMoveExisting(location?.available ?? false); setDestination(parent); }
    } catch (failure) { setLocationError(String(failure)); }
  }

  async function changeLocation() {
    if (busy) return;
    setBusy(true);
    setLocationError("");
    try {
      if (!await beforeRestart()) throw new Error("Save the current note before restarting NYX.");
      if (destination) {
        const pending = await invoke<string>("schedule_data_location", { parent: destination, migrate: moveExisting });
        setLocation(old => old ? { ...old, pending_directory: pending } : old);
      }
      await invoke("restart_for_data_location");
    } catch (failure) { setLocationError(String(failure)); setBusy(false); }
  }

  function reviewDeletion(ids: Category[]) {
    const items = ids.flatMap(id => {
      const rows = count(id);
      if (!rows) return [];
      return [{
        id, count: rows, label: id === "play_history" ? "Recorded playtime" : id === "steam_sync" ? "Steam Library Sync"
          : categories.find(group => group.id === id)?.label ?? "", record: id === "notifications" || id === "steam_sync" ? undefined : inventory?.[id]
      }];
    });
    if (items.length) setReview({ items, notifications: [...notificationIds] });
  }

  async function clearReviewedData() {
    if (!review || busy) return;
    setBusy(true);
    setMessage("");
    setError("");
    try {
      let removed = 0;
      const stored = review.items.filter(item => item.record !== undefined);
      if (stored.length) removed += await invoke<number>("clear_application_data", { items: stored.map(item => ({ category: item.id, reviewed: item.record })) });
      if (review.items.some(item => item.id === "steam_sync")) { await invoke("disconnect_steam_library"); removed++; }
      if (review.items.some(item => item.id === "notifications")) {
        removed += review.notifications.filter(id => notificationIds.includes(id)).length;
        clearNotifications(review.notifications);
      }
      setMessage(`${removed} ${removed === 1 ? "entry" : "entries"} removed.`);
      setSelected([]);
    } catch (failure) { setError(String(failure)); }
    finally { dialog.current?.close(); setBusy(false); void refresh(); }
  }

  async function backup(kind: "import" | "export") {
    setBusy(true);
    setError("");
    setMessage("");
    try {
      const rows = await invoke<number | null>(kind + "_playtime_backup");
      if (rows !== null) {
        setMessage(kind === "export" ? `Exported ${rows} playtime records.` : `Imported or updated ${rows} playtime records.`);
        if (kind === "import") await refresh();
      }
    } catch (failure) { setError(String(failure)); }
    finally { setBusy(false); }
  }

  return <section className="application-data" aria-labelledby="application-data-title">
    <h2 id="application-data-title">Application Data</h2>
    <div className="data-card data-location-card">
      <div><h3>Data location</h3><p className="data-location-path">{location?.directory ?? (desktop ? "Loading…" : "Available in the Windows app")}</p></div>
      <button type="button" disabled={!desktop || !location || busy || !!location.pending_directory} onClick={() => void pickLocation()}>Change location…</button>
      {location && !location.available && <p role="alert">The selected drive is unavailable. Reconnect it to access your saved data.</p>}
      {location?.message && <p role="status">{location.message}</p>}
      {location?.pending_directory && !destination && <div className="game-actions">
        <p>Next location · {location.pending_directory}</p>
        <button type="button" disabled={busy} onClick={() => void changeLocation()}>Restart NYX</button>
      </div>}
      {locationError && !destination && <p role="alert">{locationError}</p>}
    </div>
    <div className="data-overview">
      <div><span>Database allocation</span><strong>{inventory ? (inventory.database_bytes / 1024 ** 2).toFixed(2) + " MiB" : "—"}</strong></div>
      <div><span>Saved notification payload</span><strong>{(notificationBytes / 1024).toFixed(1)} KiB</strong></div>
      {desktop && <button type="button" disabled={loading || busy} onClick={() => { setError(""); void refresh(); }}>Refresh</button>}
    </div>
    <div className="application-data-heading"><h3>Clear application data</h3>
      <button type="button" disabled={!available.length || loading || busy} onClick={() => setSelected(chosen.length === available.length ? [] : available)}>
        {chosen.length && chosen.length === available.length ? "Deselect all" : "Select all"}
      </button>
    </div>
    <div className="data-card">
      <ul>{categories.map(group => <li key={group.id}>
        <label><input type="checkbox" disabled={!count(group.id) || loading || busy} checked={chosen.includes(group.id)}
          onChange={event => setSelected(event.target.checked ? [...selected, group.id] : selected.filter(id => id !== group.id))} />
          <span><strong>{group.label}</strong><small>{group.detail}</small></span>
        </label>
        <span>{count(group.id) ?? "—"} entries</span>
      </li>)}</ul>
      <div className="application-data-heading">
        <div><strong>{chosen.reduce((sum, id) => sum + (count(id) ?? 0), 0)} selected entries</strong>
          <p>SQLite can reuse freed space. The file size may stay the same.</p></div>
        <button type="button" disabled={!chosen.length || loading || busy} onClick={() => reviewDeletion(chosen)}>Review deletion</button>
      </div>
    </div>
    <h3 className="data-protected-title">Protected data</h3>
    <div className="data-card">
      <ul>
        <li><strong>Steam Library Sync</strong><button type="button" disabled={!steamConnected || busy || loading}
          onClick={() => reviewDeletion(["steam_sync"])}>Remove synced data…</button></li>
        <li><strong>Custom artwork</strong><span>Protected</span></li>
        <li><strong>Settings and collections</strong><span>Protected</span></li>
      </ul>
      <div className="game-actions">
        <button type="button" disabled={!desktop || busy || !count("play_history")} onClick={() => void backup("export")}>Export playtime</button>
        <button type="button" disabled={!desktop || busy} onClick={() => void backup("import")}>Import playtime</button>
      </div>
      <p>Import merges playtime with your current records. Standalone games reconnect when you add the same executable path.</p>
    </div>
    {error && <p role="alert">{error}</p>}
    {message && <p role="status">{message}</p>}
    {destination && <dialog ref={locationDialog} className="category-dialog application-data-dialog data-location-dialog"
      aria-labelledby="data-location-title"
      onCancel={event => { event.preventDefault(); if (!busy) setDestination(undefined); }}>
      <h2 id="data-location-title">Change data location</h2>
      <dl><dt>Current folder</dt><dd>{location?.directory}</dd>
        <dt>New folder</dt><dd>{destination.replace(/[\\/]$/, "")}\\NYX Source</dd></dl>
      <label><input type="checkbox" checked={moveExisting} disabled={busy || !location?.available}
        onChange={event => setMoveExisting(event.target.checked)} /> Move existing library, playtime, artwork and notes</label>
      <p>{moveExisting
        ? "NYX will check the copies before switching locations and removing the original database files."
        : "NYX will start with empty databases and keep the files in the current location."}</p>
      <p>Windows keeps credentials and the WebView profile in their current locations.</p>
      {locationError && <p role="alert">{locationError}</p>}
      <footer className="game-actions"><button type="button" disabled={busy} onClick={() => setDestination(undefined)}>Cancel</button>
        <button type="button" disabled={busy} onClick={() => void changeLocation()}>{busy ? "Restarting…" : "Apply and restart"}</button></footer>
    </dialog>}
    {review && <dialog ref={dialog} className="category-dialog application-data-dialog" aria-labelledby="clear-data-title"
      onClose={() => setReview(undefined)} onCancel={event => { if (busy) event.preventDefault(); }}>
      <h2 id="clear-data-title">Review deletion</h2>
      <ul>{review.items.map(item => <li key={item.id}><span>{item.label}</span><strong>{item.count} entries</strong></li>)}</ul>
      <p>The selected entries will be permanently removed.</p>
      {review.items.some(item => item.id === "steam_sync") && <p>This removes the synced library and achievement cache and disconnects the saved Steam credential.</p>}
      {review.items.some(item => item.id === "play_history") && <p>Playtime totals and Recent Games will reset. Open games can begin new sessions after the reset.</p>}
      {review.items.some(item => item.id === "game_activity") && !review.items.some(item => item.id === "play_history") &&
        <p>Game Activity entries will be cleared. Recorded playtime and statistics will stay.</p>}
      <div className="game-actions">
        <button type="button" autoFocus disabled={busy} onClick={() => dialog.current?.close()}>Cancel</button>
        <button type="button" className="destructive-label" disabled={busy} onClick={() => void clearReviewedData()}>Clear permanently</button>
      </div>
    </dialog>}
  </section>;
}
