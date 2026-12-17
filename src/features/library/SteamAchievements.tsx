import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { Game } from "./Library";
import type { GameProfile, PlaySummary } from "./GameTools";

type Achievement = { apiname: string; name?: string; description?: string; achieved: number; unlocktime: number; };
type Progress = { updated_at: number; entries: Achievement[]; };
type RecentAchievement = { app_id: number; achievement: Achievement; };
type Snapshot = { enabled: boolean; games: { app_id: number; updated_at: number; earned: number; total: number; }[]; recent: RecentAchievement[]; };
const steamCheckInterval = 15_000;
const achievementName = (entry: Achievement) => entry.name || entry.apiname;

function AchievementMark({ earned }: { earned: boolean; }) {
  return <span className={earned ? "achievement-mark earned" : "achievement-mark"} aria-hidden="true">
    <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round">
      {earned ? <path d="M8 4h8v5a4 4 0 1 1-8 0zM8 6H5v1a3 3 0 0 0 3 3m8-4h3v1a3 3 0 0 1-3 3m-4 3v5m-3 1h6" />
        : <><rect x="6" y="10" width="12" height="10" rx="2" /><path d="M9 10V7a3 3 0 1 1 6 0v3" /></>}
    </svg>
  </span>;
}

function UnlockDate({ timestamp }: { timestamp: number; }) {
  const date = new Date(timestamp * 1000);
  return <time dateTime={date.toISOString()}>{date.toLocaleDateString(undefined, { day: "numeric", month: "short", year: "numeric" })}</time>;
}

export function useSteamAchievements(desktop: boolean, active: boolean, games: Game[], playtime: PlaySummary[]) {
  const [snapshot, setSnapshot] = useState<Snapshot>();
  const [error, setError] = useState("");
  const [syncError, setSyncError] = useState("");
  const retryAfter = useRef(new Map<number, number>());
  const nextSyncAt = useRef(0);
  const state = useRef({ games, playtime });
  state.current = { games, playtime };
  const refresh = useCallback(async () => {
    if (!desktop) return;
    try {
      const value = await invoke<Snapshot>("steam_achievement_overview");
      setSnapshot(value);
      setError("");
      return value;
    } catch (failure) { setError(String(failure)); }
  }, [desktop]);

  useEffect(() => {
    if (!desktop || !active) return;
    let current = true;
    let busy = false;
    async function update() {
      if (document.hidden || busy || !current) return;
      busy = true;
      try {
        const data = await refresh();
        if (!current || !data?.enabled) return;
        const now = Date.now();
        if (now < nextSyncAt.current) return;
        const updated = new Map(data.games.map(game => [game.app_id, game.updated_at * 1000]));
        const played = new Map(state.current.playtime.map(row => [row.app_id, row.last_seen]));
        const target = state.current.games.filter(game => {
          const lastSync = updated.get(game.id) ?? 0;
          const playedSinceSync = (played.get(game.id) ?? 0) * 1000 > lastSync;
          const maxAge = (playedSinceSync ? 15 : 360) * 60 * 1000;
          return game.source === "Steam" && (game.available || game.owned)
            && (retryAfter.current.get(game.id) ?? 0) <= now && lastSync < now - maxAge;
        })
          .sort((a, b) => (played.get(b.id) ?? 0) - (played.get(a.id) ?? 0) || Number(b.available) - Number(a.available))[0];
        if (!target) return;
        try {
          nextSyncAt.current = now + steamCheckInterval;
          await invoke<Progress>("steam_achievement_progress", { appId: target.id, refresh: true });
          if (current) { setSyncError(""); await refresh(); }
        } catch (failure) {
          retryAfter.current.set(target.id, now + 60 * 60 * 1000);
          const message = String(failure);
          if (message.includes("HTTP 429")) nextSyncAt.current = Date.now() + 5 * 60_000;
          if (current) setSyncError(message);
        }
      } finally { busy = false; }
    }
    void update();
    const timer = window.setInterval(() => void update(), steamCheckInterval);
    document.addEventListener("visibilitychange", update);
    return () => {
      current = false;
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", update);
    };
  }, [desktop, active, refresh]);

  return { snapshot, error, syncError, refresh };
}

export type AchievementState = ReturnType<typeof useSteamAchievements>;

