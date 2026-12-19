import { useEffect, useMemo, useRef, useState, type MouseEvent, type PointerEvent as ReactPointerEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import { createPortal } from "react-dom";
import moonLogo from "../../nyx-moon.png?no-inline";
import { CoverEditor, type ArtKind } from "./CoverEditor";
import { SteamAchievements, type AchievementState } from "./SteamAchievements";
import { CustomArt, emptyProfile, formatPlaytime, gameDrive, GameHistory, GameProfileEditor, useLibraryTools, type LibraryOptions, type PlaySummary } from "./GameTools";

export type Game = {
  id: number;
  name: string;
  library: string;
  source: "Steam" | "Epic" | "Riot" | "Xbox" | "EA" | "Ubisoft" | "Rockstar" | "Battle.net" | "Lunar Client" | "Standalone";
  available: boolean;
  installation: string | null;
  owned?: boolean;
  installing?: boolean;
  size_bytes: number | null;
};
type Collection = { id: number; name: string; games: number[]; color: string; icon: string; };
const collectionIcons: Record<string, string> = { folder: "", star: "★", heart: "♥", bolt: "ϟ", moon: "☾" };
type ShelfSort = "az" | "za" | "recently_added" | "playtime";
type Shelf = { collection_id: number; sort_mode: ShelfSort; enabled: boolean; };
const allGamesShelf: Shelf = { collection_id: 0, sort_mode: "az", enabled: true };
const recentShelfId = -2;
type GameMenu = { settings: boolean; game: Game; x: number; y: number; anchor: HTMLButtonElement; };
type CollectionChange =
  | { kind: "create"; name: string; }
  | { kind: "rename"; id: number; name: string; }
  | { kind: "delete"; id: number; }
  | { kind: "membership"; id: number; app_id: number; enabled: boolean; }
  | { kind: "shelf"; id: number; enabled: boolean; }
  | { kind: "recent_shelf"; enabled: boolean; }
  | { kind: "shelf_sort"; id: number; sort: ShelfSort; }
  | { kind: "shelf_move"; id: number; target: number; }
  | { kind: "style"; id: number; color: string; icon: string; };

type LibraryProps = {
  games: Game[] | null;
  error: string;
  warnings: string[];
  loading: boolean;
  desktop: boolean;
  achievements: AchievementState;
  launching: number | null;
  expandedHover: boolean;
  requestedGame?: { id: number; };
  onRequestedGameOpened?: () => void;
  onOpenNotes: (id: number) => void;
  onRefresh: () => void;
  onPlay: (appId: number) => void;
  onInstall: (game?: Game) => void;
  stopping: boolean;
  onStop: (game: Game) => void;
  onForceQuit: (game: Game) => void;
};

export function HomeIcon() {
  return <svg viewBox="0 0 24 24" width="17" height="17" fill="none" stroke="currentColor"
    strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d="m3 10 9-7 9 7M5.5 9v11h5v-6h3v6h5V9" />
  </svg>;
}

function ShelfGrip() {
  return <svg className="shelf-grip" viewBox="0 0 18 12" width="18" height="12" fill="currentColor" aria-hidden="true">
    {[4, 8].map(y => [4, 9, 14].map(x => <circle key={`${x}-${y}`} cx={x} cy={y} r="1.3" />))}
  </svg>;
}

export function GameBanner({ id, desktop }: { id: number; desktop: boolean; }) {
  const [source, setSource] = useState("");
  useEffect(() => {
    if (!desktop) return;
    let active = true;
    let url: string | undefined;
    void invoke<ArrayBuffer>("game_banner", { appId: id }).then(bytes => {
      if (!active || !bytes.byteLength) return;
      url = URL.createObjectURL(new Blob([bytes], { type: "image/jpeg" }));
      setSource(url);
    }).catch(() => { });
    return () => {
      active = false;
      if (url) URL.revokeObjectURL(url);
    };
  }, [desktop, id]);
  return source
    ? <img className="banner-art" src={source} alt="" onError={() => setSource("")} />
    : <img className="banner-placeholder" src={moonLogo} alt="" />;
}

function HoverGameStats({ item, summary, desktop }: { item: Game; summary?: PlaySummary; desktop: boolean; }) {
  const [seconds, setSeconds] = useState<number>();
  useEffect(() => {
    if (!desktop || !summary) return;
    let active = true;
    const timer = window.setTimeout(() => {
      void invoke<number>("recent_game_seconds", { appId: item.id }).then(value => {
        if (active) setSeconds(value);
      }).catch(() => { });
    }, 120);
    return () => { active = false; window.clearTimeout(timer); };
  }, [desktop, item.id, summary]);
  return <dl className="tile-hover-stats">
    <div><dt>Total playtime</dt><dd>{summary ? formatPlaytime(summary.seconds) : "Unrecorded"}</dd></div>
    {seconds !== undefined && <div><dt>Past 2 weeks</dt><dd>{seconds ? formatPlaytime(seconds) : "0 min"}</dd></div>}
    <div><dt>Last played</dt><dd>{summary ? new Date(summary.last_seen * 1000).toLocaleDateString() : "Unrecorded"}</dd></div>
    <div><dt>Size</dt><dd>{item.size_bytes == null ? "Unknown" : (item.size_bytes / 1024 ** 3).toFixed(1) + " GiB"}</dd></div>
  </dl>;
}

export function Cover({ game, desktop, thumbnail = false }: { game: Game; desktop: boolean; thumbnail?: boolean; }) {
  const frame = useRef<HTMLSpanElement>(null);
  const [source, setSource] = useState<string>();

  useEffect(() => {
    if (!frame.current || !desktop) return;
    let active = true;
    let url: string | undefined;
    const observer = new IntersectionObserver(entries => {
      if (!entries.some(entry => entry.isIntersecting)) return;
      observer.disconnect();
      void invoke<ArrayBuffer>("game_artwork", { appId: game.id, thumbnail }).then(bytes => {
        if (!active || !bytes.byteLength) return;
        const type = new Uint8Array(bytes)[0] === 0x89 ? "image/png" : "image/jpeg";
        url = URL.createObjectURL(new Blob([bytes], { type }));
        setSource(url);
      }).catch(() => { });
    }, { rootMargin: "100px" });
    observer.observe(frame.current);
    return () => {
      active = false;
      observer.disconnect();
      if (url) URL.revokeObjectURL(url);
    };
  }, [desktop, game.id, thumbnail]);

  return <span className={thumbnail ? "game-cover game-thumbnail" : "game-cover"} ref={frame}>
    {source
      ? <img src={source} alt="" onError={() => setSource(undefined)} />
      : <img className="cover-placeholder" src={moonLogo} alt="" />}
  </span>;
}

export function Library(props: LibraryProps) {
  const [modStates,setModStates]=useState<Record<number,string>>({});
  useEffect(()=>{
    if(!props.desktop) return;
    let live=true;
    for(const game of props.games??[]){
      if(!game.installation || !(game.id===526870 || (game.source==="Epic" && game.name.toLowerCase()==="satisfactory"))) continue;
      invoke<{enabled:boolean}>("mod_installation",{source:game.source})
        .then(info=>{if(live)setModStates(old=>({...old,[game.id]:info.enabled?"Mods enabled":"Mods disabled"}));})
        .catch(()=>{if(live)setModStates(old=>({...old,[game.id]:"Mod status unknown"}));});
    }
    return ()=>{live=false;};
  },[props.desktop,props.games]);
  const { options, changeOptions, profiles, saveProfile, summaries, running, error: toolsError } = useLibraryTools(props.desktop);
  const [query, setQuery] = useState("");
  const [favourites, setFavourites] = useState<number[] | null>(null);
  const [favouriteError, setFavouriteError] = useState("");
  const [savingFavourite, setSavingFavourite] = useState(false);
  const [selected, setSelected] = useState<number | null>(null);
  const [listVisible, setListVisible] = useState(true);
  const [collections, setCollections] = useState<Collection[] | null>(null);
  const [managedCollectionId, setManagedCollectionId] = useState<number | null>(null);
  const [collectionEditor, setCollectionEditor] = useState<"create" | "manage" | null>(null);
  const [collectionName, setCollectionName] = useState("");
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [collectionBusy, setCollectionBusy] = useState(false);
  const [collectionError, setCollectionError] = useState("");
  const [previewWidth, setPreviewWidth] = useState<number | null>(null);
  const sidebarResize = useRef<{ x: number; start: number; next: number; } | null>(null);
  const [selection, setSelection] = useState<number[]>([]);
  const selectionAnchor = useRef<number | null>(null);
  const [draggedGames, setDraggedGames] = useState<number[] | null>(null);
  const [categoryDrop, setCategoryDrop] = useState<number | null>(null);
  const [detailMode, setDetailMode] = useState<"overview" | "statistics" | "storage" | "history" | "information">("overview");
  const [profileGame, setProfileGame] = useState<Game | null>(null);
  const [artworkByGame, setArtworkByGame] = useState<Record<number, ArtKind[]>>({});
  const [artworkGame, setArtworkGame] = useState<Game | null>(null);
  const [hoverTile, setHoverTile] = useState<{ key: string; anchor: HTMLButtonElement; position: React.CSSProperties; } | null>(null);
  const [operationError, setOperationError] = useState("");
  const [artworkBusy, setArtworkBusy] = useState(false);
  const [confirmArtReset, setConfirmArtReset] = useState(false);
  const [confirmSteamUninstall, setConfirmSteamUninstall] = useState(false);
  const [removeGame, setRemoveGame] = useState<Game | null>(null);
  const [removingGame, setRemovingGame] = useState(false);
  const [removeGameError, setRemoveGameError] = useState("");
  const [sidebarOrder, setSidebarOrder] = useState<number[]>([]);
  const [sidebarOrdering, setSidebarOrdering] = useState(false);
  const [sidebarDrag, setSidebarDrag] = useState<{ source: number; target?: number; } | null>(null);
  const [shelves, setShelves] = useState<Shelf[]>([allGamesShelf]);
  const [shelfExpansion, setShelfExpansion] = useState<Record<number, boolean>>({});
  const [gridColumns, setGridColumns] = useState(1);
  const [draggedShelf, setDraggedShelf] = useState<number | null>(null);
  const [shelfDropTarget, setShelfDropTarget] = useState<number | null>(null);
  const [organizing, setOrganizing] = useState(false);
  const shelfControlPressed = useRef(false);
  const [addGameOpen, setAddGameOpen] = useState(false);
  const [standaloneName, setStandaloneName] = useState("");
  const [addingGame, setAddingGame] = useState(false);
  const [addGameError, setAddGameError] = useState("");
  const [customCovers, setCustomCovers] = useState<number[] | null>(null);
  const [coverVersions, setCoverVersions] = useState<Record<number, number>>({});
  const [coverError, setCoverError] = useState("");
  const [gameMenu, setGameMenu] = useState<GameMenu | null>(null);
  const [collectionMenu, setCollectionMenu] = useState<{ kind: "add" | "remove"; top: number; } | null>(null);
  const [categoryPopup, setCategoryPopup] = useState<{ item: Collection; x: number; y: number; } | null>(null);
  const [categoryAction, setCategoryAction] = useState<{ kind: "rename" | "delete"; item: Collection; name: string; } | null>(null);
  const categoryPopupPanel = useRef<HTMLDivElement>(null);
  const categoryDialog = useRef<HTMLDialogElement>(null);
  const menuPanel = useRef<HTMLDivElement>(null);
  const submenu = useRef<HTMLDivElement>(null);
  const categoryPicker = useRef<HTMLDetailsElement>(null);
  const filtersMenu = useRef<HTMLDetailsElement>(null);
  const addGameControl = useRef<HTMLDivElement>(null);
  const cancelShelfGesture = useRef<(() => void) | undefined>(undefined);
  const resultsPanel = useRef<HTMLDivElement>(null);
  const hoverPanel = useRef<HTMLDivElement>(null);
  const recentRail = useRef<HTMLUListElement>(null);
  const previousRunning = useRef(running);
  const pendingRecentStarts = useRef(new Set<number>());
  const libraryHome = useRef<HTMLButtonElement>(null);
  const detailHeading = useRef<HTMLHeadingElement>(null);
  const previousSelection = useRef<HTMLButtonElement | null>(null);
  const libraryHeading = useRef<HTMLHeadingElement>(null);
  const sorted = useMemo(() => (props.games ?? []).map(game => ({
    ...game, name: profiles[game.id]?.title || game.name,
  })).sort((left, right) => left.name.localeCompare(right.name, undefined, {
    sensitivity: "base", numeric: true,
  })), [props.games, profiles]);
  const search = query.trim().toLocaleLowerCase();
  const favouriteIds = useMemo(() => new Set(favourites), [favourites]);
  const inView = sorted.filter(game => options.status === "hidden" ? profiles[game.id]?.hidden : !profiles[game.id]?.hidden);
  const sideGames = inView.filter(game => !options.installed_only || game.installation || game.installing);
  const managedCollection = collections?.find(item => item.id === managedCollectionId);
  const sectionOrder = [...sidebarOrder];
  if (!sectionOrder.includes(-2) && sectionOrder.includes(0)) sectionOrder.splice(sectionOrder.indexOf(0) + 1, 0, -2);
  const sectionRanks = new Map(sectionOrder.map((id, index) => [id, index]));
  const reorderableSections = [
    { key: "favourites", orderId: -1, name: "Favourites", games: sideGames.filter(game => favouriteIds.has(game.id)), color: "", icon: "" },
    { key: "all", orderId: 0, name: "All games", games: sideGames, color: "", icon: "" },
    {
      key: "uninstalled", orderId: -2, name: "Uninstalled games",
      games: inView.filter(game => (game.owned || game.installing) && !game.installation), color: "", icon: ""
    },
    ...(collections ?? []).map(item => {
      const members = new Set(item.games);
      return {
        key: `collection-${item.id}`, orderId: item.id, name: item.name, color: item.color, icon: item.icon,
        games: sideGames.filter(game => members.has(game.id))
      };
    }),
  ].sort((left, right) => (sectionRanks.get(left.orderId) ?? Number.MAX_SAFE_INTEGER)
    - (sectionRanks.get(right.orderId) ?? Number.MAX_SAFE_INTEGER));
  const visibleShelves = shelves.flatMap<Collection & { sort: ShelfSort; }>(shelf => {
    if (shelf.collection_id === recentShelfId) {
      return shelf.enabled || organizing ? [{ id: recentShelfId, name: "Recent Games", games: [], color: "", icon: "", sort: shelf.sort_mode }] : [];
    }
    if (shelf.collection_id === 0) return [{ id: 0, name: "All games", games: [], color: "", icon: "", sort: shelf.sort_mode }];
    const item = collections?.find(collection => collection.id === shelf.collection_id);
    return item ? [{ ...item, sort: shelf.sort_mode }] : [];
  });
  const shelfIds = new Set(shelves.map(shelf => shelf.collection_id));
  const recentShelfEnabled = shelves.find(shelf => shelf.collection_id === recentShelfId)?.enabled ?? true;
  const day = 86400;
  const now = Math.floor(Date.now() / 1000);
  const collectionFilter = collections?.find(item => item.id === options.collection_filter);
  const collectionFilterIds = new Set(collectionFilter?.games);
  const filtered = inView.filter(game => {
    if (!game.name.toLocaleLowerCase().includes(search) || (options.source && game.source !== options.source)
      || (options.drive && gameDrive(game) !== options.drive)
      || (options.favourites_only && !favouriteIds.has(game.id))
      || (collectionFilter && !collectionFilterIds.has(game.id))
      || (options.status === "installed" && !game.installation)
      || (options.status === "missing" && game.installation)
      || (options.status === "running" && !running.has(game.id))) return false;
    const activity = summaries[game.id];
    switch (options.smart) {
      case "recent": return Boolean(activity && activity.last_seen >= now - 30 * day);
      case "forgotten": return Boolean(activity && activity.last_seen < now - 90 * day);
      case "large": return (game.size_bytes ?? 0) >= 40 * 1024 ** 3;
      case "quick": return Boolean(activity && activity.seconds / activity.sessions <= 30 * 60);
      case "unrecorded": return !activity;
      default: return true;
    }
  });
  const game = sorted.find(entry => entry.id === selected);
  const artworkGameId = artworkGame?.id;
  const artworkKinds = artworkGameId === undefined ? undefined : artworkByGame[artworkGameId];

  useEffect(() => {
    if (!props.desktop) return;
    let active = true;
    const ids = new Set([selected, artworkGameId]);
    for (const appId of ids) {
      if (appId == null) continue;
      void invoke<ArtKind[]>("game_art_types", { appId }).then(types => {
        if (active) setArtworkByGame(current => ({ ...current, [appId]: types }));
      }).catch(error => { if (active) setOperationError(String(error)); });
    }
    return () => { active = false; };
  }, [selected, artworkGameId, props.desktop]);

  useEffect(() => {
    const panel = resultsPanel.current;
    if (!panel) return;
    const measure = () => {
      const available = panel.clientWidth;
      // Cover grid columns use a 130px minimum, 12px gaps and 10px horizontal padding.
      setGridColumns(options.layout === "list" ? 1 : Math.max(1, Math.floor((available + 2) / (options.cover_size + 12))));
    };
    const observer = new ResizeObserver(measure);
    observer.observe(panel);
    measure();
    return () => observer.disconnect();
  }, [game?.id, options.cover_size, options.layout]);

  useEffect(() => {
    function closeOutside(event: PointerEvent) {
      for (const picker of [categoryPicker.current, filtersMenu.current]) {
        if (picker?.open && !picker.contains(event.target as Node)) picker.open = false;
      }
    }
    window.addEventListener("pointerdown", closeOutside);
    return () => window.removeEventListener("pointerdown", closeOutside);
  }, []);

  useEffect(() => {
    if (!addGameOpen) return;
    function dismiss(event: PointerEvent) {
      if (!addGameControl.current?.contains(event.target as Node)) closeAddGame();
    }
    function escape(event: KeyboardEvent) {
      if (event.key === "Escape") {
        closeAddGame();
        addGameControl.current?.querySelector("button")?.focus();
      }
    }
    window.addEventListener("pointerdown", dismiss);
    window.addEventListener("keydown", escape);
    return () => {
      window.removeEventListener("pointerdown", dismiss);
      window.removeEventListener("keydown", escape);
    };
  }, [addGameOpen]);

  useEffect(() => () => cancelShelfGesture.current?.(), []);

  useEffect(() => {
    if (!props.desktop) return;
    let active = true;
    void invoke<number[]>("steam_favourites").then(ids => {
      if (active) setFavourites(ids);
    }).catch(error => {
      if (active) setFavouriteError(String(error));
    });
    void invoke<Collection[]>("game_collections").then(items => {
      if (active) setCollections(items);
    }).catch(error => {
      if (active) setCollectionError(String(error));
    });
    void invoke<number[]>("custom_cover_ids").then(ids => {
      if (active) setCustomCovers(ids);
    }).catch(error => {
      if (active) setCoverError(String(error));
    });
    void invoke<Shelf[]>("library_shelves").then(saved => {
      if (active) setShelves(saved);
    }).catch(error => {
      if (active) setCollectionError(String(error));
    });
    void invoke<number[]>("sidebar_order").then(saved => {
      if (active) setSidebarOrder(saved);
    }).catch(error => {
      if (active) setCollectionError(String(error));
    });
    return () => { active = false; };
  }, [props.desktop]);

  useEffect(() => {
    if (selected !== null && detailHeading.current) detailHeading.current.focus({ preventScroll: true });
  }, [selected]);

  useEffect(() => {
    if (!gameMenu) return;
    const panel = menuPanel.current;
    const lockScroll = !gameMenu.settings;
    if (lockScroll) {
      const results = resultsPanel.current;
      const rail = recentRail.current;
      results?.scrollTo({ top: results.scrollTop, behavior: "instant" });
      rail?.scrollTo({ left: rail.scrollLeft, behavior: "instant" });
    }
    if (panel) panel.style.top = Math.max(8, Math.min(gameMenu.y, window.innerHeight - panel.offsetHeight - 8)) + "px";
    panel?.querySelector<HTMLButtonElement>("button:not(:disabled)")?.focus({ preventScroll: true });
    function dismiss(event: PointerEvent) {
      if (event.target !== gameMenu?.anchor && !menuPanel.current?.contains(event.target as Node)) {
        setGameMenu(null);
        setHoverTile(current => current?.anchor === gameMenu?.anchor ? null : current);
      }
    }
    function escape(event: KeyboardEvent) {
      if (event.key !== "Escape") {
        if (lockScroll && !panel?.contains(event.target as Node) &&
          ["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight", "PageUp", "PageDown", "Home", "End", " "].includes(event.key)) {
          event.preventDefault();
        }
        return;
      }
      event.preventDefault();
      setGameMenu(null);
      gameMenu?.anchor.focus({ preventScroll: true });
    }
    function closeOnResize() {
      setGameMenu(null);
    }
    function closeOnScroll(event: Event) {
      if (!lockScroll && !panel?.contains(event.target as Node)) setGameMenu(null);
    }
    function blockBackgroundScroll(event: Event) {
      if (!panel?.contains(event.target as Node)) {
        event.preventDefault();
        event.stopPropagation();
      }
    }
    if (lockScroll) {
      window.addEventListener("wheel", blockBackgroundScroll, { capture: true, passive: false });
      window.addEventListener("touchmove", blockBackgroundScroll, { capture: true, passive: false });
    }
    window.addEventListener("scroll", closeOnScroll, true);
    window.addEventListener("pointerdown", dismiss);
    window.addEventListener("keydown", escape);
    window.addEventListener("resize", closeOnResize);
    return () => {
      window.removeEventListener("pointerdown", dismiss);
      window.removeEventListener("keydown", escape);
      window.removeEventListener("resize", closeOnResize);
      window.removeEventListener("scroll", closeOnScroll, true);
      window.removeEventListener("wheel", blockBackgroundScroll, true);
      window.removeEventListener("touchmove", blockBackgroundScroll, true);
    };
  }, [gameMenu]);

  useEffect(() => {
    if (gameMenu && !gameMenu.anchor.isConnected && !collectionMenu) setGameMenu(null);
  });

  useEffect(() => {
    if (!categoryPopup) return;
    categoryPopupPanel.current?.querySelector("button")?.focus({ preventScroll: true });
    function dismiss(event: PointerEvent) {
      if (!categoryPopupPanel.current?.contains(event.target as Node)) setCategoryPopup(null);
    }
    function escape(event: KeyboardEvent) {
      if (event.key === "Escape") setCategoryPopup(null);
    }
    const close = () => setCategoryPopup(null);
    window.addEventListener("pointerdown", dismiss);
    window.addEventListener("keydown", escape);
    window.addEventListener("resize", close);
    return () => {
      window.removeEventListener("pointerdown", dismiss);
      window.removeEventListener("keydown", escape);
      window.removeEventListener("resize", close);
    };
  }, [categoryPopup]);

  useEffect(() => {
    if (categoryAction && !categoryDialog.current?.open) categoryDialog.current?.showModal();
  }, [categoryAction]);

  function showCategoryMenu(event: MouseEvent<HTMLElement>, id: number) {
    const item = collections?.find(collection => collection.id === id);
    if (!item) return;
    event.preventDefault();
    event.stopPropagation();
    setGameMenu(null);
    setCollectionMenu(null);
    const rect = event.currentTarget.getBoundingClientRect();
    setCategoryPopup({
      item,
      x: Math.max(8, Math.min(event.clientX || rect.left, window.innerWidth - 246)),
      y: Math.max(8, Math.min(event.clientY || rect.bottom, window.innerHeight - 100)),
    });
  }

  function editCategory(kind: "rename" | "delete") {
    if (!categoryPopup) return;
    setCollectionError("");
    setCategoryAction({ kind, item: categoryPopup.item, name: categoryPopup.item.name });
    setCategoryPopup(null);
  }

  function showGameMenu(event: MouseEvent<HTMLButtonElement>, game: Game, settings = false, tileAnchor?: HTMLButtonElement) {
    event.preventDefault();
    if (settings && gameMenu?.settings) { setGameMenu(null); return; }
    setCategoryPopup(null);
    const anchor = tileAnchor ?? event.currentTarget.closest("li")?.querySelector<HTMLButtonElement>(".game-tile") ?? event.currentTarget;
    const rect = event.currentTarget.getBoundingClientRect();
    const x = settings ? rect.right - 238 : event.clientX || rect.left;
    const y = settings ? rect.bottom + 5 : event.clientY || rect.top;
    setCollectionMenu(null);
    setGameMenu({ game, anchor, settings, x: Math.max(8, Math.min(x, window.innerWidth - 246)), y });
  }

  function openSubmenu(event: MouseEvent<HTMLButtonElement>, kind: "add" | "remove") {
    setCollectionMenu({ kind, top: event.currentTarget.getBoundingClientRect().top });
    if (event.type === "click" && event.detail === 0) {
      requestAnimationFrame(() => submenu.current?.querySelector<HTMLElement>("input, button")?.focus());
    }
  }

  function closeDetails() {
    setSelected(null);
    requestAnimationFrame(() => {
      const previous = previousSelection.current;
      if (previous?.isConnected) previous.focus();
      else libraryHeading.current?.focus();
    });
  }

  async function toggleFavourite(appId: number) {
    const enabled = !favouriteIds.has(appId);
    setSavingFavourite(true);
    setFavouriteError("");
    try {
      await invoke("set_steam_favourite", { appId, enabled });
      setFavourites(current => enabled
        ? [...new Set([...(current ?? []), appId])]
        : (current ?? []).filter(id => id !== appId));
    } catch (error) {
      setFavouriteError(String(error));
    } finally {
      setSavingFavourite(false);
    }
  }

  useEffect(() => {
    if (collectionEditor !== "create" || collectionBusy) return;
    function cancel() { setCollectionEditor(null); setCollectionName(""); }
    function outside(event: PointerEvent) {
      if (event.target instanceof Element && !event.target.closest(".library-create-collection, .collection-create")) cancel();
    }
    function escape(event: KeyboardEvent) { if (event.key === "Escape") cancel(); }
    document.addEventListener("pointerdown", outside, true);
    document.addEventListener("keydown", escape);
    return () => {
      document.removeEventListener("pointerdown", outside, true);
      document.removeEventListener("keydown", escape);
    };
  }, [collectionEditor, collectionBusy]);

  async function updateCollection(change: CollectionChange) {
    setCollectionBusy(true);
    setCollectionError("");
    try {
      setCollections(await invoke<Collection[]>("change_collection", { change }));
      if (change.kind === "delete") {
        setConfirmDelete(false);
        setManagedCollectionId(null);
        if (change.id === options.collection_filter) changeOptions({ collection_filter: 0 });
      }
      if (["shelf", "shelf_sort", "shelf_move", "recent_shelf", "delete"].includes(change.kind)) {
        setShelves(await invoke<Shelf[]>("library_shelves"));
      }
      if (change.kind === "create" || change.kind === "rename" || change.kind === "delete") {
        setCollectionName("");
        setCollectionEditor(null);
        setManagedCollectionId(null);
      }
      return true;
    } catch (error) {
      setCollectionError(String(error));
      return false;
    } finally {
      setCollectionBusy(false);
    }
  }

  async function addStandalone() {
    setAddingGame(true);
    setAddGameError("");
    try {
      if (await invoke<boolean>("add_standalone_game", { name: standaloneName })) {
        closeAddGame();
        props.onRefresh();
      }
    } catch (error) {
      setAddGameError(String(error));
    } finally {
      setAddingGame(false);
    }
  }

  function closeAddGame() {
    setAddGameOpen(false);
    setStandaloneName("");
    setAddGameError("");
  }

  function startShelfGesture(event: ReactPointerEvent<HTMLButtonElement>, id: number) {
    if (event.button !== 0 || collectionBusy) return;
    cancelShelfGesture.current?.();
    const { pointerId, clientX: startX, clientY: startY } = event;
    let started = false;

    function shelfUnderPointer(pointer: PointerEvent) {
      const row = document.elementFromPoint(pointer.clientX, pointer.clientY)?.closest<HTMLElement>("[data-shelf-id]");
      return row ? Number(row.dataset.shelfId) : null;
    }

    function move(pointer: PointerEvent) {
      if (pointer.pointerId !== pointerId) return;
      if (!started && Math.hypot(pointer.clientX - startX, pointer.clientY - startY) >= 5) {
        started = true;
        setGameMenu(null);
        setOrganizing(true);
        setDraggedShelf(id);
      }
      if (started) {
        pointer.preventDefault();
        setShelfDropTarget(shelfUnderPointer(pointer));
      }
    }

    function finish(pointer: PointerEvent) {
      if (pointer.pointerId !== pointerId) return;
      if (started && pointer.type === "pointerup") {
        const target = shelfUnderPointer(pointer);
        if (target !== null && target !== id) void updateCollection({ kind: "shelf_move", id, target });
      }
      cleanup();
      setDraggedShelf(null);
      setShelfDropTarget(null);
    }

    function cleanup() {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", finish);
      window.removeEventListener("pointercancel", finish);
      cancelShelfGesture.current = undefined;
    }

    cancelShelfGesture.current = cleanup;
    window.addEventListener("pointermove", move, { passive: false });
    window.addEventListener("pointerup", finish);
    window.addEventListener("pointercancel", finish);
  }

  useEffect(() => {
    const request = props.requestedGame;
    if (!request) return;
    const item = props.games?.find(game => game.id === request.id);
    if (item) {
      openGame(item);
      props.onRequestedGameOpened?.();
    }
  }, [props.requestedGame, props.games, props.onRequestedGameOpened]);

  function openGame(item: Game, mode: typeof detailMode = "overview") {
    setGameMenu(null);
    setSelected(item.id);
    setDetailMode(mode);
    setConfirmArtReset(false);
    setConfirmSteamUninstall(false);
    setOrganizing(false);
  }

  function closeArtwork() {
    if (artworkBusy) return;
    setArtworkGame(null);
    setConfirmArtReset(false);
  }

  async function removeManualGame(item: Game) {
    setRemovingGame(true);
    setRemoveGameError("");
    try {
      await invoke("remove_standalone_game", { appId: item.id });
      if (selected === item.id) closeDetails();
      setSelection(current => current.filter(id => id !== item.id));
      setHoverTile(null);
      setRemoveGame(null);
      props.onRefresh();
    } catch (error) {
      setRemoveGameError(String(error));
    } finally {
      setRemovingGame(false);
    }
  }

  async function artworkPack(item: Game, action: "import_game_art" | "export_game_art" | "reset_game_art") {
    setOperationError("");
    setArtworkBusy(true);
    try {
      const changed = await invoke<boolean | null>(action, { appId: item.id });
      if (action === "reset_game_art" || (action === "import_game_art" && changed)) {
        const [ids, kinds] = await Promise.all([
          invoke<number[]>("custom_cover_ids"), invoke<ArtKind[]>("game_art_types", { appId: item.id }),
        ]);
        setCustomCovers(ids);
        setArtworkByGame(current => ({ ...current, [item.id]: kinds }));
        setCoverVersions(current => ({ ...current, [item.id]: (current[item.id] ?? 0) + 1 }));
        setConfirmArtReset(false);
      }
    } catch (error) {
      setOperationError(String(error));
    } finally {
      setArtworkBusy(false);
    }
  }

  async function uninstallThroughSteam(appId: number) {
    setConfirmSteamUninstall(false);
    setOperationError("");
    try { await invoke("open_steam_uninstall", { appId }); }
    catch (error) { setOperationError(String(error)); }
  }

  function activateGame(event: MouseEvent<HTMLButtonElement>, item: Game, items: Game[]) {
    if (event.shiftKey || event.ctrlKey || event.metaKey) {
      const start = items.findIndex(game => game.id === selectionAnchor.current);
      const end = items.findIndex(game => game.id === item.id);
      if (event.shiftKey && start >= 0) {
        setSelection(items.slice(Math.min(start, end), Math.max(start, end) + 1).map(game => game.id));
      } else {
        setSelection(current => current.includes(item.id) ? current.filter(id => id !== item.id) : [...current, item.id]);
        selectionAnchor.current = item.id;
      }
      return;
    }
    setSelection([]);
    selectionAnchor.current = item.id;
    previousSelection.current = event.currentTarget;
    openGame(item);
  }

  async function changeMemberships(collection: number, games: number[], enabled: boolean) {
    setCollectionBusy(true);
    setCollectionError("");
    try {
      setCollections(await invoke<Collection[]>("edit_memberships", { collection, games, enabled }));
    } catch (error) {
      setCollectionError(String(error));
    } finally {
      setCollectionBusy(false);
    }
  }

  async function openFolder(item: Game) {
    setOperationError("");
    try { await invoke("open_game_folder", { appId: item.id }); }
    catch (error) { setOperationError(String(error)); }
  }

  function status(item: Game) {
    if (item.installing) return "Installing";
    if (running.has(item.id)) return "Running";
    if (!item.installation) return item.owned ? "Not installed" : "Missing";
    return item.available ? "Installed" : "Launcher unavailable";
  }

  function closeRecentPreview() {
    setHoverTile(null);
  }

  useEffect(() => {
    window.addEventListener("resize", closeRecentPreview);
    return () => window.removeEventListener("resize", closeRecentPreview);
  }, []);

  useEffect(() => {
    const hover = hoverPanel.current;
    const library = resultsPanel.current;
    if (!hover || !library) return;
    let destination: number | undefined;
    function scrollLibrary(event: WheelEvent) {
      if (!library || event.ctrlKey || event.deltaY === 0 || Math.abs(event.deltaX) > Math.abs(event.deltaY)) return;
      event.preventDefault();
      const unit = event.deltaMode === WheelEvent.DOM_DELTA_LINE ? 16
        : event.deltaMode === WheelEvent.DOM_DELTA_PAGE ? library.clientHeight : 1;
      const smooth = document.documentElement.dataset.motion !== "false" && !window.matchMedia("(prefers-reduced-motion: reduce)").matches;
      destination = Math.max(0, Math.min(library.scrollHeight - library.clientHeight, (destination ?? library.scrollTop) + event.deltaY * unit));
      library.scrollTo({ top: destination, behavior: smooth ? "smooth" : "instant" });
    }
    hover.addEventListener("wheel", scrollLibrary, { passive: false });
    return () => hover.removeEventListener("wheel", scrollLibrary);
  }, [hoverTile]);

  function scrollRecent(direction: -1 | 1) {
    const rail = recentRail.current;
    rail?.scrollBy({ left: direction * rail.clientWidth, behavior: window.matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth" });
  }

  function gameGrid(items: Game[], group: string, recent = false) {
    const list = !recent && options.layout === "list";
    return <ul className={recent ? "game-grid recent-games-rail" : list ? "game-grid game-grid-list" : "game-grid"}
      ref={recent ? recentRail : undefined}
      onScroll={recent ? closeRecentPreview : undefined}
      style={recent ? undefined : { gridTemplateColumns: list ? "1fr" : `repeat(auto-fill, minmax(min(100%, ${options.cover_size}px), 1fr))` }}>
      {items.map((item, index) => {
        const hoverKey = `${group}-${item.id}`;
        const hovered = props.expandedHover && hoverKey === hoverTile?.key;
        const summary = summaries[item.id];
        let dateLabel = "";
        if (recent && summary) {
          const date = new Date(summary.last_seen * 1000);
          const previous = items[index - 1];
          if (!previous || new Date(summaries[previous.id].last_seen * 1000).toDateString() !== date.toDateString()) {
            const today = new Date();
            const yesterday = new Date();
            yesterday.setDate(today.getDate() - 1);
            dateLabel = date.toDateString() === today.toDateString() ? "Today"
              : date.toDateString() === yesterday.toDateString() ? "Yesterday"
                : date.toLocaleDateString(undefined, { month: "short", day: "numeric" });
          }
        }
        function enterTile(tile: HTMLLIElement) {
          if (!props.expandedHover) return;
          const anchor = tile.querySelector<HTMLButtonElement>(".game-tile");
          if (!anchor) return;
          const bounds = anchor.getBoundingClientRect();
          const rail = recent ? tile.parentElement?.getBoundingClientRect() : undefined;
          if (rail && (bounds.left < rail.left - 0.5 || bounds.right > rail.right + 0.5)) return;
          const leftEdge = Math.max(4, rail?.left ?? 4);
          const rightEdge = Math.min(document.documentElement.clientWidth - 4, rail?.right ?? Infinity);
          const width = Math.min(bounds.width, Math.max(0, rightEdge - leftEdge));
          if (width === 0) return;
          setHoverTile({
            key: hoverKey,
            anchor,
            position: {
              position: "fixed", left: Math.max(leftEdge, Math.min(bounds.left, rightEdge - width)), right: "auto",
              top: bounds.bottom - 2,
              width, maxHeight: Math.max(36, window.innerHeight - bounds.bottom - 4),
            },
          });
        }
        return <li key={item.id} className={hovered ? "tile-preview" : undefined}
          onPointerEnter={event => { if (event.pointerType !== "touch") enterTile(event.currentTarget); }}
          onPointerMove={event => { if (!hovered && event.pointerType !== "touch") enterTile(event.currentTarget); }}
          onFocus={event => { if (!event.currentTarget.contains(event.relatedTarget)) enterTile(event.currentTarget); }}
          onPointerLeave={event => {
            if (!event.currentTarget.contains(document.activeElement)
              && !(hovered && gameMenu?.anchor === hoverTile.anchor
                && event.relatedTarget instanceof Node && menuPanel.current?.contains(event.relatedTarget))) {
              setHoverTile(current => current?.key === hoverKey ? null : current);
            }
          }}
          onBlur={event => {
            if (!event.currentTarget.contains(event.relatedTarget)
              && !menuPanel.current?.contains(event.relatedTarget)
              && !(event.relatedTarget instanceof Element && event.relatedTarget.closest(".tile-hover-info"))) {
              setHoverTile(current => current?.key === hoverKey ? null : current);
            }
          }}>
          {recent && <span className="recent-games-date">{dateLabel}</span>}
          <button type="button" className="game-tile" aria-pressed={selection.includes(item.id)}
            draggable={props.desktop} onDragStart={event => {
              event.dataTransfer.effectAllowed = "copy";
              event.dataTransfer.setData("text/plain", String(item.id));
              setDraggedGames(selection.includes(item.id) ? selection : [item.id]);
            }} onDragEnd={() => { setDraggedGames(null); setCategoryDrop(null); }}
            onContextMenu={event => showGameMenu(event, item)} onClick={event => activateGame(event, item, items)}>
            <Cover key={coverVersions[item.id] ?? 0} game={item} desktop={props.desktop} thumbnail={list} />
            {hovered && !list && props.desktop && <CustomArt id={item.id} kind="hover" className="tile-hover-art" />}
            <span className="tile-title">{item.name}</span>
            {item.installation && modStates[item.id] && <small style={{display:"block",color:"var(--nyx-accent-text)",padding:"0 6px"}}>{modStates[item.id]}</small>}
            <span className="tile-status">
              <span className={status(item) === "Installed" || running.has(item.id) ? "game-status running" : "game-status"}>
                ● {status(item)}
              </span>
              {summary && <span className="tile-playtime" aria-label={"Recorded playtime: " + formatPlaytime(summary.seconds)}
                title={formatPlaytime(summary.seconds)}>{formatPlaytime(summary.seconds)}</span>}
              {favouriteIds.has(item.id) && <span className="tile-favourite" aria-label="Favourite">★</span>}
            </span>
          </button>
          {hovered && createPortal(<div ref={hoverPanel} className="tile-hover-info"
            style={hoverTile.position} onScroll={event => event.stopPropagation()}>
            <div className="tile-hover-scroll"><HoverGameStats item={item} summary={summary} desktop={props.desktop} /></div>
            <div className="tile-hover-actions">
              {running.has(item.id)
                ? <button type="button" className="primary-action" disabled={props.stopping} onClick={() => props.onStop(item)}>Stop Game</button>
                : item.installing ? <button type="button" className="primary-action" disabled>Installing…</button>
                  : !item.installation && (item.owned || item.source === "Steam")
                    ? <button type="button" className="primary-action" onClick={() => props.onInstall(item)}>Install</button>
                    : <button type="button" className="primary-action" disabled={!item.available || props.launching !== null}
                      onClick={() => props.onPlay(item.id)} aria-label={props.launching === item.id ? "Launching" : "Play"}>
                      {props.launching === item.id ? "…" : "▷ Play"}</button>}
              <button type="button" className="tile-more" aria-label={"Actions for " + item.name}
                onClick={event => showGameMenu(event, item, false, hoverTile.anchor)}>⋯</button>
            </div>
          </div>, document.body)}
        </li>;
      })}
    </ul>;
  }

  function toggleLibraryHome() {
    setListVisible(current => !current);
    requestAnimationFrame(() => libraryHome.current?.focus({ preventScroll: true }));
  }

  function sidebarWidth(value: number, divider: HTMLElement) {
    const width = divider.closest<HTMLElement>(".library-layout")?.clientWidth ?? 620;
    return Math.round(Math.max(150, Math.min(400, width - 220, value)));
  }

  async function moveSidebarSection(source: number, target: number) {
    if (source === target || sidebarOrdering) return;
    const order = reorderableSections.map(section => section.orderId);
    const from = order.indexOf(source);
    const to = order.indexOf(target);
    if (from < 0 || to < 0) return;
    order.splice(from, 1);
    order.splice(to, 0, source);
    const previous = sidebarOrder;
    setSidebarOrdering(true);
    setSidebarOrder(order);
    setCollectionError("");
    try {
      await invoke("save_sidebar_order", { order });
    } catch (error) {
      setSidebarOrder(previous);
      setCollectionError(String(error));
    } finally {
      setSidebarOrdering(false);
    }
  }

  function sortPicker(shelf: { id: number; name: string; sort: ShelfSort; }) {
    return <label className="organizer-sort">Sort by
      <select aria-label={`Sort ${shelf.name}`} value={shelf.id === 0 && options.recent_order ? "recent" : shelf.sort} disabled={collectionBusy}
        onChange={event => {
          const sort = event.target.value;
          if (shelf.id === 0) changeOptions({ recent_order: sort === "recent" });
          if (sort !== "recent") void updateCollection({ kind: "shelf_sort", id: shelf.id, sort: sort as ShelfSort });
        }}>
        {shelf.id === 0 && <option value="recent">Recently played</option>}
        <option value="az">Title A–Z</option>
        <option value="za">Title Z–A</option>
        <option value="playtime">Playtime</option>
        {shelf.id !== 0 && <option value="recently_added">Recently added</option>}
      </select>
    </label>;
  }

  function coverChanged(appId: number, custom: boolean) {
    setCustomCovers(current => custom
      ? [...new Set([...(current ?? []), appId])]
      : (current ?? []).filter(id => id !== appId));
    setCoverVersions(current => ({ ...current, [appId]: (current[appId] ?? 0) + 1 }));
  }

  const recentGames = filtered.filter(item => summaries[item.id])
    .sort((left, right) => summaries[right.id].last_seen - summaries[left.id].last_seen).slice(0, 16);
  const firstRecentGame = recentGames[0]?.id;

  useEffect(() => {
    const pending = pendingRecentStarts.current;
    for (const id of pending) {
      if (!running.has(id)) pending.delete(id);
    }
    for (const id of running) {
      if (!previousRunning.current.has(id)) pending.add(id);
    }
    previousRunning.current = running;

    if ((!gameMenu || gameMenu.settings) && firstRecentGame !== undefined && pending.delete(firstRecentGame)) {
      recentRail.current?.scrollTo({ left: 0, behavior: "instant" });
    }
  }, [firstRecentGame, running, gameMenu]);

  const menuGames = gameMenu
    ? !gameMenu.settings && selection.includes(gameMenu.game.id) ? selection : [gameMenu.game.id]
    : [];
  const menuCollections = (collections ?? []).filter(item =>
    collectionMenu?.kind !== "remove" || menuGames.some(id => item.games.includes(id)));

  return <div className="library">
    <div className="library-toolbar">
      <h1>Games</h1>
      <details className="library-filter-dropdown" ref={filtersMenu} onKeyDown={event => {
        if (event.key !== "Escape" || !event.currentTarget.open) return;
        event.preventDefault();
        event.currentTarget.open = false;
        event.currentTarget.querySelector("summary")?.focus();
      }}>
        <summary className="library-toolbar-action">Filters and view <span className="category-picker-arrow" aria-hidden="true">›</span></summary>
        <div className="library-filter-panel">
          <h2>Library filters</h2>
          <div className="library-filter-groups">
            <fieldset>
              <legend>Play state</legend>
              {([
                ["visible", "All visible games"], ["installed", "Installed locally"],
                ["missing", "Missing installation"], ["running", "Running"], ["hidden", "Hidden"],
              ] as const).map(([value, label]) => <label key={value}>
                <input type="radio" name="library-status" checked={options.status === value}
                  onChange={() => changeOptions({ status: value })} />{label}
              </label>)}
              <label><input type="checkbox" checked={options.favourites_only}
                onChange={event => changeOptions({ favourites_only: event.target.checked })} />Favourites only</label>
            </fieldset>
            <fieldset>
              <legend>Library</legend>
              <label>Platform<select value={options.source} onChange={event => changeOptions({ source: event.target.value })}>
                <option value="">All platforms</option>{[...new Set(sorted.map(game => game.source))].sort().map(source =>
                  <option key={source}>{source}</option>)}
              </select></label>
              <label>Drive<select value={options.drive} onChange={event => changeOptions({ drive: event.target.value })}>
                <option value="">All drives</option>{[...new Set(sorted.map(gameDrive).filter(Boolean))].sort().map(drive =>
                  <option key={drive}>{drive}</option>)}
              </select></label>
              <label>Collection<select value={collectionFilter?.id ?? 0}
                onChange={event => changeOptions({ collection_filter: Number(event.target.value) })}>
                <option value={0}>All collections</option>{collections?.map(item => <option value={item.id} key={item.id}>{item.name}</option>)}
              </select></label>
            </fieldset>
            <fieldset>
              <legend>View and activity</legend>
              <label>Layout<select value={options.layout} onChange={event => changeOptions({ layout: event.target.value as LibraryOptions["layout"] })}>
                <option value="grid">Cover grid</option><option value="list">List</option>
              </select></label>
              {options.layout === "grid" && <label>Cover size
                <input type="range" min="105" max="210" value={options.cover_size}
                  onChange={event => changeOptions({ cover_size: Number(event.target.value) })} /></label>}
              <label>Smart view<select value={options.smart} onChange={event => changeOptions({ smart: event.target.value as LibraryOptions["smart"] })}>
                <option value="">All activity</option><option value="recent">Played in the last 30 days</option>
                <option value="forgotten">Last recorded over 90 days ago</option><option value="large">40 GiB or larger</option>
                <option value="quick">Short recorded sessions</option><option value="unrecorded">No recorded playtime</option>
              </select></label>
              <label className="filter-check"><input type="checkbox" checked={options.tracking}
                onChange={event => changeOptions({ tracking: event.target.checked })} />Track detected playtime</label>
            </fieldset>
          </div>
          <div className="library-filter-actions">
            <button type="button" onClick={() => {
              setQuery("");
              changeOptions({ source: "", drive: "", genre: "", status: "visible", smart: "", collection_filter: 0, favourites_only: false });
            }}>Reset filters</button>
            <button type="button" onClick={() => {
              if (filtersMenu.current) filtersMenu.current.open = false;
              filtersMenu.current?.querySelector("summary")?.focus();
            }}>Done</button>
          </div>
        </div>
      </details>
      <details ref={categoryPicker} className="add-category-picker" onKeyDown={event => {
        const picker = event.currentTarget;
        if (event.key === "Escape" && picker.open) {
          event.preventDefault();
          picker.open = false;
          picker.querySelector("summary")?.focus();
        }
      }}>
        <summary>Add category <span className="category-picker-arrow" aria-hidden="true">›</span></summary>
        <div className="category-picker-options">
          {!recentShelfEnabled && <button type="button" disabled={collectionBusy} onClick={() => {
            if (categoryPicker.current) categoryPicker.current.open = false;
            void updateCollection({ kind: "recent_shelf", enabled: true });
          }}>Recent Games</button>}
          {collections?.filter(item => !shelfIds.has(item.id)).map(item =>
            <button type="button" key={item.id} disabled={collectionBusy} onClick={() => {
              if (categoryPicker.current) categoryPicker.current.open = false;
              void updateCollection({ kind: "shelf", id: item.id, enabled: true });
            }}>{item.name}</button>)}
          {recentShelfEnabled && collections?.every(item => shelfIds.has(item.id)) && <p>
            {collections.length ? "All categories are on the Games view." : "Create a category in the left panel first."}
          </p>}
        </div>
      </details>
      <button className="library-toolbar-action" type="button" disabled={!props.desktop} onClick={() => props.onInstall()}>Install games</button>
      <button className="library-toolbar-action" type="button" disabled={!props.desktop || props.loading} onClick={props.onRefresh}>Rescan</button>
      <div className="add-game-control" ref={addGameControl}>
        <button className="library-toolbar-action" type="button" disabled={!props.desktop} aria-expanded={addGameOpen}
          onClick={() => addGameOpen ? closeAddGame() : setAddGameOpen(true)}>Add game</button>
        {addGameOpen && <form className="library-inline-form" onSubmit={event => {
          event.preventDefault();
          if (standaloneName.trim() && !addingGame) void addStandalone();
        }}>
          <input aria-label="Standalone game name" placeholder="Game name" maxLength={100} autoFocus
            disabled={addingGame} value={standaloneName} onChange={event => setStandaloneName(event.target.value)} />
          <button disabled={addingGame || !standaloneName.trim()}>Choose executable…</button>
          {addGameError && <p role="status">{addGameError}</p>}
        </form>}
      </div>
    </div>
    {selection.length > 0 && <div className="library-selection">
      <span>{selection.length} selected</span>
      <button type="button" onClick={() => setSelection([])}>Clear selection</button>
    </div>}
    {props.loading && !props.games && <p role="status">Detecting installed games…</p>}
    {props.error && <p role="status">{props.error}</p>}
    {props.warnings.length > 0 && <p role="status">{props.warnings.join(" · ")}</p>}
    {favouriteError && <p role="status">Could not access favourites. {favouriteError}</p>}
    {collectionError && <p role="status">Collections: {collectionError}</p>}
    {coverError && <p role="status">Custom covers: {coverError}</p>}
    {(toolsError || operationError) && <p role="status">{operationError || toolsError}</p>}
    <div className={listVisible ? "library-layout with-list" : "library-layout"}
      style={{ "--library-list-width": `${previewWidth ?? options.sidebar_width}px` } as React.CSSProperties}>
      <div className="library-sidebar-frame">
        {listVisible && <div className="library-divider" role="separator" aria-label="Resize Library home"
          aria-orientation="vertical" aria-valuemin={150} aria-valuemax={400}
          aria-valuenow={previewWidth ?? options.sidebar_width} tabIndex={0}
          onPointerDown={event => {
            if (event.button !== 0) return;
            event.preventDefault();
            const start = event.currentTarget.parentElement?.clientWidth ?? options.sidebar_width;
            sidebarResize.current = { x: event.clientX, start, next: start };
            event.currentTarget.setPointerCapture(event.pointerId);
          }}
          onPointerMove={event => {
            const drag = sidebarResize.current;
            if (!drag) return;
            drag.next = sidebarWidth(drag.start + event.clientX - drag.x, event.currentTarget);
            setPreviewWidth(drag.next);
          }}
          onPointerUp={() => {
            if (!sidebarResize.current) return;
            changeOptions({ sidebar_width: sidebarResize.current.next });
            sidebarResize.current = null;
            setPreviewWidth(null);
          }}
          onPointerCancel={() => { sidebarResize.current = null; setPreviewWidth(null); }}
          onKeyDown={event => {
            if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
            event.preventDefault();
            const start = event.currentTarget.parentElement?.clientWidth ?? options.sidebar_width;
            changeOptions({ sidebar_width: sidebarWidth(start + (event.key === "ArrowLeft" ? -10 : 10), event.currentTarget) });
          }} />}
        {!listVisible && <button ref={libraryHome} className="library-home collapsed-home" type="button" aria-expanded={false}
          aria-controls="steam-list" aria-label="Expand Library home" title="Expand Library home"
          onClick={toggleLibraryHome}><HomeIcon /></button>}
        <div className="library-sidebar" id="steam-list" hidden={!listVisible}>
          <div className="library-home-header">
            <button ref={listVisible ? libraryHome : undefined} className="library-home" type="button" aria-expanded={true}
              aria-controls="steam-list" aria-label="Collapse Library home" title="Collapse game list"
              onClick={toggleLibraryHome}><HomeIcon /> Library home</button>
            <button className="collection-create" type="button" aria-label="Create collection" title="Create collection"
              aria-expanded={collectionEditor === "create"} disabled={!collections || collectionBusy} onClick={() => {
                setCollectionName("");
                setConfirmDelete(false);
                setCollectionEditor(collectionEditor === "create" ? null : "create");
              }}>+</button>
          </div>
          <input className="library-sidebar-search" type="search" aria-label="Search game library" placeholder="Find game…"
            value={query} onChange={event => {
              setQuery(event.target.value);
              setSelected(null);
            }} />
          <div className="compact-list-options">
            <label><input type="checkbox" checked={options.installed_only}
              onChange={event => changeOptions({ installed_only: event.target.checked })} /> Installed only</label>
          </div>
          <div className="library-sidebar-scroll">
            {collectionEditor === "create" && <form className="category-editor library-create-collection" onSubmit={event => {
              event.preventDefault();
              if (collectionName.trim() && !collectionBusy) void updateCollection({ kind: "create", name: collectionName });
            }}>
              <input aria-label="New collection name" placeholder="Collection name" maxLength={60}
                autoFocus value={collectionName} disabled={collectionBusy}
                onChange={event => setCollectionName(event.target.value)} />
              <button disabled={collectionBusy || !collectionName.trim()}>Create</button>
            </form>}
            {reorderableSections.map((section, index) => {
              const matches = section.games.filter(item => item.name.toLocaleLowerCase().includes(search));
              const expanded = options.expanded[section.key] ?? Boolean(search && matches.length);
              const groupId = `compact-${section.key}`;
              const source = sidebarDrag?.source === section.orderId;
              const target = sidebarDrag?.target === section.orderId;
              const movingDown = target && reorderableSections.findIndex(item => item.orderId === sidebarDrag?.source) < index;
              return <div className="compact-category" key={section.key}>
                <div className={`compact-category-header${source ? " category-dragging" : ""}${target ? movingDown ? " category-drop-after" : " category-drop-before" : ""}${categoryDrop === section.orderId ? " category-game-drop" : ""}`}
                  onContextMenu={event => showCategoryMenu(event, section.orderId)}
                  draggable={props.desktop && !sidebarOrdering}
                  onDragStart={event => {
                    event.dataTransfer.effectAllowed = "move";
                    event.dataTransfer.setData("text/plain", String(section.orderId));
                    setSidebarDrag({ source: section.orderId });
                  }}
                  onDragEnd={() => setSidebarDrag(null)}
                  onDragOver={event => {
                    if (draggedGames && section.orderId > 0 && !collectionBusy) {
                      event.preventDefault();
                      event.dataTransfer.dropEffect = "copy";
                      if (categoryDrop !== section.orderId) setCategoryDrop(section.orderId);
                      return;
                    }
                    if (!sidebarDrag || source) return;
                    event.preventDefault();
                    event.dataTransfer.dropEffect = "move";
                    if (!target) setSidebarDrag({ source: sidebarDrag.source, target: section.orderId });
                  }}
                  onDrop={event => {
                    if (draggedGames && section.orderId > 0 && !collectionBusy) {
                      event.preventDefault();
                      void changeMemberships(section.orderId, draggedGames, true);
                      setDraggedGames(null);
                      setCategoryDrop(null);
                      return;
                    }
                    if (!sidebarDrag) return;
                    event.preventDefault();
                    void moveSidebarSection(sidebarDrag.source, section.orderId);
                    setSidebarDrag(null);
                  }}>
                  <button className="compact-category-toggle" type="button"
                    title={expanded ? "Collapse section" : "Expand section"}
                    aria-label={`${expanded ? "Collapse" : "Expand"} ${section.name}`}
                    aria-expanded={expanded} aria-controls={groupId}
                    onClick={() => changeOptions({ expanded: { ...options.expanded, [section.key]: !expanded } })}
                    onKeyDown={event => {
                      if (!event.altKey || !["ArrowUp", "ArrowDown"].includes(event.key)) return;
                      const rank = reorderableSections.findIndex(item => item.key === section.key);
                      const neighbor = rank < 0 ? undefined : reorderableSections[rank + (event.key === "ArrowUp" ? -1 : 1)];
                      if (neighbor) {
                        event.preventDefault();
                        void moveSidebarSection(section.orderId, neighbor.orderId);
                      }
                    }}>
                    <span aria-hidden="true">{expanded ? "⌄" : "›"}</span>
                  </button>
                  <div className="compact-category-name">
                    {collectionIcons[section.icon] && <span className={`collection-mark mark-${section.color}`} aria-hidden="true">{collectionIcons[section.icon]}</span>}
                    <span className="compact-category-title">{section.name}</span><span className="compact-category-count">{matches.length}</span>
                  </div>
                </div>
                <ul id={groupId} hidden={!expanded}>
                  {expanded && matches.map(item => <li key={item.id}><button type="button"
                    aria-current={item.id === selected ? "true" : undefined}
                    aria-pressed={selection.includes(item.id)}
                    draggable={props.desktop} onDragStart={event => {
                      event.dataTransfer.effectAllowed = "copy";
                      event.dataTransfer.setData("text/plain", String(item.id));
                      setDraggedGames(selection.includes(item.id) ? selection : [item.id]);
                    }} onDragEnd={() => { setDraggedGames(null); setCategoryDrop(null); }}
                    onContextMenu={event => showGameMenu(event, item)}
                    onClick={event => activateGame(event, item, matches)}
                    onDoubleClick={() => {
                      if (item.available && props.launching === null && !running.has(item.id)) props.onPlay(item.id);
                    }}>
                    <Cover key={coverVersions[item.id] ?? 0} game={item} desktop={props.desktop} thumbnail />
                    <span>{item.name}</span>
                    {item.installing && <span className="game-status installing">Installing</span>}
                    {running.has(item.id) && <span className="game-status running" title="Running">●</span>}
                    {favouriteIds.has(item.id) && <span className="favourite-marker" aria-label="Favourite">♥</span>}
                  </button></li>)}
                </ul>
              </div>;
            })}
          </div>
        </div>
      </div>
      {game ? <section className={`game-details${detailMode === "overview" ? " game-details-overview" : ""}`} key={game.id}
        onScroll={() => { if (gameMenu?.settings) setGameMenu(null); }}>
        <header className="game-detail-card">
          <div className="game-detail-banner">
            <GameBanner key={coverVersions[game.id] ?? 0} id={game.id} desktop={props.desktop} />
            {artworkByGame[game.id]?.includes("logo") && <CustomArt key={coverVersions[game.id] ?? 0} id={game.id} kind="logo" className="game-logo" />}
            <button type="button" className="library-back" onClick={closeDetails}>‹ Back to library</button>
          </div>
          <div className="game-detail-identity">
            <div className="game-detail-heading">
              <h2 ref={detailHeading} tabIndex={-1}>{game.name}</h2>
              <div className="game-detail-badges">{game.source} {modStates[game.id] && <span>{modStates[game.id]}</span>}
                <span className={status(game) === "Installed" || running.has(game.id) ? "game-status running" : "game-status"}>● {status(game)}</span>
              </div>
            </div>
            <div className="game-actions game-hero-actions">
              {running.has(game.id)
                ? <button type="button" className="primary-action" disabled={props.stopping} onClick={() => props.onStop(game)}>Stop Game</button>
                : game.installing ? <button type="button" className="primary-action" disabled>Installing…</button>
                  : !game.installation && game.source !== "Standalone"
                    ? <button type="button" className="primary-action" onClick={() => props.onInstall(game)}>{game.owned ? "Install" : "Install options"}</button>
                    : <button type="button" className="primary-action" disabled={props.launching !== null || !game.available}
                      onClick={() => props.onPlay(game.id)} aria-label={props.launching === game.id ? "Launching" : undefined}>
                      {props.launching === game.id ? "…" : game.available ? "▷ Play" : "Launch unavailable"}</button>}
              <button type="button" className="game-detail-star" disabled={favourites === null || savingFavourite}
                aria-label={favouriteIds.has(game.id) ? "Remove from favourites" : "Add to favourites"}
                aria-pressed={favouriteIds.has(game.id)} onClick={() => void toggleFavourite(game.id)}>
                {favouriteIds.has(game.id) ? "★" : "☆"}
              </button>
              <button type="button" className="game-detail-gear" aria-label="Game settings"
                aria-expanded={gameMenu?.settings ?? false} onClick={event => showGameMenu(event, game, true)}>⚙</button>
            </div>
          </div>
        </header>
        <div className="game-detail-content">
          <dl className="game-detail-facts game-detail-summary">
            <div><dt>Total playtime</dt><dd>{summaries[game.id] ? formatPlaytime(summaries[game.id].seconds) : "Unrecorded"}</dd></div>
            <div><dt>Last played</dt><dd>{summaries[game.id] ? new Date(summaries[game.id].last_seen * 1000).toLocaleDateString() : "Unrecorded"}</dd></div>
            <div><dt>Installation size</dt><dd>{game.size_bytes == null ? "Unknown" : (game.size_bytes / 1024 ** 3).toFixed(1) + " GiB"}</dd></div>
            <div><dt>Drive</dt><dd>{gameDrive(game) || "Unknown"}</dd></div>
          </dl>
          <div className="game-actions detail-navigation" role="group" aria-label="Game details">
            {([["overview", "Overview"], ["statistics", "Statistics"], ["storage", "Storage"],
            ["history", "Activity"]] as const).map(([mode, label]) =>
              <button key={mode} type="button" aria-pressed={detailMode === mode} onClick={() => setDetailMode(mode)}>{label}</button>)}
            {props.desktop && <button type="button" onClick={() => props.onOpenNotes(game.id)}>Notes</button>}
          </div>
          {detailMode === "storage" && <div className="game-detail-panel">
            <h3>Installation</h3>
            <p>{game.installation ?? "Installation location unavailable."}</p>
            {game.installation && <button type="button" onClick={() => void openFolder(game)}>Open installation folder</button>}
          </div>}
          {detailMode === "overview" && <div className={`game-overview-panels${game.source === "Steam" && props.desktop ? " with-achievements" : ""}`}>
            <GameHistory appId={game.id} summary={summaries[game.id]} running={running.has(game.id)} activity />
            {game.source === "Steam" && props.desktop && <SteamAchievements key={game.id} appId={game.id} state={props.achievements} />}
          </div>}
          {(detailMode === "statistics" || detailMode === "history") &&
            <GameHistory appId={game.id} summary={summaries[game.id]} running={running.has(game.id)} activity={detailMode !== "history"} />}
          {detailMode === "information" && <>
            <h3>Properties</h3>
            <dl className="game-detail-facts">
              <div><dt>{game.source === "Standalone" ? "Executable" : "Installation folder"}</dt>
                <dd>{game.installation ?? "Unavailable"}</dd></div>
              {game.source === "Steam" && <div><dt>Steam app ID</dt><dd>{game.id}</dd></div>}
              {profiles[game.id]?.genre && <div><dt>Genre</dt><dd>{profiles[game.id].genre}</dd></div>}
              {game.size_bytes != null && <div><dt>Reported install size</dt><dd>{(game.size_bytes / 1024 ** 3).toFixed(1)} GiB</dd></div>}
              {summaries[game.id] && <div><dt>Last detected play</dt>
                <dd>{new Date(summaries[game.id].last_seen * 1000).toLocaleString()}</dd></div>}
            </dl>
          </>}
          {confirmSteamUninstall && <div className="game-confirmation">
            <p>Open Steam’s uninstall flow for {game.name}?</p>
            <button type="button" onClick={() => void uninstallThroughSteam(game.id)}>Continue in Steam</button>
            <button type="button" onClick={() => setConfirmSteamUninstall(false)}>Cancel</button>
          </div>}
          {detailMode === "information" && collections && collections.length > 0 && <fieldset className="collection-membership">
            <legend>Collections</legend>
            {collections.map(item => <label key={item.id}>
              <input type="checkbox" checked={item.games.includes(game.id)} disabled={collectionBusy}
                onChange={event => void updateCollection({
                  kind: "membership", id: item.id, app_id: game.id, enabled: event.target.checked,
                })} /> {item.name}
            </label>)}
          </fieldset>}
        </div>
      </section> : <div className="library-content">
        <div className="library-results" ref={resultsPanel} onScroll={closeRecentPreview}>
          {organizing && <div className="organizer-top">
            <h2>Organize categories</h2>
            <button className="primary-action" type="button" onClick={() => {
              setOrganizing(false);
              setManagedCollectionId(null);
              if (collectionEditor === "manage") setCollectionEditor(null);
            }}>Done</button>
          </div>}
          {organizing && collections && collections.length > 0 && <div className="organizer-collection-tools">
            <select aria-label="Manage collection" value={managedCollectionId ?? ""} disabled={collectionBusy}
              onChange={event => {
                const chosen = collections.find(item => item.id === Number(event.target.value));
                setManagedCollectionId(chosen?.id ?? null);
                setCollectionName(chosen?.name ?? "");
                setCollectionEditor(chosen ? "manage" : null);
                setConfirmDelete(false);
              }}>
              <option value="">Manage collection</option>
              {collections.map(item => <option key={item.id} value={item.id}>{item.name}</option>)}
            </select>
            {managedCollection && collectionEditor === "manage" && <form className="category-editor" onSubmit={event => {
              event.preventDefault();
              if (collectionName.trim() && !collectionBusy) {
                void updateCollection({ kind: "rename", id: managedCollection.id, name: collectionName });
              }
            }}>
              <input aria-label="Rename collection" maxLength={60} value={collectionName} disabled={collectionBusy}
                onChange={event => setCollectionName(event.target.value)} />
              <select aria-label="Collection color" value={managedCollection.color} disabled={collectionBusy}
                onChange={event => void updateCollection({ kind: "style", id: managedCollection.id, color: event.target.value, icon: managedCollection.icon })}>
                {["violet", "blue", "green", "amber", "pink", "gray"].map(color => <option key={color}>{color}</option>)}
              </select>
              <select aria-label="Collection icon" value={managedCollection.icon} disabled={collectionBusy}
                onChange={event => void updateCollection({ kind: "style", id: managedCollection.id, color: managedCollection.color, icon: event.target.value })}>
                {Object.entries(collectionIcons).map(([icon, glyph]) => <option key={icon} value={icon}>{glyph ? `${glyph} ${icon}` : "No icon"}</option>)}
              </select>
              <button disabled={collectionBusy || !collectionName.trim()}>Rename</button>
              <button type="button" disabled={collectionBusy} onClick={() => setConfirmDelete(!confirmDelete)}>Delete…</button>
              {confirmDelete && <>
                <p>Delete this collection? Its games stay in your library.</p>
                <button type="button" disabled={collectionBusy}
                  onClick={() => void updateCollection({ kind: "delete", id: managedCollection.id })}>Confirm delete</button>
              </>}
            </form>}
          </div>}
          {visibleShelves.map((shelf, index) => {
            const memberOrder = new Map(shelf.games.map((id, order) => [id, order]));
            const items = shelf.id === 0 ? [...filtered] : filtered.filter(item => memberOrder.has(item.id));
            const recentOrder = shelf.id === 0 && options.recent_order;
            if (recentOrder) items.sort((left, right) => (summaries[right.id]?.last_seen ?? 0) - (summaries[left.id]?.last_seen ?? 0));
            else if (shelf.sort === "playtime") items.sort((left, right) =>
              (summaries[right.id]?.seconds ?? -1) - (summaries[left.id]?.seconds ?? -1));
            else if (shelf.sort === "za") items.reverse();
            if (shelf.sort === "recently_added") {
              items.sort((left, right) => memberOrder.get(right.id)! - memberOrder.get(left.id)!);
            }
            if (!organizing) {
              if (shelf.id === recentShelfId) {
                const expanded = options.expanded["recent-shelf"] ?? true;
                return <section className="library-shelf recent-games-shelf" key={shelf.id}>
                  <div className="shelf-header shelf-display-header">
                    <h2><button type="button" className="recent-games-toggle" aria-expanded={expanded} aria-controls="recent-games-covers"
                      onClick={() => changeOptions({ expanded: { ...options.expanded, "recent-shelf": !expanded } })}>
                      Recent Games <span aria-hidden="true">{expanded ? "⌄" : "›"}</span>
                    </button></h2>
                    <button className="shelf-organize-bar" type="button" aria-label="Organize categories" title="Drag or click to organize categories"
                      onClick={() => setOrganizing(true)}
                      onPointerDown={event => startShelfGesture(event, shelf.id)}><span aria-hidden="true">≡</span></button>
                    {expanded && recentGames.length > 0 && <div className="recent-games-arrows">
                      <button type="button" aria-label="Scroll recent games left" onClick={() => scrollRecent(-1)}>‹</button>
                      <button type="button" aria-label="Scroll recent games right" onClick={() => scrollRecent(1)}>›</button>
                    </div>}
                  </div>
                  <div id="recent-games-covers" hidden={!expanded}>
                    {expanded && (recentGames.length ? gameGrid(recentGames, "recent-shelf", true)
                      : <p>{props.games ? "No recorded playtime for games in this view." : "No recent games to show."}</p>)}
                  </div>
                </section>;
              }
              const expanded = shelfExpansion[shelf.id] ?? (shelf.id === 0);
              const shown = expanded || options.layout === "list" ? items : items.slice(0, gridColumns);
              return <section className="library-shelf" key={shelf.id}>
                <div className="shelf-header shelf-display-header" onContextMenu={event => showCategoryMenu(event, shelf.id)}>
                  <h2 tabIndex={-1} ref={shelf.id === 0 ? libraryHeading : undefined}>
                    {collectionIcons[shelf.icon] && <span className={`collection-mark mark-${shelf.color}`} aria-hidden="true">{collectionIcons[shelf.icon]}</span>}
                    {shelf.name} <span className="organizer-count">({shown.length === items.length ? items.length : `${shown.length}/${items.length}`})</span>
                  </h2>
                  {sortPicker(shelf)}
                  <button className="shelf-organize-bar" type="button"
                    aria-label="Organize categories" title="Drag or click to organize categories"
                    onClick={() => setOrganizing(true)}
                    onPointerDown={event => startShelfGesture(event, shelf.id)}><span aria-hidden="true">≡</span></button>
                  {options.layout === "grid" && items.length > gridColumns && <button className="shelf-expand" type="button" aria-expanded={expanded}
                    aria-label={`${expanded ? "Show one row of" : "Show all"} ${shelf.name}`}
                    onClick={() => setShelfExpansion(current => ({ ...current, [shelf.id]: !expanded }))}>
                    <span aria-hidden="true">{expanded ? "⌄" : "⌃"}</span>
                  </button>}
                </div>
                {shown.length > 0 && gameGrid(shown, String(shelf.id))}
                {shown.length === 0 && props.games && <p>{search ? "No games match your search."
                  : shelf.id === 0 ? "No games in your library." : "No games in this category yet."}</p>}
                {shelf.id === 0 && !props.games && !props.loading && !props.error && props.desktop
                  && <p>Use Rescan to load your library.</p>}
              </section>;
            }
            const previous = visibleShelves[index - 1];
            const next = visibleShelves[index + 1];
            return <section className={`organizer-row${draggedShelf === shelf.id ? " organizer-dragging" : ""}${shelfDropTarget === shelf.id && draggedShelf !== shelf.id ? " organizer-drop-target" : ""}`}
              key={shelf.id} data-shelf-id={shelf.id}
              draggable={visibleShelves.length > 1 && !collectionBusy}
              onPointerDownCapture={event => {
                shelfControlPressed.current = (event.target as HTMLElement).closest("button, select, label, input") !== null;
              }}
              onDragStart={event => {
                if (shelfControlPressed.current) {
                  event.preventDefault();
                  return;
                }
                event.dataTransfer.effectAllowed = "move";
                event.dataTransfer.setData("text/plain", String(shelf.id));
                setDraggedShelf(shelf.id);
              }}
              onDragEnd={() => setDraggedShelf(null)}
              onDragOver={event => {
                if (draggedShelf !== null && draggedShelf !== shelf.id && !collectionBusy) {
                  event.preventDefault();
                  event.dataTransfer.dropEffect = "move";
                }
              }}
              onDrop={event => {
                if (draggedShelf === null || draggedShelf === shelf.id || collectionBusy) return;
                event.preventDefault();
                void updateCollection({ kind: "shelf_move", id: draggedShelf, target: shelf.id });
                setDraggedShelf(null);
              }}>
              <div className="shelf-header" onContextMenu={event => showCategoryMenu(event, shelf.id)}>
                <h2>{shelf.name} <span className="organizer-count">({shelf.id === recentShelfId ? recentGames.length : shelf.id === 0 ? sorted.length : shelf.games.length})</span></h2>
                {visibleShelves.length > 1 && <ShelfGrip />}
                <div className="shelf-actions">
                  {shelf.id !== recentShelfId && sortPicker(shelf)}
                  {visibleShelves.length > 1 && <>
                    <button type="button" title="Move shelf up" aria-label={`Move ${shelf.name} up`} disabled={!previous || collectionBusy}
                      onClick={() => previous && void updateCollection({ kind: "shelf_move", id: shelf.id, target: previous.id })}>↑</button>
                    <button type="button" title="Move shelf down" aria-label={`Move ${shelf.name} down`} disabled={!next || collectionBusy}
                      onClick={() => next && void updateCollection({ kind: "shelf_move", id: shelf.id, target: next.id })}>↓</button>
                  </>}
                  {shelf.id === recentShelfId && <button type="button" disabled={collectionBusy} aria-pressed={recentShelfEnabled}
                    onClick={() => void updateCollection({ kind: "recent_shelf", enabled: !recentShelfEnabled })}>
                    {recentShelfEnabled ? "Hide shelf" : "Show shelf"}
                  </button>}
                  {shelf.id > 0 && <button type="button" disabled={collectionBusy} aria-label={`Remove ${shelf.name} shelf`}
                    onClick={() => void updateCollection({ kind: "shelf", id: shelf.id, enabled: false })}>Remove shelf</button>}
                </div>
              </div>
            </section>;
          })}
        </div>
      </div>}
    </div>
    {removeGame && <dialog className="category-dialog" aria-labelledby="remove-game-title"
      ref={dialog => { if (dialog && !dialog.open) dialog.showModal(); }}
      onCancel={event => { event.preventDefault(); if (!removingGame) setRemoveGame(null); }}>
      <h2 id="remove-game-title">Remove from library?</h2>
      <p>Remove {removeGame.name} from NYX. Its game files and recorded playtime will be kept.</p>
      {removeGameError && <p role="alert">{removeGameError}</p>}
      <div className="game-actions">
        <button type="button" autoFocus disabled={removingGame} onClick={() => setRemoveGame(null)}>Cancel</button>
        <button type="button" className="destructive-label" disabled={removingGame}
          onClick={() => void removeManualGame(removeGame)}>Remove from library</button>
      </div>
    </dialog>}
    {profileGame && <dialog className="category-dialog game-profile-dialog" aria-labelledby="profile-dialog-title"
      ref={dialog => { if (dialog && !dialog.open) dialog.showModal(); }}
      onClose={() => setProfileGame(null)} onCancel={event => { event.preventDefault(); setProfileGame(null); }}>
      <h2 id="profile-dialog-title">Edit game information</h2><p>{profileGame.name}</p>
      <GameProfileEditor key={profileGame.id} game={profileGame} profile={profiles[profileGame.id] ?? emptyProfile}
        onSave={profile => saveProfile(profileGame.id, profile)} onCancel={() => setProfileGame(null)} />
      {toolsError && <p role="alert">{toolsError}</p>}
    </dialog>}
    {artworkGame && <dialog className="category-dialog artwork-dialog" aria-labelledby="artwork-dialog-title"
      ref={dialog => { if (dialog && !dialog.open) dialog.showModal(); }}
      onClose={closeArtwork}
      onCancel={event => { event.preventDefault(); closeArtwork(); }}
      onClick={event => { if (event.target === event.currentTarget) closeArtwork(); }}>
      <header className="artwork-dialog-heading">
        <div><h2 id="artwork-dialog-title">Customise artwork</h2><p>{artworkGame.name}</p></div>
        <button type="button" aria-label="Close artwork editor" disabled={artworkBusy}
          onClick={closeArtwork}>×</button>
      </header>
      {(["cover", "hero", "icon"] as const).map(kind => {
        const version = coverVersions[artworkGame.id] ?? 0;
        return <CoverEditor key={kind} appId={artworkGame.id} kind={kind} disabled={artworkBusy || customCovers === null || !artworkKinds}
          hasOverride={kind === "cover" ? Boolean(customCovers?.includes(artworkGame.id)) : Boolean(artworkKinds?.includes(kind))}
          description={kind === "cover" ? "Poster artwork for the library grid and collection shelves."
            : kind === "hero" ? "Wide artwork at the top of the game details page." : "Small square image beside the game name in Library Home."}
          preview={kind === "hero" ? <GameBanner key={version} id={artworkGame.id} desktop={props.desktop} />
            : <Cover key={version} game={artworkGame} desktop={props.desktop} thumbnail={kind === "icon"} />}
          onChange={custom => {
            if (kind === "cover") coverChanged(artworkGame.id, custom);
            else {
              setArtworkByGame(current => {
                const kinds = current[artworkGame.id] ?? [];
                return { ...current, [artworkGame.id]: custom ? [...new Set([...kinds, kind])] : kinds.filter(item => item !== kind) };
              });
              setCoverVersions(current => ({ ...current, [artworkGame.id]: (current[artworkGame.id] ?? 0) + 1 }));
            }
          }} />;
      })}
      <div className="game-actions detail-navigation">
        <button type="button" disabled={artworkBusy} onClick={() => void artworkPack(artworkGame, "import_game_art")}>Import pack</button>
        <button type="button" disabled={artworkBusy || !(customCovers?.includes(artworkGame.id) || artworkKinds?.length)}
          onClick={() => void artworkPack(artworkGame, "export_game_art")}>Export pack</button>
        <button type="button" disabled={artworkBusy || !(customCovers?.includes(artworkGame.id) || artworkKinds?.length)}
          onClick={() => setConfirmArtReset(!confirmArtReset)}>Reset all</button>
      </div>
      {confirmArtReset && <div className="game-confirmation">
        <p>Remove all NYX artwork overrides for {artworkGame.name}?</p>
        <button type="button" disabled={artworkBusy} onClick={() => void artworkPack(artworkGame, "reset_game_art")}>Confirm reset</button>
        <button type="button" onClick={() => setConfirmArtReset(false)}>Cancel</button>
      </div>}
      {operationError && <p role="alert">{operationError}</p>}
    </dialog>}
    {categoryPopup && <div className="game-context category-context" ref={categoryPopupPanel} role="group"
      aria-label={"Actions for " + categoryPopup.item.name} style={{ left: categoryPopup.x, top: categoryPopup.y }}>
      <div className="game-context-items">
        <button type="button" disabled={collectionBusy} onClick={() => editCategory("rename")}>
          <i aria-hidden="true">✎</i>Rename category
        </button>
        <div className="game-context-group">
          <button type="button" className="destructive-label" disabled={collectionBusy} onClick={() => editCategory("delete")}>
            <i aria-hidden="true">⊟</i>Delete category…
          </button>
        </div>
      </div>
    </div>}
    {categoryAction && <dialog ref={categoryDialog} className="category-dialog" aria-labelledby="category-dialog-title"
      onClose={() => setCategoryAction(null)} onCancel={event => { if (collectionBusy) event.preventDefault(); }}>
      <form className="category-editor" onSubmit={async event => {
        event.preventDefault();
        if (collectionBusy || (categoryAction.kind === "rename" && !categoryAction.name.trim())) return;
        const id = categoryAction.item.id;
        const saved = await updateCollection(categoryAction.kind === "rename"
          ? { kind: "rename", id, name: categoryAction.name.trim() }
          : { kind: "delete", id });
        if (saved) categoryDialog.current?.close();
      }}>
        <h2 id="category-dialog-title">{categoryAction.kind === "rename" ? "Rename category" : "Delete category"}</h2>
        {categoryAction.kind === "rename" ? <input aria-label="Category name" value={categoryAction.name} maxLength={60}
          autoFocus disabled={collectionBusy} onChange={event => setCategoryAction({ ...categoryAction, name: event.target.value })} />
          : <p>Delete “{categoryAction.item.name}”? Its games stay in your library.</p>}
        {collectionError && <p role="status">{collectionError}</p>}
        <div className="game-actions">
          <button type="button" autoFocus={categoryAction.kind === "delete"} disabled={collectionBusy}
            onClick={() => categoryDialog.current?.close()}>Cancel</button>
          <button type="submit" className={categoryAction.kind === "delete" ? "destructive-label" : "primary-action"}
            disabled={collectionBusy || (categoryAction.kind === "rename" && !categoryAction.name.trim())}>
            {categoryAction.kind === "rename" ? "Save name" : "Delete category"}
          </button>
        </div>
      </form>
    </dialog>}
    {gameMenu && createPortal(<div className="game-context" data-lock-scroll={!gameMenu.settings ? "" : undefined} ref={menuPanel} onMouseLeave={() => {
      if (!gameMenu.anchor.isConnected) setGameMenu(null);
      setCollectionMenu(null);
    }}
      style={{ left: gameMenu.x, top: gameMenu.y }}
      aria-label={gameMenu.settings ? "Game settings" : "Game actions"} role="group">
      <div className="game-context-items" onScroll={() => setCollectionMenu(null)}>
        {!gameMenu.settings && gameMenu.game.available && !running.has(gameMenu.game.id)
          && <button type="button" onMouseEnter={() => setCollectionMenu(null)} disabled={props.launching !== null} onClick={() => {
            props.onPlay(gameMenu.game.id);
            setGameMenu(null);
          }}><i aria-hidden="true">▷</i>Play game</button>}
        {running.has(gameMenu.game.id) && <div className="game-context-group" onMouseEnter={() => setCollectionMenu(null)}>
          <button type="button" disabled={props.stopping} onClick={() => {
            props.onStop(gameMenu.game);
            setGameMenu(null);
          }}><i aria-hidden="true">■</i>Stop Game</button>
          <button type="button" className="destructive-label" disabled={props.stopping} onClick={() => {
            props.onForceQuit(gameMenu.game);
            setGameMenu(null);
          }}><i aria-hidden="true">×</i>Force Quit…</button>
        </div>}
        {gameMenu.game.owned && !gameMenu.game.installation && !gameMenu.game.installing && <button type="button" onClick={() => {
          props.onInstall(gameMenu.game);
          setGameMenu(null);
        }}><i aria-hidden="true">↓</i>Install game</button>}
        <div className="game-context-group">
          {!gameMenu.settings && <button type="button" onMouseEnter={() => setCollectionMenu(null)} disabled={favourites === null || savingFavourite} onClick={() => {
            void toggleFavourite(gameMenu.game.id);
            setGameMenu(null);
          }}><i aria-hidden="true">☆</i>{favouriteIds.has(gameMenu.game.id) ? "Remove from favourites" : "Add to favourites"}</button>}
          {collections && <button type="button" aria-expanded={collectionMenu?.kind === "add"}
            onMouseEnter={event => openSubmenu(event, "add")} onClick={event => openSubmenu(event, "add")}>
            <i aria-hidden="true">⊞</i>Add to collection <span aria-hidden="true">›</span>
          </button>}
          {menuCollections.some(item => menuGames.some(id => item.games.includes(id))) &&
            <button type="button" aria-expanded={collectionMenu?.kind === "remove"}
              onMouseEnter={event => openSubmenu(event, "remove")} onClick={event => openSubmenu(event, "remove")}>
              <i aria-hidden="true">⊟</i>Remove from collection <span aria-hidden="true">›</span>
            </button>}
        </div>
        <div className="game-context-group" onMouseEnter={() => setCollectionMenu(null)}>
          <button type="button" onClick={() => {
            setArtworkGame(gameMenu.game);
            setGameMenu(null);
            setOperationError("");
            setConfirmArtReset(false);
          }}><i aria-hidden="true">▧</i>Customise artwork</button>
          <button type="button" onClick={() => { setProfileGame(gameMenu.game); setGameMenu(null); setCollectionMenu(null); }}>
            <i aria-hidden="true">✎</i>Edit game information
          </button>
        </div>
        <div className="game-context-group" onMouseEnter={() => setCollectionMenu(null)}>
          <button type="button" onClick={() => openGame(gameMenu.game, "statistics")}><i aria-hidden="true">▥</i>View statistics</button>
          {gameMenu.game.installation && <button type="button" onClick={() => {
            void openFolder(gameMenu.game);
            setGameMenu(null);
          }}><i aria-hidden="true">▱</i>Open installation folder</button>}
          <button type="button" onClick={() => openGame(gameMenu.game, "storage")}><i aria-hidden="true">▤</i>Manage storage</button>
        </div>
        <div className="game-context-group" onMouseEnter={() => setCollectionMenu(null)}>
          <button type="button" onClick={() => openGame(gameMenu.game, "information")}><i aria-hidden="true">⚙</i>Properties</button>
          <button type="button" onClick={() => {
            const profile = profiles[gameMenu.game.id] ?? emptyProfile;
            void saveProfile(gameMenu.game.id, { ...profile, hidden: !profile.hidden });
            setGameMenu(null);
          }}><i aria-hidden="true">◌</i>{profiles[gameMenu.game.id]?.hidden ? "Unhide game" : "Hide game"}</button>
        </div>
        {props.desktop && gameMenu.game.source === "Standalone" && <div className="game-context-group"
          onMouseEnter={() => setCollectionMenu(null)}>
          <button type="button" className="destructive-label" onClick={() => {
            setRemoveGameError("");
            setRemoveGame(gameMenu.game);
            setGameMenu(null);
          }}><i aria-hidden="true">⊟</i>Remove from library…</button>
        </div>}
        {gameMenu.game.source === "Steam" && gameMenu.game.available && !running.has(gameMenu.game.id)
          && <div className="game-context-group" onMouseEnter={() => setCollectionMenu(null)}>
            <button className="destructive-label" type="button" onClick={() => {
              openGame(gameMenu.game, "information");
              setConfirmSteamUninstall(true);
            }}><i aria-hidden="true">♧</i>Uninstall game…</button>
          </div>}
      </div>
      {collectionMenu && <div className="game-submenu" ref={submenu} role="group" aria-label="Collection membership"
        style={{
          top: Math.max(8, Math.min(collectionMenu.top, window.innerHeight - Math.min(230, Math.max(48, menuCollections.length * 34 + 12)) - 8)),
          left: gameMenu.x + 432 <= window.innerWidth ? gameMenu.x + 237 : Math.max(8, gameMenu.x - 193),
        }}>
        {menuCollections.length === 0 && <p>{collectionMenu.kind === "remove" ? "No collections left to remove."
          : "Create a collection with the + button in Library Home."}</p>}
        {menuCollections.map(item => collectionMenu.kind === "remove"
          ? <button key={item.id} type="button" disabled={collectionBusy} onClick={() => {
            void changeMemberships(item.id, menuGames, false);
          }}>{item.name}</button>
          : <label key={item.id}>
            <input type="checkbox" checked={menuGames.every(id => item.games.includes(id))} disabled={collectionBusy}
              onChange={event => {
                void changeMemberships(item.id, menuGames, event.target.checked);
              }} />
            <span>{item.name}</span>
          </label>)}
      </div>}
    </div>, document.body)}
  </div>;
}
