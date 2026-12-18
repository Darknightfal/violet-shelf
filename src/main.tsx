import { useCallback, useEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { invoke, isTauri } from "@tauri-apps/api/core";
import moonLogo from "./nyx-moon.png?no-inline";
import { Cover, GameBanner, Library, type Game } from "./features/library/Library";
import { formatPlaytime, type PlaySummary, type GameProfile } from "./features/library/GameTools";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { version } from "../package.json";
import { ApplicationData } from "./features/settings/ApplicationData";
import { InstallGames, LauncherSupport } from "./features/library/InstallGames";
import { SteamLibrarySettings } from "./features/settings/SteamLibrarySettings";
import { SettingsCenter, loadPreferences, type Preferences } from "./features/settings/SettingsCenter";
import { SettingsField } from "./features/settings/SettingsRows";
import { GeneralSettings, LibrarySettings, type GeneralOptions } from "./features/settings/GeneralLibrarySettings";
import { OverlayWindow } from "./features/overlay/GameOverlay";
import { RecentAchievements, useSteamAchievements } from "./features/library/SteamAchievements";
import { ModManager } from "./features/mods/ModManager";
import { StatisticsPage } from "./features/statistics/StatisticsPage";
import { StoragePage } from "./features/storage/StoragePage";
import { capacity, type Drive } from "./features/storage/storageFormat";
import { NotesPage } from "./features/notes/NotesPage";
import { UpdateInbox } from "./features/updates/UpdateInbox";
import "./styles.css";

const pages = ["Overview", "Games", "Mod Manager", "Storage", "Statistics", "Activity", "Notes", "Settings", "Information"] as const;
type Page = (typeof pages)[number];
type Snapshot = { drives: Drive[] };
type LaunchEvent = { timestamp: number; app_id: number; handed_off: boolean };
type LibraryScan = { games: Game[]; warnings: string[] };
const desktop = isTauri();

const primaryPages = pages.filter((item) => item !== "Settings" && item !== "Information");
const iconPaths: Record<Page | "Search" | "Menu" | "Notifications", string> = {
  Overview: "M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zM14 14h7v7h-7z",
  Games: "M7 7h10c2 0 3 2 4 5l1 4c0 2-2 3-4 1l-2-2H8l-2 2c-2 2-4 1-4-1l1-4c1-3 2-5 4-5zM7 10v4m-2-2h4m6-1h.01m3 2h.01",
  "Mod Manager": "M21 6.5a6 6 0 0 1-7.7 7.2L6 21a2.12 2.12 0 0 1-3-3l7.3-7.3A6 6 0 0 1 17.5 3L14 6.5l.5 3 3 .5L21 6.5Z",
  Storage: "M4 8l2-4h12l2 4 2 6v5H2v-5zm-2 6h20m-16 2h3",
  Statistics: "M4 20v-5m5 5V9m5 11v-7m5 7V5",
  Activity: "M4 5v5h5M4 10a8 8 0 1 1 0 5m8-8v5l3 2",
  Notes: "M5 3h10l4 4v14H5zM14 3v5h5M8 12h8m-8 4h8",
  Settings: "m10 3-.6 2.4-2 .9-2.2-.9-2 3.4L5 10v3l-1.8 1.2 2 3.4 2.2-.9 2 .9.6 2.4h4l.6-2.4 2-.9 2.2.9 2-3.4L19 13v-3l1.8-1.2-2-3.4-2.2.9-2-.9L14 3zm2 6a3 3 0 1 0 0 6 3 3 0 0 0 0-6z",
  Information: "M12 11v6m0-10h.01M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0Z",
  Search: "M15.5 15.5 21 21M17 10a7 7 0 1 1-14 0 7 7 0 0 1 14 0z",
  Menu: "M4 6h16M4 12h12M4 18h8",
  Notifications: "M5 10a7 7 0 0 1 14 0v5l2 2H3l2-2zm5 10h4"
};
function Icon({ name }: { name: keyof typeof iconPaths }) {
  return (
    <svg viewBox="0 0 24 24" width="17" height="17" fill="none" stroke="currentColor" strokeWidth="1.65" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d={iconPaths[name]} />
    </svg>
  );
}

const desktopWindow = desktop ? getCurrentWindow() : null;
const resizeEdges = ["South", "West", "East", "NorthWest", "NorthEast", "SouthWest", "SouthEast"] as const;

function useDesktopQuery<T>(command: string) {
  const [data, setData] = useState<T | null>(null);
  const [error, setError] = useState("");
  const [loading, setLoading] = useState(false);
  const refreshing = useRef(false);
  const refreshPending = useRef(false);

  const refresh = useCallback(
    async (afterCurrent = false) => {
      if (refreshing.current) {
        if (afterCurrent) refreshPending.current = true;
        return;
      }
      refreshing.current = true;
      setLoading(true);
      setError("");
      try {
        do {
          refreshPending.current = false;
          try {
            const result = await invoke<T>(command);
            if (!refreshPending.current) setData(result);
          } catch (failure) {
            if (!refreshPending.current) setError(String(failure));
          }
        } while (refreshPending.current);
      } finally {
        refreshing.current = false;
        setLoading(false);
      }
    },
    [command]
  );

  return { data, error, loading, refresh };
}

type Notification = { id: number; message: string; unread: boolean };
const notificationKey = "nyx.notifications";

function loadNotifications(): Notification[] {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(notificationKey) ?? "[]");
    if (Array.isArray(value))
      return value
        .filter(
          (item): item is Notification =>
            item && typeof item.id === "number" && item.id > 0 && item.id <= 8.64e15 && typeof item.message === "string" && !/^Launch request (handed to|sent to|through) /i.test(item.message) && typeof item.unread === "boolean"
        )
        .slice(0, 50);
  } catch {}
  return [];
}