export function RecentAchievements({ state, games, profiles, placement, onSelect }: {
  state: AchievementState; games: Game[]; profiles: Record<number, GameProfile>; placement: "overview" | "statistics"; onSelect?: (id: number) => void;
}) {
  const data = state.snapshot;
  const titles = new Map(games.map(game => [game.id, profiles[game.id]?.title || game.name]));
  const overview = placement === "overview";
  const recent = (data?.recent ?? []).slice(0, overview ? 6 : 8);
  const earned = data?.games.reduce((sum, game) => sum + game.earned, 0) ?? 0;
  const total = data?.games.reduce((sum, game) => sum + game.total, 0) ?? 0;
  return <section className={overview ? "overview-panel steam-achievements overview-recent-achievements" : "statistics-panel steam-achievements"}>
    <header><h2>Recent achievements</h2>{data?.enabled && !overview && <strong title="Steam games synced to this PC">
      {earned.toLocaleString()} / {total.toLocaleString()} earned</strong>}</header>
    {state.error && <p role="alert">{state.error}</p>}
    {!data && !state.error && <p>Reading Steam achievement data…</p>}
    {data && !data.enabled && <p>Enable Steam achievements in Settings → Platforms.</p>}
    {data?.enabled && <>
      {!overview && <small>Totals cover {data.games.filter(game => game.total > 0).length.toLocaleString()} synced Steam games with achievements.</small>}
      {recent.length ? <ul className="recent-achievement-list">{recent.map(({ app_id, achievement }) => <li key={`${app_id}:${achievement.apiname}`}>
        <AchievementMark earned />
        <div>{onSelect && titles.has(app_id) ? <button type="button" onClick={() => onSelect(app_id)}>{achievement.name || achievement.apiname}</button>
          : <strong>{achievement.name || achievement.apiname}</strong>}
          <small>{titles.get(app_id) ?? `Steam app ${app_id}`}</small></div>
        <UnlockDate timestamp={achievement.unlocktime} />
      </li>)}</ul> : <p>{state.syncError || "No dated Steam unlocks have synced yet. NYX checks Steam games while the app is visible."}</p>}
    </>}
  </section>;
}

export function SteamAchievements({ appId, state }: { appId: number; state: AchievementState; }) {
  const [busy, setBusy] = useState(true);
  const [filter, setFilter] = useState<"all" | "earned" | "locked">("all");
  const [progress, setProgress] = useState<Progress | null>(null);
  const [error, setError] = useState("");
  const enabled = state.snapshot?.enabled;
  const cachedAt = state.snapshot?.games.find(game => game.app_id === appId)?.updated_at;

  useEffect(() => {
    if (!enabled) return;
    let current = true;
    async function readCache() {
      try {
        const cached = await invoke<Progress | null>("steam_achievement_progress", { appId, refresh: false });
        if (current) { setProgress(cached); setError(""); }
      } catch (failure) { if (current) setError(String(failure)); }
      finally { if (current) setBusy(false); }
    }
    void readCache();
    return () => { current = false; };
  }, [appId, enabled, cachedAt]);

  async function refresh() {
    setBusy(true);
    setError("");
    try { setProgress(await invoke<Progress>("steam_achievement_progress", { appId, refresh: true })); await state.refresh(); }
    catch (failure) { setError(String(failure)); }
    finally { setBusy(false); }
  }

  const total = progress?.entries.length ?? 0;
  const earned = (progress?.entries ?? []).filter(entry => entry.achieved === 1)
    .sort((a, b) => b.unlocktime - a.unlocktime || achievementName(a).localeCompare(achievementName(b)));
  const locked = (progress?.entries ?? []).filter(entry => entry.achieved !== 1)
    .sort((a, b) => achievementName(a).localeCompare(achievementName(b)));
  const unlocked = earned.length;
  const group = (label: string, entries: Achievement[]) => <section><h3>{label} ({entries.length})</h3>
    {entries.length ? <ul>{entries.map(entry => <li key={entry.apiname}>
      <AchievementMark earned={entry.achieved === 1} />
      <div><strong>{achievementName(entry)}</strong>{entry.description && <small>{entry.description}</small>}</div>
      {entry.achieved === 1 && <span>{entry.unlocktime > 0 ? <UnlockDate timestamp={entry.unlocktime} /> : "Earned"}</span>}
    </li>)}</ul> : <p>No {label.toLowerCase()} achievements.</p>}</section>;
  return <section className="game-detail-panel steam-achievements">
    <header><h3>Steam achievements</h3>{enabled && <button type="button" disabled={busy} onClick={() => void refresh()}>
      {busy ? "Loading…" : progress ? "Refresh" : "Load from Steam"}</button>}</header>
    {state.error && <p role="alert">{state.error}</p>}
    {enabled === undefined && !state.error && <p>Checking Steam connection…</p>}
    {enabled === false && <p>Enable Steam achievements in Settings → Platforms.</p>}
    {error && <div className="achievement-sync-error" role="alert"><strong>{progress ? "Couldn’t refresh. Showing saved progress." : "Couldn’t load achievements."}</strong><small>{error}</small></div>}
    {enabled && !progress && !error && <p role="status">{busy ? "Checking saved progress…" : "Select Load from Steam to sync this game."}</p>}
    {enabled && progress && <>
      {total === 0 ? <p>Steam reported no achievements for this game.</p> : <>
        <div className="steam-achievement-progress"><div><strong>{unlocked} / {total} unlocked</strong><span>{Math.round(unlocked / total * 100)}%</span></div>
          <progress aria-label="Achievements unlocked" value={unlocked} max={total} /></div>
        <div className="achievement-filters" role="group" aria-label="Filter achievements">
          {([["all", "All"], ["earned", "Earned"], ["locked", "Locked"]] as const).map(([value, text]) =>
            <button type="button" key={value} aria-pressed={filter === value} onClick={() => setFilter(value)}>{text}</button>)}
        </div>
        <div className="steam-achievement-scroll" tabIndex={0} aria-label="Achievements">
          {filter !== "locked" && group("Earned", earned)}{filter !== "earned" && group("Locked", locked)}</div>
      </>}
      <small>Last synced {new Date(progress.updated_at * 1000).toLocaleString()}</small>
    </>}
  </section>;
}
