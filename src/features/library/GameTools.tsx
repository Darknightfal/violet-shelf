import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { ArtKind } from "./CoverEditor";
import type { Game } from "./Library";

export type GameProfile = { title: string; genre: string; hidden: boolean; launch_args: string[]; exclude_from_total: boolean; };
export type PlaySummary = { app_id: number; last_seen: number; seconds: number; sessions: number; unique_days: number; first_seen: number; longest: number; };
export type LibraryOptions = {
  layout: "grid" | "list";
  cover_size: number;
  sidebar_width: number;
  source: string;
  drive: string;
  genre: string;
  status: "visible" | "installed" | "missing" | "running" | "hidden";
  smart: "" | "recent" | "forgotten" | "large" | "quick" | "unrecorded";
  tracking: boolean;
  installed_only: boolean;
  recent_order: boolean;
  favourites_only: boolean;
  collection_filter: number;
  expanded: Record<string, boolean>;
};
const defaults: LibraryOptions = {
  layout: "grid", cover_size: 130, sidebar_width: 218, source: "", drive: "", genre: "",
  status: "visible", smart: "", tracking: true, installed_only: true, recent_order: true,
  favourites_only: false, collection_filter: 0, expanded: { all: true },
};
export const emptyProfile: GameProfile = { title: "", genre: "", hidden: false, launch_args: [], exclude_from_total: false };

export function useLibraryTools(desktop: boolean) {
  const [options, setOptions] = useState(defaults);
  const [profiles, setProfiles] = useState<Record<number, GameProfile>>({});
  const [summaries, setSummaries] = useState<Record<number, PlaySummary>>({});
  const [running, setRunning] = useState<Set<number>>(new Set());
  const [error, setError] = useState("");
  const optionsRef = useRef(options);
  const pendingSave = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const saveQueue = useRef<Promise<void>>(Promise.resolve());

  useEffect(() => {
    if (!desktop) return;
    let active = true;
    let reading = false;
    function fail(error: unknown) {
      if (active) setError(String(error));
    }

    async function readActivity() {
      if (reading) return;
      reading = true;
      try {
        const [summary, detected] = await Promise.all([
          invoke<PlaySummary[]>("play_summaries"), invoke<number[]>("running_games"),
        ]);
        if (active) {
          setSummaries(Object.fromEntries(summary.map(item => [item.app_id, item])));
          setRunning(new Set(detected));
        }
      } catch (error) {
        fail(error);
      } finally {
        reading = false;
      }
    }

    void invoke<LibraryOptions>("library_options").then(saved => {
      if (active && optionsRef.current === defaults) {
        optionsRef.current = saved;
        setOptions(saved);
      }
    }).catch(fail);
    void invoke<[number, GameProfile][]>("game_profiles")
      .then(items => { if (active) setProfiles(Object.fromEntries(items)); }).catch(fail);
    void readActivity();
    const timer = window.setInterval(() => void readActivity(), 8000);
    return () => {
      active = false;
      window.clearInterval(timer);
      if (pendingSave.current !== undefined) {
        clearTimeout(pendingSave.current);
        pendingSave.current = undefined;
        const snapshot = optionsRef.current;
        saveQueue.current = saveQueue.current.then(() => invoke<void>("save_library_options", { options: snapshot })).catch(() => { });
      }
    };
  }, [desktop]);

  function changeOptions(patch: Partial<LibraryOptions>) {
    const next = { ...optionsRef.current, ...patch };
    optionsRef.current = next;
    setOptions(next);
    if (!desktop) return;
    clearTimeout(pendingSave.current);
    pendingSave.current = setTimeout(() => {
      pendingSave.current = undefined;
      saveQueue.current = saveQueue.current
        .then(() => invoke<void>("save_library_options", { options: next }))
        .catch(error => setError(String(error)));
    }, 240);
  }

  async function saveProfile(id: number, profile: GameProfile) {
    setError("");
    try {
      await invoke("save_game_profile", { id, profile });
      setProfiles(previous => ({ ...previous, [id]: profile }));
      return true;
    } catch (error) {
      setError(String(error));
      return false;
    }
  }

  return { options, changeOptions, profiles, saveProfile, summaries, running, error };
}

export function gameDrive(game: Game) {
  const path = game.installation ?? game.library;
  const normal = path.startsWith("\\\\?\\") ? path.slice(4) : path;
  return /^[a-z]:/i.exec(normal)?.[0].toUpperCase() ?? "";
}

