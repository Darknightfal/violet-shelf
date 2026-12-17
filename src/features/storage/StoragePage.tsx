import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Cover, type Game } from "../library/Library";
import { type GameProfile } from "../library/GameTools";
import { StorageExplorer } from "./StorageExplorer";
import { CleanupReview } from "./CleanupReview";
import { capacity, type Drive } from "./storageFormat";

type Sort = "largest" | "smallest" | "name" | "launcher";
type InstalledGame = Game & { installation: string; };

function normalPath(path: string) {
  const normalized = path.replaceAll("\\", "/").toLowerCase();
  const pathWithoutPrefix = normalized.startsWith("//?/unc/") ? "//" + normalized.slice(8)
    : normalized.startsWith("//?/") ? normalized.slice(4) : normalized;
  return pathWithoutPrefix.replace(/\/+$/, "");
}

export function StoragePage({ desktop, drives, games, profiles, loading, error, onRefresh, onOpenGame }: {
  desktop: boolean;
  drives: Drive[] | null;
  games: Game[] | null;
  profiles: Record<number, GameProfile>;
  loading: boolean;
  error: string;
  onRefresh: () => void;
  onOpenGame: (id: number) => void;
}) {
  const [drive, setDrive] = useState("");
  const [view, setView] = useState<"Games" | "Explorer" | "Clean up">("Games");
  const [search, setSearch] = useState("");
  const [sort, setSort] = useState<Sort>("largest");
  const [folderError, setFolderError] = useState("");
  const mounted = (drives ?? []).map(disk => ({ ...disk, key: normalPath(disk.mount) }))
    .sort((a, b) => a.mount.localeCompare(b.mount, undefined, { numeric: true }));
  const mountPaths = [...mounted].sort((a, b) => b.key.length - a.key.length);
  const counts = new Map<string, number>();
  const installed = (games ?? []).filter((game): game is InstalledGame => Boolean(game.installation && !game.installing && !profiles[game.id]?.hidden))
    .map(game => {
      const path = normalPath(game.installation);
      const mount = mountPaths.find(disk => path === disk.key || path.startsWith(disk.key + "/"));
      const key = mount?.key ?? "other";
      counts.set(key, (counts.get(key) ?? 0) + 1);
      return { game, key, name: profiles[game.id]?.title || game.name };
    });
  const selected = mounted.some(disk => disk.key === drive) || (drive === "other" && counts.has(drive)) ? drive : "";
  const query = search.trim().toLocaleLowerCase();
  const rows = installed.filter(row => (!selected || row.key === selected)
    && (!query || row.name.toLocaleLowerCase().includes(query) || row.game.name.toLocaleLowerCase().includes(query)))
    .sort((a, b) => {
      const aSize = a.game.size_bytes;
      const bSize = b.game.size_bytes;
      if ((sort === "largest" || sort === "smallest") && (aSize == null) !== (bSize == null)) return aSize == null ? 1 : -1;
      const comparison = sort === "largest" ? (bSize ?? 0) - (aSize ?? 0)
        : sort === "smallest" ? (aSize ?? 0) - (bSize ?? 0)
          : sort === "launcher" ? a.game.source.localeCompare(b.game.source) : 0;
      return comparison || a.name.localeCompare(b.name, undefined, { numeric: true }) || a.game.id - b.game.id;
    });
  const categories = [...mounted.map(disk => ({ key: disk.key, label: disk.mount })), { key: "other", label: "Other locations" }]
    .filter(category => !selected || category.key === selected)
    .map(category => ({ ...category, games: rows.filter(row => row.key === category.key) }))
    .filter(category => category.games.length);
  const size = rows.reduce((sum, row) => sum + (row.game.size_bytes ?? 0), 0);
  const unknown = rows.filter(row => row.game.size_bytes == null).length;

  async function openFolder(game: Game) {
    setFolderError("");
    try { await invoke("open_game_folder", { appId: game.id }); }
    catch (failure) { setFolderError(`${game.name}: ${String(failure)}`); }
  }

  if (!desktop) return <section><p>Drive and game storage are available in the NYX desktop app.</p></section>;

  return <div className="storage-dashboard">
    <div className="storage-view-tabs" role="group" aria-label="Storage view">
      {(["Games", "Explorer", "Clean up"] as const).map(item => <button type="button" key={item} aria-pressed={view === item}
        onClick={() => setView(item)}>{item}</button>)}
    </div>
    {view === "Explorer" ? <StorageExplorer drives={drives} /> : view === "Clean up" ? <CleanupReview /> : <>
      <section className="storage-panel">
        <header><h2>Mounted drives</h2>
          <button type="button" disabled={loading} onClick={onRefresh}>{loading ? "Refreshing…" : "Refresh"}</button>
        </header>
        {error && <p role="status">{error}</p>}
        <div className="storage-drives" role="group" aria-label="Filter games by drive">
          <button type="button" className="storage-drive" aria-pressed={!selected} onClick={() => setDrive("")}>
            <strong>All drives</strong><span>{installed.length} installed</span>
            {mounted.length > 0 && <small>{capacity(mounted.reduce((sum, disk) => sum + disk.available, 0))} free across {mounted.length} {mounted.length === 1 ? "drive" : "drives"}</small>}
          </button>
          {mounted.map(disk => <button type="button" key={disk.key} className="storage-drive" aria-pressed={selected === disk.key}
            onClick={() => setDrive(selected === disk.key ? "" : disk.key)}>
            <strong>{disk.mount}</strong><span>{counts.get(disk.key) ?? 0} installed</span>
            <small>{capacity(disk.available)} free{disk.total > 0 ? ` of ${capacity(disk.total)}` : ""}</small>
            {disk.total > 0 && <meter min={0} max={disk.total} value={Math.max(0, Math.min(disk.total, disk.total - disk.available))}
              aria-label={`Used space on ${disk.mount}`} />}
          </button>)}
          {counts.has("other") && <button type="button" className="storage-drive" aria-pressed={selected === "other"}
            onClick={() => setDrive(selected === "other" ? "" : "other")}>
            <strong>Other locations</strong><span>{counts.get("other")} installed</span>
          </button>}
        </div>
        {drives?.length === 0 && <p>No mounted drives were reported.</p>}
      </section>
      <section className="storage-panel">
        <header><div><h2>Installed games</h2>
          <p>{rows.length} {rows.length === 1 ? "game" : "games"}{rows.length > unknown ? ` · ${capacity(size)} reported` : ""}
            {unknown ? ` · ${unknown} without a reported size` : ""}</p></div>
          <div className="storage-game-filters">
            <input type="search" aria-label="Find installed games" placeholder="Find installed games" value={search}
              onChange={event => setSearch(event.target.value)} />
            <label>Sort by <select value={sort} onChange={event => setSort(event.target.value as Sort)}>
              <option value="largest">Largest first</option><option value="smallest">Smallest first</option>
              <option value="name">Name A–Z</option><option value="launcher">Launcher A–Z</option>
            </select></label>
          </div>
        </header>
        {folderError && <p role="status">{folderError}</p>}
        {categories.length ? <div className="storage-game-categories">{categories.map(category =>
          <div className="storage-game-category" key={category.key}>
            <h3>{category.label} <small>{category.games.length}</small></h3>
            <ul className="game-grid storage-cover-grid">{category.games.map(({ game, name }) =>
              <li key={game.id}>
                <button type="button" className="game-tile" title={`${name} · ${game.source}`} onClick={() => onOpenGame(game.id)}>
                  <Cover game={game} desktop={desktop} /><span className="tile-title">{name}</span>
                </button>
                <div className="storage-cover-meta">
                  <span>{game.size_bytes == null ? "Size unknown" : capacity(game.size_bytes)}</span>
                  <button type="button" className="storage-folder" aria-label={`Open installation folder for ${name}`}
                    title={game.installation} onClick={() => void openFolder(game)}>Folder</button>
                </div>
              </li>)}</ul>
          </div>)}</div> : <p role="status">{loading && !games ? "Reading installed games…" : "No installed games match this view."}</p>}
      </section></>}
  </div>;
}
