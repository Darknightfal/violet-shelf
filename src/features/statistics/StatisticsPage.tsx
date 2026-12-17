import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Cover, type Game } from "../library/Library";
import { formatPlaytime, type GameProfile } from "../library/GameTools";
import { RecentAchievements, type AchievementState } from "../library/SteamAchievements";

type Period = "week" | "month" | "all";
type RankBy = "seconds" | "sessions" | "longest";
type GameStats = { app_id: number; launcher: string; seconds: number; sessions: number; longest: number; };
type TrendPoint = { date: string; seconds: number; };
type Statistics = {
  seconds: number;
  calendar_days: number;
  longest_session: number;
  days_played: number;
  games: GameStats[];
  trend: TrendPoint[];
  granularity: "day" | "month" | "year";
  launchers: Record<string, number>;
};

const periods: { value: Period; label: string; }[] = [
  { value: "week", label: "7 days" }, { value: "month", label: "30 days" }, { value: "all", label: "All time" },
];
const duration = (seconds: number) => seconds >= 60 ? formatPlaytime(seconds) : seconds > 0 ? `${Math.floor(seconds)} sec` : "0 min";

function formatDate(date: string, granularity: Statistics["granularity"], full = false) {
  if (granularity === "year") return date;
  const day = new Date(`${granularity === "month" ? date + "-01" : date}T00:00:00`);
  return day.toLocaleDateString(undefined, granularity === "month" ? { month: "short", year: "numeric" }
    : { day: "numeric", month: "short", ...(full ? { year: "numeric" } : {}) });
}