export function formatPlaytime(seconds: number) {
  if (seconds < 60) return "Less than a minute";
  const minutes = Math.floor(seconds / 60);
  return minutes < 60 ? `${minutes} min` : `${Math.floor(minutes / 60)} h ${minutes % 60} min`;
}

export function GameProfileEditor({ game, profile, onSave, onCancel }: {
  game: Game;
  profile: GameProfile;
  onSave: (profile: GameProfile) => Promise<boolean>;
  onCancel: () => void;
}) {
  const [title, setTitle] = useState(profile.title);
  const [genre, setGenre] = useState(profile.genre);
  const [args, setArgs] = useState(profile.launch_args.join("\n"));
  const [excludeFromTotal, setExcludeFromTotal] = useState(profile.exclude_from_total ?? false);
  const [saving, setSaving] = useState(false);
  return <form className="game-profile-form" onSubmit={async event => {
    event.preventDefault();
    setSaving(true);
    const ok = await onSave({
      ...profile, title: title.trim(), genre: genre.trim(), exclude_from_total: excludeFromTotal,
      launch_args: game.source === "Standalone" ? args.split(/\r?\n/).filter(value => value.trim()) : []
    });
    setSaving(false);
    if (ok) onCancel();
  }}>
    <label>Display name<input maxLength={100} value={title} placeholder={game.name} onChange={event => setTitle(event.target.value)} /></label>
    <label>Genre<input maxLength={60} value={genre} onChange={event => setGenre(event.target.value)} /></label>
    {game.source === "Standalone" && <label>Launch arguments, one per line
      <textarea rows={3} value={args} onChange={event => setArgs(event.target.value)} /></label>}
    <label className="profile-playtime-exclusion">
      <input type="checkbox" checked={excludeFromTotal} onChange={event => setExcludeFromTotal(event.target.checked)} />
      <span>Exclude from total playtime<small>Individual playtime is still tracked.</small></span>
    </label>
    <div className="game-actions"><button type="submit" disabled={saving}>Save information</button>
      <button type="button" onClick={onCancel}>Cancel</button></div>
  </form>;
}

type RecordedSession = { id: number; started: number; ended: number; };