function App() {
  const [activeTab, setActiveTab] = useState<Page | null>(desktop ? null : "Overview");
  const [installGame, setInstallGame] = useState<Game>();
  const [showClientTools, setShowClientTools] = useState(false);
  const [requestingInstall, setRequestingInstall] = useState(false);
  const installDialog = useRef<HTMLDialogElement>(null);
  const [steamLocations, setSteamLocations] = useState<string[]>([]);
  const [installError, setInstallError] = useState("");
  const [requestedGame, setRequestedGame] = useState<{ id: number }>();
  const clearRequestedGame = useCallback(() => setRequestedGame(undefined), []);
  const [query, setQuery] = useState("");
  const searchDialog = useRef<HTMLDialogElement>(null);
  const [preferences, setPreferences] = useState(loadPreferences);
  const [generalOptions, setGeneralOptions] = useState<GeneralOptions>();
  useEffect(() => {
    const systemTheme = window.matchMedia("(prefers-color-scheme: light)");
    const root = document.documentElement;
    function applyTheme() {
      root.dataset.theme = preferences.theme === "System" ? (systemTheme.matches ? "Light" : "Midnight") : preferences.theme;
      root.dataset.accent = preferences.accent;
      root.dataset.corners = preferences.corners;
      root.dataset.motion = String(preferences.motion);
      root.style.setProperty("--nyx-custom-accent", preferences.customAccent);
      root.style.setProperty("--nyx-custom-theme", preferences.customTheme);
    }
    applyTheme();
    systemTheme.addEventListener("change", applyTheme);
    return () => systemTheme.removeEventListener("change", applyTheme);
  }, [preferences.theme, preferences.customTheme, preferences.accent, preferences.customAccent, preferences.corners, preferences.motion]);
  useEffect(() => {
    const scale = Number.parseInt(preferences.scale, 10) / 100;
    if (desktop) void getCurrentWebview().setZoom(scale).catch(reportWindowError);
    else document.documentElement.style.setProperty("zoom", String(scale));
  }, [preferences.scale]);
  const page = activeTab ?? "Overview";
  const [autoDetect, setAutoDetect] = useState<boolean | null>(null);
  const [saving, setSaving] = useState(false);
  const [settingsError, setSettingsError] = useState("");
  const [notesGame, setNotesGame] = useState<number | null>(null);
  const [notesVisited, setNotesVisited] = useState(false);
  const titlePress = useRef<{ x: number; y: number; id: number } | null>(null);
  const [stopping, setStopping] = useState(false);
  const [runningOnOverview, setRunningOnOverview] = useState<number[]>([]);
  const [forceTarget, setForceTarget] = useState<Game>();
  const forceDialog = useRef<HTMLDialogElement>(null);
  const [launching, setLaunching] = useState<number | null>(null);
  const launchPending = useRef(false);
  const [notifications, setNotifications] = useState(loadNotifications);
  const notificationPanel = useRef<HTMLDetailsElement>(null);
  const notificationSequence = useRef(notifications[0]?.id ?? 0);
  const unreadNotifications = notifications.filter((item) => item.unread).length;

  const clearNotifications = useCallback((ids?: number[]) => {
    setNotifications((current) => (ids ? current.filter((item) => !ids.includes(item.id)) : []));
  }, []);

  async function flushNotes() {
    if (!notesVisited && activeTab !== "Notes") return true;
    return new Promise<boolean>((resolve) => window.dispatchEvent(new CustomEvent("nyx-notes-flush", { detail: resolve })));
  }

  function notify(message: string) {
    const id = Math.max(Date.now(), notificationSequence.current + 1);
    notificationSequence.current = id;
    const unread = !notificationPanel.current?.open;
    setNotifications((current) => [{ id, message, unread }, ...current].slice(0, 50));
  }

  useEffect(() => {
    try {
      localStorage.setItem(notificationKey, JSON.stringify(notifications));
    } catch (error) {
      console.error("Could not save NYX notifications", error);
    }
  }, [notifications]);

  useEffect(() => {
    function dismiss(event: PointerEvent) {
      const panel = notificationPanel.current;
      if (panel?.open && !panel.contains(event.target as Node)) panel.open = false;
    }
    window.addEventListener("pointerdown", dismiss);
    return () => window.removeEventListener("pointerdown", dismiss);
  }, []);
  const activity = useDesktopQuery<{ recent: PlaySummary[]; week_seconds: number; days: { date: string; seconds: number }[] }>("overview_activity");
  const refreshActivity = activity.refresh;
  const profiles = useDesktopQuery<[number, GameProfile][]>("game_profiles");
  const refreshProfiles = profiles.refresh;
  const games = useDesktopQuery<LibraryScan>("discover_games");
  const achievements = useSteamAchievements(desktop, page !== "Settings", games.data?.games ?? [], activity.data?.recent ?? []);
  const system = useDesktopQuery<Snapshot>("inspect_system");
  const events = useDesktopQuery<LaunchEvent[]>("recent_events");
  const refreshGames = games.refresh;
  const refreshSystem = system.refresh;
  const refreshEvents = events.refresh;

  useEffect(() => {
    const { startupPage } = loadPreferences();
    let last = "Overview";
    try {
      last = localStorage.getItem("nyx.last-tab") ?? last;
    } catch {}
    const page = startupPage === "Last tab" ? (pages.find((item) => item === last) ?? "Overview") : startupPage === "Games" ? "Games" : "Overview";
    setActiveTab((current) => current ?? page);
    if (desktop)
      void invoke<GeneralOptions>("general_settings")
        .then(setGeneralOptions)
        .catch((error) => setSettingsError(String(error)));
  }, []);

  function openGameNotes(id: number) {
    navigate("Notes");
    setNotesGame(id);
  }

  function navigate(selected: Page) {
    if (selected === "Notes" || page === "Notes") setNotesVisited(true);
    if (selected === "Notes") setNotesGame(null);
    if ((selected === "Games" || selected === "Mod Manager") && selected !== page && desktop && autoDetect) void refreshGames();
    setActiveTab(selected);
    try {
      localStorage.setItem("nyx.last-tab", selected);
    } catch {}
    if (desktop) {
      void invoke("set_active_tab", { selected }).catch((error) => {
        console.error("Could not remember the active NYX tab", error);
      });
    }
  }

  useEffect(() => {
    if (!desktop) return;
    let active = true;
    let work: number | undefined;
    const frame = requestAnimationFrame(() => {
      work = window.setTimeout(async () => {
        try {
          const enabled = await invoke<boolean>("get_auto_detect");
          if (!active) return;
          setAutoDetect(enabled);
          if (enabled) {
            void refreshGames();
            void refreshSystem();
          }
        } catch (error) {
          if (active) setSettingsError(String(error));
        }
      }, 0);
    });
    return () => {
      active = false;
      cancelAnimationFrame(frame);
      window.clearTimeout(work);
    };
  }, [refreshGames, refreshSystem]);

  useEffect(() => {
    if (!desktop || !autoDetect || (page !== "Games" && page !== "Overview")) return;
    const refreshVisible = () => {
      if (!document.hidden) void refreshGames();
    };
    const timer = window.setInterval(refreshVisible, 30_000);
    window.addEventListener("focus", refreshVisible);
    document.addEventListener("visibilitychange", refreshVisible);
    return () => {
      window.clearInterval(timer);
      window.removeEventListener("focus", refreshVisible);
      document.removeEventListener("visibilitychange", refreshVisible);
    };
  }, [autoDetect, page, refreshGames]);

  useEffect(() => {
    if (desktop && page === "Activity") void refreshEvents();
  }, [page, refreshEvents]);

  useEffect(() => {
    if (desktop && page === "Statistics") void refreshProfiles();
  }, [page, refreshProfiles]);

  useEffect(() => {
    if (desktop && page === "Storage") {
      void refreshSystem();
      void refreshGames();
      void refreshProfiles();
    }
  }, [page, refreshSystem, refreshGames, refreshProfiles]);

  useEffect(() => {
    if (!desktop || page !== "Overview") return;
    function refreshVisible() {
      if (!document.hidden) void refreshActivity();
    }
    refreshVisible();
    void refreshProfiles();
    const timer = window.setInterval(refreshVisible, 30_000);
    document.addEventListener("visibilitychange", refreshVisible);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", refreshVisible);
    };
  }, [page, refreshActivity, refreshProfiles]);

  useEffect(() => {
    if (!desktop || page !== "Overview") return;
    let active = true;
    async function refreshRunning() {
      if (document.hidden) return;
      try {
        const ids = await invoke<number[]>("running_games");
        if (active) setRunningOnOverview(ids);
      } catch {
        if (active) setRunningOnOverview([]);
      }
    }
    void refreshRunning();
    const timer = window.setInterval(() => void refreshRunning(), 8000);
    document.addEventListener("visibilitychange", refreshRunning);
    return () => {
      active = false;
      clearInterval(timer);
      document.removeEventListener("visibilitychange", refreshRunning);
    };
  }, [page]);

  useEffect(() => {
    if (forceTarget && !forceDialog.current?.open) forceDialog.current?.showModal();
  }, [forceTarget]);

  async function stopGame(game: Game, force = false) {
    if (stopping) return;
    setStopping(true);
    try {
      await invoke("stop_game", { appId: game.id, force });
      if (preferences.notifyStop) notify(force ? `Force quit requested for ${game.name}.` : `Close requested for ${game.name}. Check the game for a save prompt.`);
    } catch (error) {
      notify(String(error));
    } finally {
      setStopping(false);
    }
  }

  function openSearch() {
    if (searchDialog.current?.open) return;
    setQuery("");
    if (desktop) void refreshProfiles();
    searchDialog.current?.showModal();
  }

  useEffect(() => {
    function shortcut(event: KeyboardEvent) {
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "k") {
        event.preventDefault();
        openSearch();
      }
    }
    window.addEventListener("keydown", shortcut);
    return () => window.removeEventListener("keydown", shortcut);
  }, [refreshProfiles]);

  useEffect(() => {
    if (installGame?.source !== "Steam") return;
    let current = true;
    setSteamLocations([]);
    setInstallError("");
    installDialog.current?.showModal();
    void invoke<string[]>("steam_library_locations")
      .then((paths) => {
        if (current) setSteamLocations(paths);
      })
      .catch((error) => {
        if (current) setInstallError(String(error));
      });
    return () => {
      current = false;
    };
  }, [installGame]);

  async function confirmInstall() {
    if (!installGame || requestingInstall) return;
    setRequestingInstall(true);
    setInstallError("");
    try {
      await invoke("install_game", { client: "steam", gameReference: String(installGame.id) });
      if (preferences.notifyInstall) notify("Install request sent to Steam for " + installGame.name + ".");
      installDialog.current?.close();
    } catch (error) {
      setInstallError(String(error));
    } finally {
      setRequestingInstall(false);
    }
  }

  function changePreferences(patch: Partial<Preferences>) {
    const next = { ...preferences, ...patch };
    try {
      const { hover, ...stored } = next;
      localStorage.setItem("nyx.preferences", JSON.stringify({ ...stored, expandedGameHover: hover }));
      setPreferences(next);
    } catch {
      notify("NYX could not save the preference.");
    }
  }

  function openGameDetails(id: number) {
    setRequestedGame({ id });
    navigate("Games");
  }

  function navLink(item: Page) {
    return (
      <button type="button" key={item} aria-label={item} title={item} className="workspace-link" aria-current={activeTab === item ? "page" : undefined} onClick={() => navigate(item)}>
        <Icon name={item} />
        <span>{item}</span>
      </button>
    );
  }

  function reportWindowError(error: unknown) {
    notify(String(error));
  }

  async function saveAutoDetect(enabled: boolean) {
    setSaving(true);
    setSettingsError("");
    try {
      await invoke("set_auto_detect", { enabled });
      setAutoDetect(enabled);
    } catch (error) {
      setSettingsError(String(error));
    } finally {
      setSaving(false);
    }
  }

  async function play(appId: number) {
    if (launchPending.current) return;
    launchPending.current = true;
    setLaunching(appId);
    try {
      const logError = await invoke<string | null>("launch_game", { appId });
      if (logError) notify("Launch activity could not be saved.");
      if (library.some(game => game.id === appId && game.source === "Lunar Client")) return;
      const deadline = Date.now() + 20_000;
      while (Date.now() < deadline) {
        const running = await invoke<number[]>("running_games");
        if (running.includes(appId)) break;
        await new Promise((resolve) => window.setTimeout(resolve, 1_000));
      }
    } catch (error) {
      notify(String(error));
    } finally {
      launchPending.current = false;
      setLaunching(null);
    }
  }

  const library = games.data?.games ?? [];
  const profileById = new Map(profiles.data ?? []);
  const searchableGames = library.filter((game) => !profileById.get(game.id)?.hidden).map((game) => ({ ...game, name: profileById.get(game.id)?.title || game.name }));
  const gamesById = new Map(searchableGames.map((game) => [game.id, game]));
  const recordedGames = (activity.data?.recent ?? []).flatMap((record) => {
    const game = gamesById.get(record.app_id);
    return game ? [{ game, record }] : [];
  });
  const activityPeak = Math.max(1, ...(activity.data?.days.map((day) => day.seconds) ?? []));
  const continued = recordedGames.find(({ game }) => game.available);
  const mostPlayed = [...recordedGames]
    .filter(({ record }) => record.seconds > 0)
    .sort((left, right) => right.record.seconds - left.record.seconds)
    .slice(0, 5);
  const found = query.trim() ? searchableGames.filter((game) => game.name.toLocaleLowerCase().includes(query.trim().toLocaleLowerCase())).slice(0, 20) : [];

  return (
    <div
      className={`shell${page === "Games" || page === "Mod Manager" ? " games-shell" : ""}`}
      data-theme={preferences.theme}
      data-accent={preferences.accent}
      data-density={preferences.density}
      data-corners={preferences.corners}
      data-motion={preferences.motion}
      data-contrast={preferences.contrast}
      data-navigation={preferences.navigation}>
      <header
        className="app-title-bar"
        onPointerDown={(event) => {
          if (!desktopWindow || event.button !== 0 || !(event.target instanceof Element) || event.target.closest(".app-notifications, .update-inbox, .window-controls")) return;
          titlePress.current = { x: event.screenX, y: event.screenY, id: event.pointerId };
          event.currentTarget.setPointerCapture(event.pointerId);
        }}
        onPointerMove={(event) => {
          const press = titlePress.current;
          if (!press || press.id !== event.pointerId || !(event.buttons & 1) || Math.hypot(event.screenX - press.x, event.screenY - press.y) < 4) return;
          titlePress.current = null;
          if (event.currentTarget.hasPointerCapture(event.pointerId)) event.currentTarget.releasePointerCapture(event.pointerId);
          void invoke("drag_title_bar").catch(reportWindowError);
        }}
        onPointerUp={() => {
          titlePress.current = null;
        }}
        onPointerCancel={() => {
          titlePress.current = null;
        }}
        onLostPointerCapture={() => {
          titlePress.current = null;
        }}
        onDoubleClick={(event) => {
          if (desktopWindow && event.target instanceof Element && !event.target.closest(".app-notifications, .update-inbox, .window-controls")) {
            void desktopWindow.toggleMaximize().catch(reportWindowError);
          }
        }}>
        <div className="brand">
          <img src={moonLogo} alt="" width="21" height="21" />
          NYX
        </div>
        <span className="app-subtitle">Dark Goes Nya</span>
        <details
          ref={notificationPanel}
          className="app-notifications"
          data-tauri-drag-region="false"
          onToggle={(event) => {
            if (event.currentTarget.open) setNotifications((current) => current.map((item) => ({ ...item, unread: false })));
          }}
          onKeyDown={(event) => {
            if (event.key === "Escape" && event.currentTarget.open) {
              event.currentTarget.open = false;
              event.currentTarget.querySelector("summary")?.focus();
            }
          }}>
          <summary aria-label={unreadNotifications ? `Notifications, ${unreadNotifications} unread` : "Notifications"} title="Notifications">
            <Icon name="Notifications" />
            {preferences.unread && unreadNotifications > 0 && <span className="notification-dot" aria-hidden="true" />}
          </summary>
          <div className="notification-popover">
            <header>
              <h2>Notifications</h2>
              <button
                type="button"
                disabled={!notifications.length}
                onClick={() => {
                  clearNotifications();
                  notificationPanel.current?.querySelector("summary")?.focus();
                }}>
                Clear
              </button>
            </header>
            {notifications.length ? (
              <ul>
                {notifications.map((item) => (
                  <li key={item.id}>
                    <span>{item.message}</span>
                    <time dateTime={new Date(item.id).toISOString()}>{new Date(item.id).toLocaleString()}</time>
                  </li>
                ))}
              </ul>
            ) : (
              <p>No notifications.</p>
            )}
          </div>
        </details>
        <UpdateInbox
          beforeOpen={() => {
            if (notificationPanel.current) notificationPanel.current.open = false;
          }}
        />
        {desktopWindow && (
          <div className="window-controls" data-tauri-drag-region="false">
            <button
              type="button"
              aria-label="Minimize"
              title="Minimize"
              onClick={() =>
                void flushNotes()
                  .then((saved) => {
                    if (saved) return desktopWindow.minimize();
                  })
                  .catch(reportWindowError)
              }>
              −
            </button>
            <button type="button" aria-label="Maximize or restore" title="Maximize or restore" onClick={() => void desktopWindow.toggleMaximize().catch(reportWindowError)}>
              □
            </button>
            <button
              type="button"
              className="window-close"
              aria-label={generalOptions?.close_to_tray === false ? "Exit NYX" : "Close to tray"}
              title={generalOptions?.close_to_tray === false ? "Exit NYX" : "Close to tray"}
              onClick={() =>
                void flushNotes()
                  .then((saved) => {
                    if (saved) return desktopWindow.close();
                  })
                  .catch(reportWindowError)
              }>
              ×
            </button>
          </div>
        )}
      </header>
      <aside className="workspace-sidebar" aria-label="Workspace">
        <div className="workspace-heading">
          <Icon name="Menu" />
          <span>Workspace</span>
        </div>
        <nav id="workspace-navigation" aria-label="Main navigation">
          {primaryPages.map(navLink)}
        </nav>
        <div className="workspace-bottom">
          {navLink("Settings")}
          {navLink("Information")}
          <small className="workspace-version">NYX v{version}</small>
        </div>
      </aside>
      <main className={activeTab === null ? "restoring-tab" : page === "Settings" ? "settings-page" : page === "Statistics" ? "statistics-page" : page === "Overview" ? "overview-page" : page === "Notes" ? "notes-workspace" : undefined}>
        {page !== "Games" && page !== "Mod Manager" && page !== "Notes" && (
          <div className="workspace-page-heading">
            <h1>{page}</h1>
            <button type="button" aria-label="Search games" title="Search games (Ctrl+K)" onClick={openSearch}>
              <Icon name="Search" />
            </button>
          </div>
        )}
        {!desktop && <p role="status">Browser preview. Discovery requires the Windows app.</p>}
        {page === "Overview" && (
          <div className="overview">
            <div className="overview-featured">
              <section className="overview-hero">
                {continued ? (
                  <>
                    <div className="overview-art">
                      <GameBanner key={continued.game.id} id={continued.game.id} desktop={desktop} />
                    </div>
                    <div className="overview-continue">
                      <div>
                        <small>Continue playing</small>
                        <h2>{continued.game.name}</h2>
                        <p>{formatPlaytime(continued.record.seconds)} played</p>
                      </div>
                      {runningOnOverview.includes(continued.game.id) ? (
                        <button type="button" className="primary-action" disabled={stopping} onClick={() => void stopGame(continued.game)}>
                          Stop Game
                        </button>
                      ) : (
                        <button type="button" className="primary-action" disabled={launching !== null} onClick={() => void play(continued.game.id)} aria-label={launching === continued.game.id ? "Launching" : "Play"}>
                          {launching === continued.game.id ? "…" : "▷ Play"}
                        </button>
                      )}
                    </div>
                  </>
                ) : (
                  <div className="overview-continue">
                    <div>
                      <h2>Continue playing</h2>
                      <p>{activity.data && games.data ? "Your most recently played game will appear here." : "Play history is currently unavailable."}</p>
                    </div>
                    <button type="button" onClick={() => navigate("Games")}>
                      Open library
                    </button>
                  </div>
                )}
              </section>
              <section className="overview-panel">
                <header>
                  <h2>Recently played</h2>
                  <button type="button" onClick={() => navigate("Games")}>
                    Library
                  </button>
                </header>
                {recordedGames.length > 0 ? (
                  <ul className="overview-game-list">
                    {recordedGames.slice(0, 6).map(({ game, record }) => (
                      <li key={game.id}>
                        <button type="button" onClick={() => openGameDetails(game.id)}>
                          <Cover game={game} desktop={desktop} thumbnail />
                          <span className="overview-game-name">{game.name}</span>
                          <time dateTime={new Date(record.last_seen * 1000).toISOString()}>{new Date(record.last_seen * 1000).toLocaleDateString(undefined, { month: "short", day: "numeric" })}</time>
                        </button>
                      </li>
                    ))}
                  </ul>
                ) : (
                  <p>{activity.data && games.data ? "Recently played games will appear here." : "Play history is currently unavailable."}</p>
                )}
              </section>
            </div>
            <div className="overview-summary-grid">
              <div className="overview-summary-main">
                <div className="overview-metrics overview-metrics-main">
                  <div>
                    <span>Playtime · past 7 days</span>
                    <strong>{activity.data ? (activity.data.week_seconds ? formatPlaytime(activity.data.week_seconds) : "0 min") : "—"}</strong>
                  </div>
                  <button type="button" onClick={() => navigate("Games")}>
                    <span>Installed games</span>
                    <strong>{games.data ? games.data.games.filter((game) => game.installation).length : "—"}</strong>
                  </button>
                </div>
                <div className="overview-breakdown">
                  <section className="overview-panel">
                    <header>
                      <h2>Most played</h2>
                    </header>
                    {mostPlayed.length > 0 ? (
                      <ul className="overview-game-list">
                        {mostPlayed.map(({ game, record }) => (
                          <li key={game.id}>
                            <button type="button" onClick={() => openGameDetails(game.id)}>
                              <span className="overview-game-name">{game.name}</span>
                              <meter min={0} max={mostPlayed[0].record.seconds} value={record.seconds} aria-label={game.name + " recorded playtime"} aria-valuetext={formatPlaytime(record.seconds)} />
                              <span>{formatPlaytime(record.seconds)}</span>
                            </button>
                          </li>
                        ))}
                      </ul>
                    ) : (
                      <p>No recorded playtime to rank yet.</p>
                    )}
                  </section>
                  <section className="overview-panel">
                    <header>
                      <h2>Free space by drive</h2>
                      <button type="button" onClick={() => navigate("Storage")}>
                        Storage
                      </button>
                    </header>
                    {system.data?.drives.length ? (
                      <ul className="overview-drive-list">
                        {system.data.drives.map((drive) => (
                          <li key={drive.mount}>
                            <span>
                              <Icon name="Storage" />
                              {drive.mount}
                            </span>
                            <strong>{capacity(drive.available)} free</strong>
                          </li>
                        ))}
                      </ul>
                    ) : (
                      <p>{system.data ? "No mounted drives were reported." : "Drive information is currently unavailable."}</p>
                    )}
                  </section>
                </div>
                <section className="overview-panel overview-activity">
                  <header>
                    <h2>Gaming Activity</h2>
                    <span>Last 7 calendar days</span>
                  </header>
                  {activity.data ? (
                    <ul className="overview-activity-bars" aria-label="Recorded playtime by day">
                      {activity.data.days.map((day) => {
                        const date = new Date(day.date + "T12:00:00");
                        const name = date.toLocaleDateString(undefined, { weekday: "long", day: "numeric", month: "short" });
                        const label = name + " · " + (day.seconds ? formatPlaytime(day.seconds) : "0 min");
                        return (
                          <li key={day.date} title={label} aria-label={label}>
                            <span className="overview-activity-track" aria-hidden="true">
                              <span style={{ height: day.seconds ? Math.max(6, (day.seconds / activityPeak) * 100) + "%" : 0 }} />
                            </span>
                            <span aria-hidden="true">{date.toLocaleDateString(undefined, { weekday: "short" })}</span>
                          </li>
                        );
                      })}
                    </ul>
                  ) : (
                    <p>{activity.loading ? "Loading playtime…" : "Playtime is unavailable."}</p>
                  )}
                </section>
              </div>
              <div className="overview-summary-side">
                <div className="overview-metrics overview-storage-metric">
                  <button type="button" onClick={() => navigate("Storage")}>
                    <span>Free storage</span>
                    <strong>{system.data ? capacity(system.data.drives.reduce((sum, drive) => sum + drive.available, 0)) : "—"}</strong>
                  </button>
                </div>
                {desktop && <RecentAchievements state={achievements} games={games.data?.games ?? []} placement="overview" profiles={Object.fromEntries(profiles.data ?? [])} onSelect={openGameDetails} />}
              </div>
            </div>
            {(games.error || system.error || activity.error) && <p role="status">{[games.error, system.error, activity.error].filter(Boolean).join(" · ")}</p>}
          </div>
        )}
        {page === "Mod Manager" && <ModManager games={library} onResult={(message, failed) => {
          if (failed ? preferences.notifyModErrors : preferences.notifyMods) notify(message);
        }} play={id => void play(id)} />}
        {page === "Games" && (
          <Library
            games={games.data?.games ?? null}
            error={games.error}
            warnings={games.data?.warnings ?? []}
            loading={games.loading}
            achievements={achievements}
            desktop={desktop}
            launching={launching}
            expandedHover={preferences.hover}
            requestedGame={requestedGame}
            onRequestedGameOpened={clearRequestedGame}
            onOpenNotes={openGameNotes}
            onRefresh={() => void refreshGames(true)}
            onPlay={(id) => void play(id)}
            onInstall={(game) => {
              setInstallGame(game);
              if (game?.source !== "Steam") setShowClientTools(true);
            }}
            stopping={stopping}
            onStop={(game) => void stopGame(game)}
            onForceQuit={setForceTarget}
          />
        )}
        {page === "Storage" && (
          <StoragePage
            desktop={desktop}
            drives={system.data?.drives ?? null}
            games={games.data?.games ?? null}
            profiles={Object.fromEntries(profiles.data ?? [])}
            loading={system.loading || games.loading}
            error={[system.error, games.error].filter(Boolean).join(" · ")}
            onRefresh={() => {
              void refreshSystem();
              void refreshGames();
            }}
            onOpenGame={openGameDetails}
          />
        )}
        {page === "Activity" && (
          <section>
            <h2>Game launch requests</h2>
            {events.loading && <p role="status">Loading activity…</p>}
            {events.error && <p role="status">{events.error}</p>}
            {events.data?.length === 0 && <p>No recent launch requests.</p>}
            {events.data && (
              <ul>
                {events.data.map((event, index) => (
                  <li key={index}>
                    <time dateTime={new Date(event.timestamp * 1000).toISOString()}>{new Date(event.timestamp * 1000).toLocaleString()}</time>
                    <span>{games.data?.games.find((game) => game.id === event.app_id)?.name ?? (event.app_id <= 0xffffffff ? `Steam app ${event.app_id}` : "External game")}</span>
                    <span>{event.handed_off ? "Launch requested" : "Launch failed"}</span>
                  </li>
                ))}
              </ul>
            )}
          </section>
        )}
        {(notesVisited || page === "Notes") && <NotesPage desktop={desktop} visible={page === "Notes"} games={games.data?.games ?? []} gameFilter={notesGame} clearGameFilter={() => setNotesGame(null)} openGame={openGameDetails} />}
        {page === "Settings" && (
          <SettingsCenter
            desktop={desktop}
            preferences={preferences}
            change={changePreferences}
            general={
              <GeneralSettings
                desktop={desktop}
                options={generalOptions}
                onSaved={setGeneralOptions}
                preferences={preferences}
                onPreferences={changePreferences}
                discovery={
                  <SettingsField id="discovery" error={settingsError}>
                    <input type="checkbox" checked={autoDetect ?? false} disabled={!desktop || autoDetect === null || saving} onChange={(event) => void saveAutoDetect(event.target.checked)} />
                  </SettingsField>
                }
              />
            }
            library={<LibrarySettings desktop={desktop} />}
            platforms={<SteamLibrarySettings desktop={desktop} refreshGames={refreshGames} />}
            data={
              <ApplicationData
                desktop={desktop}
                beforeRestart={flushNotes}
                notificationIds={notifications.map((item) => item.id)}
                notificationBytes={new TextEncoder().encode(JSON.stringify(notifications)).byteLength}
                clearNotifications={clearNotifications}
              />
            }
          />
        )}
        {page === "Information" && (
          <div className="information-content">
            <section aria-labelledby="about-nyx-heading">
              <h2 id="about-nyx-heading">About NYX</h2>
              <p className="about-version">Version {version} · Dark Goes Nya</p>
              <p>NYX brings supported PC game libraries into one place. You can launch games, organise them into collections, customise artwork, and track playtime locally.</p>
            </section>
            <LauncherSupport />
            <section aria-labelledby="local-data-heading">
              <h2 id="local-data-heading">Your data</h2>
              <p>
                NYX stores library data, collections, playtime, artwork, and notes on this PC. New installs use the NYX folder in Local AppData. Use Settings → Application Data to move the databases, review saved data, or import and export playtime.
              </p>
              <p>
                You can encrypt individual Notes categories. Keep their passwords somewhere safe, since NYX cannot reset them. Exclude a title from combined playtime in its Edit game information menu to keep its individual history without counting it
                in totals.
              </p>
              <p>This source build runs locally without activation or automatic updates.</p>
              <p>Steam library sync and achievements are optional. NYX stores your API key in Windows Credential Manager. When achievements are enabled, NYX checks Steam games while the app is visible.</p>
            </section>
          </div>
        )}
        {page === "Statistics" && <StatisticsPage desktop={desktop} games={games.data?.games ?? []} achievements={achievements} profiles={Object.fromEntries(profiles.data ?? [])} onOpenGame={openGameDetails} />}
      </main>
      {desktopWindow &&
        resizeEdges.map((edge) => (
          <div
            key={edge}
            className={"resize-edge resize-" + edge.toLowerCase()}
            aria-hidden="true"
            onMouseDown={(event) => {
              if (event.button === 0) void desktopWindow.startResizeDragging(edge).catch(reportWindowError);
            }}
          />
        ))}
      {showClientTools && (
        <dialog
          className="category-dialog install-clients-dialog"
          ref={(dialog) => {
            if (dialog && !dialog.open) dialog.showModal();
          }}
          aria-labelledby="install-clients-title"
          onClose={() => setShowClientTools(false)}
          onClick={(event) => {
            if (event.target === event.currentTarget) event.currentTarget.close();
          }}>
          <header>
            <h2 id="install-clients-title">Install games</h2>
            <button type="button" onClick={() => setShowClientTools(false)} aria-label="Close install options">
              ×
            </button>
          </header>
          <InstallGames
            desktop={desktop}
            game={installGame}
            games={games.data?.games ?? null}
            onOpenGame={(id) => {
              setShowClientTools(false);
              openGameDetails(id);
            }}
            rescanning={games.loading}
            onRescan={() => void refreshGames()}
          />
        </dialog>
      )}
      {installGame?.source === "Steam" && (
        <dialog
          ref={installDialog}
          className="category-dialog install-review"
          aria-labelledby="install-title"
          onClose={() => setInstallGame(undefined)}
          onCancel={(event) => {
            if (requestingInstall) event.preventDefault();
          }}>
          <h2 id="install-title">Install game</h2>
          <div className="install-review-game">
            <Cover game={installGame} desktop={desktop} thumbnail />
            <strong>{installGame.name}</strong>
          </div>
          <p>Start the install here. NYX opens Steam automatically. Steam handles the final confirmation and download.</p>
          {steamLocations.length > 0 && (
            <ul>
              {steamLocations.map((path) => {
                const drive = system.data?.drives.find((item) => path.toLowerCase().startsWith(item.mount.toLowerCase()));
                return (
                  <li key={path}>
                    <span>{path}</span>
                    <span>{drive ? capacity(drive.available) + " free" : "Free space unavailable"}</span>
                  </li>
                );
              })}
            </ul>
          )}
          {installError && <p role="alert">{installError}</p>}
          <div className="game-actions">
            <button type="button" autoFocus disabled={requestingInstall} onClick={() => installDialog.current?.close()}>
              Cancel
            </button>
            <button type="button" className="primary-action" disabled={requestingInstall} onClick={() => void confirmInstall()}>
              {requestingInstall ? "Requesting…" : "Install game"}
            </button>
          </div>
        </dialog>
      )}
      {forceTarget && (
        <dialog ref={forceDialog} className="category-dialog" aria-labelledby="force-quit-title" onClose={() => setForceTarget(undefined)}>
          <h2 id="force-quit-title">Force quit {forceTarget.name}?</h2>
          <p>Unsaved progress may be lost.</p>
          <div className="game-actions">
            <button type="button" autoFocus onClick={() => forceDialog.current?.close()}>
              Cancel
            </button>
            <button
              type="button"
              className="destructive-label"
              disabled={stopping}
              onClick={() => {
                forceDialog.current?.close();
                void stopGame(forceTarget, true);
              }}>
              Force Quit
            </button>
          </div>
        </dialog>
      )}
      <dialog ref={searchDialog} className="workspace-search" aria-label="Search games">
        <div>
          <input type="search" aria-label="Search games" placeholder="Search games" autoFocus value={query} onChange={(event) => setQuery(event.target.value)} />
          <button type="button" onClick={() => searchDialog.current?.close()}>
            Close
          </button>
        </div>
        {query.trim() &&
          (found.length ? (
            <ul>
              {found.map((game) => (
                <li key={game.id}>
                  <button
                    type="button"
                    onClick={() => {
                      openGameDetails(game.id);
                      searchDialog.current?.close();
                    }}>
                    {game.name}
                  </button>
                </li>
              ))}
            </ul>
          ) : (
            <p>No games found.</p>
          ))}
      </dialog>
    </div>
  );
}

document.addEventListener("contextmenu", event => {
  if (!(event.target instanceof Element && event.target.matches("[data-note-editor]:read-write"))) event.preventDefault();
});
document.addEventListener(
  "dragstart",
  (event) => {
    if (!(event.target instanceof HTMLImageElement)) return;
    event.preventDefault();
    event.stopPropagation();
  },
  true
);

const isOverlay = desktop && desktopWindow?.label === "game-overlay";
if (isOverlay) document.documentElement.dataset.gameOverlay = "";
createRoot(document.getElementById("root")!).render(
  isOverlay ? <OverlayWindow /> : <App />
);