export function StatisticsPage({ desktop, games, profiles, onOpenGame, achievements }: {
  desktop: boolean;
  games: Game[];
  profiles: Record<number, GameProfile>;
  onOpenGame: (id: number) => void;
  achievements: AchievementState;
}) {
  const [period, setPeriod] = useState<Period>("month");
  const [launcher, setLauncher] = useState("");
  const [ranking, setRanking] = useState<RankBy>("seconds");
  const [highlighted, setHighlighted] = useState<string>();
  const [data, setData] = useState<Statistics>();
  const [error, setError] = useState("");
  const [filtering, setFiltering] = useState(false);
  const [revision, setRevision] = useState(0);

  useEffect(() => {
    if (!desktop) return;
    let current = true;
    let fetching = false;
    async function refresh() {
      if (fetching || document.hidden) return;
      fetching = true;
      try {
        const result = await invoke<Statistics>("gaming_statistics", { period, launcher: launcher || null });
        if (current) { setData(result); setError(""); }
      } catch (failure) {
        if (current) { setData(undefined); setError(String(failure)); }
      } finally {
        fetching = false;
        if (current) setFiltering(false);
      }
    }
    void refresh();
    const timer = window.setInterval(refresh, 30_000);
    document.addEventListener("visibilitychange", refresh);
    return () => {
      current = false;
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", refresh);
    };
  }, [desktop, period, launcher, revision]);

  function changeFilter(nextPeriod: Period, nextLauncher: string) {
    if (period === nextPeriod && launcher === nextLauncher) return;
    setPeriod(nextPeriod);
    setLauncher(nextLauncher);
    setHighlighted(undefined);
    setError("");
    setFiltering(true);
  }

  if (!desktop) return <section><p>Playtime statistics are available in the NYX desktop app.</p></section>;

  const gamesById = new Map(games.map(game => [game.id, game]));
  const ranked = (data?.games ?? []).filter(row => !profiles[row.app_id]?.hidden).map(row => {
    const game = gamesById.get(row.app_id);
    const title = profiles[row.app_id]?.title || game?.name || (row.launcher === "Steam" ? `Steam app ${row.app_id}` : "Game unavailable");
    return { ...row, game, title };
  }).sort((a, b) => b[ranking] - a[ranking] || b.seconds - a.seconds || a.title.localeCompare(b.title));
  const sessions = data?.games.reduce((sum, game) => sum + game.sessions, 0) ?? 0;
  const peak = data?.trend.reduce((highest, point) => Math.max(highest, point.seconds), 0) ?? 0;
  const selected = data?.trend.find(point => point.date === highlighted);
  const launchers = Object.entries(data?.launchers ?? {}).filter(([, seconds]) => seconds > 0).sort(([, a], [, b]) => b - a);
  const launcherPeak = launchers[0]?.[1] ?? 1;
  const rankPeak = ranked[0]?.[ranking] || 1;
  const launcherOptions = [...new Set([launcher, ...Object.keys(data?.launchers ?? {})])].filter(Boolean).sort();

  return <div className="statistics-dashboard">
    <div className="statistics-toolbar">
      <div className="statistics-period" role="group" aria-label="Playtime period">
        {periods.map(({ value, label }) => <button type="button" key={value} aria-pressed={period === value}
          onClick={() => changeFilter(value, launcher)}>{label}</button>)}
      </div>
      <label>Launcher <select value={launcher} onChange={event => changeFilter(period, event.target.value)}>
        <option value="">All launchers</option>
        {launcherOptions.map(name => <option key={name}>{name}</option>)}
      </select></label>
    </div>
    {error && <div className="statistics-error" role="status"><p>{error}</p>
      <button type="button" onClick={() => { setError(""); setRevision(value => value + 1); }}>Retry</button></div>}
    {(!data || filtering) && !error && <p role="status">Reading recorded playtime…</p>}
    {data && <>
      <dl className="statistics-metrics">
        <div><dt title="Time with at least one matching game open">Playtime</dt><dd>{duration(data.seconds)}</dd></div>
        <div><dt>Days played</dt><dd>{data.days_played}</dd></div>
        <div><dt>Games played</dt><dd>{data.games.length}</dd></div>
        <div><dt title="Sessions started in this period">Sessions</dt><dd>{sessions}</dd></div>
        <div><dt title={`Total playtime divided by ${data.calendar_days} calendar days`}>Average per day</dt><dd>{data.calendar_days ? duration(data.seconds / data.calendar_days) : "—"}</dd></div>
        <div><dt title="Longest included session started in this period">Longest session</dt><dd>{data.longest_session ? duration(data.longest_session) : "—"}</dd></div>
      </dl>
      <section className="statistics-panel statistics-trend">
        <header><h2>Playtime trend</h2>
          {selected ? <span>{formatDate(selected.date, data.granularity, true)} · {duration(selected.seconds)}</span>
            : <span>{period === "all" ? "Last 90 days" : ""}{period === "all" && peak > 0 ? " · " : ""}{peak > 0 ? "Peak " + duration(peak) : ""}</span>}</header>
        {peak > 0 ? <>
          <div className="statistics-bars" role="group" aria-label="Recorded playtime chart">
            {data.trend.map(point => <button type="button" key={point.date} aria-pressed={highlighted === point.date}
              title={`${formatDate(point.date, data.granularity, true)} · ${duration(point.seconds)}`}
              aria-label={`${formatDate(point.date, data.granularity, true)}, ${duration(point.seconds)}`}
              onClick={() => setHighlighted(point.date)}>
              <span style={{ height: point.seconds ? `${Math.max(2, point.seconds / peak * 100)}%` : 0 }} />
            </button>)}
          </div>
          <div className="statistics-axis" aria-hidden="true"><span>{formatDate(data.trend[0].date, data.granularity)}</span>
            {data.trend.length > 1 && <span>{formatDate(data.trend[data.trend.length - 1].date, data.granularity)}</span>}</div>
        </> : <p>{period === "all" ? "No playtime recorded in the last 90 days." : "No playtime recorded for this selection."}</p>}
      </section>
    </>}
    <div className="statistics-lower" aria-busy={filtering}>
      <div className="statistics-playtime">
        {data && <>
          <section className="statistics-panel">
            <header><h2>Playtime by launcher</h2></header>
            {launchers.length ? <ul className="statistics-launchers">{launchers.map(([name, seconds]) =>
              <li key={name}><button type="button" aria-pressed={launcher === name}
                onClick={() => changeFilter(period, launcher === name ? "" : name)}>
                <span>{name}</span><strong>{duration(seconds)}</strong>
                <span className="statistics-track" aria-hidden="true"><span style={{ width: `${seconds / launcherPeak * 100}%` }} /></span>
              </button></li>)}</ul> : <p>No launcher activity in this period.</p>}
          </section>
          <section className="statistics-panel">
            <header><h2>Most-played games</h2><label>Sort by <select value={ranking}
              onChange={event => setRanking(event.target.value as RankBy)}>
              <option value="seconds">Playtime</option><option value="sessions">Sessions</option><option value="longest">Longest session</option>
            </select></label></header>
            {ranked.length ? <ul className="statistics-games">{ranked.slice(0, 8).map((row, index) =>
              <li key={row.app_id}>
                <span className="statistics-rank">{index + 1}</span>
                {row.game ? <button type="button" className="statistics-game-name" onClick={() => onOpenGame(row.app_id)}>
                  <Cover game={row.game} desktop={desktop} thumbnail /><span>{row.title}<small>{row.launcher}</small></span>
                </button> : <span className="statistics-game-name">{row.title}<small>{row.launcher}</small></span>}
                <span className="statistics-track" aria-hidden="true"><span style={{ width: `${row[ranking] / rankPeak * 100}%` }} /></span>
                <strong className="statistics-game-value">{ranking === "sessions" ? `${row.sessions} ${row.sessions === 1 ? "session" : "sessions"}` : duration(row[ranking])}</strong>
              </li>)}</ul> : <p>No games with recorded playtime in this selection.</p>}
          </section>
        </>}
      </div>
      <RecentAchievements state={achievements} games={games} profiles={profiles} placement="statistics" />
    </div>
  </div>;
}