export function GameHistory({ appId, summary, running, activity = false }: {
  appId: number; summary?: PlaySummary; running: boolean; activity?: boolean;
}) {
  const [rows, setRows] = useState<RecordedSession[] | null>(null);
  const [review, setReview] = useState<RecordedSession>();
  const [revision, setRevision] = useState(0);
  const [deleting, setDeleting] = useState(false);
  const removalDialog = useRef<HTMLDialogElement>(null);

  useEffect(() => { if (review && !removalDialog.current?.open) removalDialog.current?.showModal(); }, [review]);

  async function deleteSession() {
    if (!review || deleting) return;
    setDeleting(true);
    setError("");
    try {
      await invoke("delete_game_session", { appId, session: review });
      setRows(current => current?.filter(row => row.id !== review.id) ?? null);
    } catch (failure) { setError(String(failure)); }
    finally {
      setRevision(current => current + 1);
      setDeleting(false);
      removalDialog.current?.close();
    }
  }
  const [error, setError] = useState("");
  useEffect(() => {
    if (!activity && !running) {
      setRows([]);
      return;
    }
    let active = true;
    void invoke<RecordedSession[]>("game_history", { appId, forStatistics: activity }).then(history => {
      if (active) setRows(history);
    }).catch(error => { if (active) setError(String(error)); });
    return () => { active = false; };
  }, [appId, activity, running, summary?.last_seen, revision]);
  const [days, setDays] = useState(30);
  if (activity) {
    const now = Date.now() / 1000;
    const today = new Date(now * 1000);
    const dayBoundary = (offset: number) =>
      new Date(today.getFullYear(), today.getMonth(), today.getDate() + offset).getTime() / 1000;
    const recordedBetween = (from: number, to: number) => (rows ?? []).reduce((seconds, { started, ended }) =>
      seconds + Math.max(0, Math.min(ended, to) - Math.max(started, from)), 0);
    const boundaries = Array.from({ length: 8 }, (_, index) =>
      Math.min(now, dayBoundary(1 - days + Math.floor(index * days / 7))));
    const buckets = Array.from({ length: 7 }, (_, index) => {
      return recordedBetween(boundaries[index], boundaries[index + 1]);
    });
    const weeklyAverage = recordedBetween(dayBoundary(-6), now) / 7;
    const peak = Math.max(1, ...buckets);
    const total = buckets.reduce((sum, seconds) => sum + seconds, 0);
    return <div className="game-activity">
      <div className="game-detail-panel">
        <header><h3>Gaming activity</h3>
          <select aria-label="Gaming activity period" value={days} onChange={event => setDays(Number(event.target.value))}>
            <option value={7}>Past week</option>
            <option value={14}>Past two weeks</option>
            <option value={30}>Past month</option>
          </select>
        </header>
        {error ? <p role="status">{error}</p> : !rows ? <p>Loading activity…</p> : <>
          <strong>{total > 0 ? formatPlaytime(total) : "No recorded time in this period"}</strong>
          {total > 0 && <ol className="game-activity-bars" aria-label="Recorded playtime by period">
            {buckets.map((seconds, index) => {
              const date = new Date(boundaries[index] * 1000).toLocaleDateString();
              const label = date + " · " + (seconds > 0 ? formatPlaytime(seconds) : "No recorded time");
              return <li key={index} aria-label={label} title={label}>
                <span style={{ height: (seconds / peak * 100) + "%" }} />
              </li>;
            })}
          </ol>}
        </>}
      </div>
      {summary && <dl className="game-detail-facts">
        <div><dt title="Distinct local calendar days with recorded play">Unique sessions</dt><dd>{summary.unique_days}</dd></div>
        {rows && <div><dt title="Recorded playtime over the last seven calendar days divided by seven">Average per day</dt>
          <dd>{formatPlaytime(weeklyAverage)}</dd></div>}
        {summary.longest > 0 && <div><dt>Longest session</dt><dd>{formatPlaytime(summary.longest)}</dd></div>}
        <div><dt>First recorded</dt><dd>{new Date(summary.first_seen * 1000).toLocaleDateString()}</dd></div>
      </dl>}
    </div>;
  }
  return <div className="game-history">
    <p>{summary ? `${formatPlaytime(summary.seconds)} recorded across ${summary.unique_days} ${summary.unique_days === 1 ? "day" : "days"} played.`
      : "NYX has no recorded playtime for this game."}</p>
    {error && <p role="status">{error}</p>}
    {!running ? <p>This game isn’t running.</p> : rows?.length === 0 && <p>No current Game Activity entry.</p>}
    {running && rows && rows.length > 0 && <ul>{rows.map(row =>
      <li key={row.id}><time dateTime={new Date(row.started * 1000).toISOString()}>
        {new Date(row.started * 1000).toLocaleString()}</time><span>{formatPlaytime(row.ended - row.started)}</span>
        <button type="button" className="destructive-label session-delete" onClick={() => setReview(row)}
          aria-label={"Delete session from " + new Date(row.started * 1000).toLocaleString()}>Delete</button>
      </li>)}</ul>}
    {review && <dialog ref={removalDialog} className="category-dialog application-data-dialog" aria-labelledby="delete-session-title"
      onClose={() => setReview(undefined)} onCancel={event => { if (deleting) event.preventDefault(); }}>
      <h2 id="delete-session-title">Delete this Game Activity entry?</h2>
      <p>{new Date(review.started * 1000).toLocaleString()} · {formatPlaytime(review.ended - review.started)}</p>
      <p>Recorded playtime and statistics are preserved.</p>
      <div className="game-actions">
        <button type="button" autoFocus disabled={deleting} onClick={() => removalDialog.current?.close()}>Cancel</button>
        <button type="button" className="destructive-label" disabled={deleting} onClick={() => void deleteSession()}>Delete entry</button>
      </div>
    </dialog>}
  </div>;
}

export function CustomArt({ id, kind, className }: { id: number; kind: Exclude<ArtKind, "cover">; className?: string; }) {
  const [source, setSource] = useState("");
  useEffect(() => {
    let active = true;
    let url: string | undefined;
    void invoke<ArrayBuffer>("get_game_art", { appId: id, kind }).then(bytes => {
      if (!active || !bytes.byteLength) return;
      url = URL.createObjectURL(new Blob([bytes]));
      setSource(url);
    }).catch(() => { });
    return () => {
      active = false;
      if (url) URL.revokeObjectURL(url);
    };
  }, [id, kind]);
  return source ? <img src={source} alt="" className={className} /> : null;
}
