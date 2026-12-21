#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod data;
mod mods;
mod features;
use features::{data_location, notes};
use features::storage::{storage_explorer, cleanup_review, cleanup_actions};
use features::gameplay::{monitor, overlay, overlay_hardware, statistics};
use features::platforms::{epic, launchers, riot, steam_sync};

use regex::Regex;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};
use rusqlite::OptionalExtension;
use std::{collections::BTreeMap, fs, io::{Read, Write}, path::{Path, PathBuf}, process::Command, sync::{Arc, Mutex, atomic::{AtomicU64, Ordering}}};
use sysinfo::{Disks, ProcessesToUpdate, System};
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Manager, WebviewWindowBuilder,
};
use winreg::{enums::HKEY_CURRENT_USER, RegKey};

#[derive(Serialize)]
struct Game {
    id: i64,
    name: String,
    library: PathBuf,
    source: &'static str,
    available: bool,
    installation: Option<PathBuf>,
    size_bytes: Option<u64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    owned: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    installing: bool,
}

#[derive(Serialize)]
struct LibraryScan {
    games: Vec<Game>,
    warnings: Vec<String>,
}

#[derive(Default)]
struct AdapterArtwork(BTreeMap<String, PathBuf>);

#[derive(Deserialize, Serialize)]
#[serde(default)]
struct LibraryOptions {
    layout: String,
    cover_size: u16,
    sidebar_width: u16,
    source: String,
    drive: String,
    genre: String,
    status: String,
    smart: String,
    tracking: bool,
    installed_only: bool,
    recent_order: bool,
    favourites_only: bool,
    collection_filter: i64,
    expanded: BTreeMap<String, bool>,
}

impl Default for LibraryOptions {
    fn default() -> Self {
        Self {
            layout: "grid".into(), cover_size: 130, sidebar_width: 218, source: String::new(),
            drive: String::new(), genre: String::new(), status: "visible".into(), smart: String::new(),
            tracking: true, installed_only: true, recent_order: true, favourites_only: false, collection_filter: 0,
            expanded: BTreeMap::from([("all".into(), true)]),
        }
    }
}

fn read_library_options(connection: &rusqlite::Connection) -> rusqlite::Result<LibraryOptions> {
    data::library_preferences(connection).map(|saved| saved.and_then(|raw| serde_json::from_str(&raw).ok()).unwrap_or_default())
}

#[tauri::command]
async fn library_options(app: AppHandle) -> Result<LibraryOptions, String> {
    with_database(app, |connection| read_library_options(connection)).await
}

#[tauri::command]
async fn save_library_options(app: AppHandle, options: LibraryOptions) -> Result<(), String> {
    if !(105..=210).contains(&options.cover_size) || !(150..=400).contains(&options.sidebar_width)
        || !matches!(options.layout.as_str(), "grid" | "list")
    {
        return Err("Invalid library layout settings.".into());
    }
    let tracking = options.tracking;
    let json = serde_json::to_string(&options).map_err(|error| error.to_string())?;
    if json.len() > 128 * 1024 { return Err("Library preferences are too large.".into()); }
    with_database(app.clone(), move |connection| data::save_library_preferences(connection, &json)).await?;
    app.state::<Arc<monitor::Monitor>>().enabled.store(tracking, Ordering::Relaxed);
    Ok(())
}

#[tauri::command]
async fn game_profiles(app: AppHandle) -> Result<Vec<(i64, data::GameProfile)>, String> {
    with_database(app, |connection| data::profiles(connection)).await
}

#[tauri::command]
async fn save_game_profile(app: AppHandle, id: i64, mut profile: data::GameProfile) -> Result<(), String> {
    profile.title = profile.title.trim().into();
    profile.genre = profile.genre.trim().into();
    if profile.title.chars().count() > 100 || profile.genre.chars().count() > 60 || profile.launch_args.len() > 32
        || [&profile.title, &profile.genre].into_iter().chain(profile.launch_args.iter())
            .any(|value| value.len() > 512 || value.chars().any(char::is_control))
    {
        return Err("Game information or launch arguments exceed the supported limits.".into());
    }
    with_database(app, move |connection| data::save_profile(connection, id, profile)).await
}

#[derive(Serialize)]
struct OverviewActivity {
    recent: Vec<data::GameSummary>,
    week_seconds: i64,
    days: Vec<data::PlayDay>,
}

#[tauri::command]
async fn overview_activity(app: AppHandle) -> Result<OverviewActivity, String> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| error.to_string())?.as_secs() as i64;
    with_live_playtime(app, move |connection| {
        let mut recent = data::game_summaries(connection)?;
        recent.sort_by_key(|game| std::cmp::Reverse(game.last_seen()));
        Ok(OverviewActivity {
            recent,
            week_seconds: data::total_seconds_since(connection, now - 7 * 86_400)?,
            days: data::recent_play_days(connection, now)?,
        })
    }).await
}

#[tauri::command]
async fn play_summaries(app: AppHandle) -> Result<Vec<data::GameSummary>, String> {
    with_live_playtime(app, |connection| data::game_summaries(connection)).await
}

#[tauri::command]
async fn gaming_statistics(app: AppHandle, period: statistics::Period, launcher: Option<String>) -> Result<statistics::Statistics, String> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| error.to_string())?.as_secs() as i64;
    with_live_playtime(app, move |connection| {
        let transaction = connection.transaction()?;
        let stats = statistics::read(&transaction, now, period, launcher.as_deref())?;
        transaction.commit()?;
        Ok(stats)
    }).await
}

#[tauri::command]
fn running_games(monitor: tauri::State<'_, Arc<monitor::Monitor>>) -> Vec<i64> {
    monitor.running()
}

#[tauri::command]
async fn game_history(app: AppHandle, app_id: i64, for_statistics: bool) -> Result<Vec<data::SessionRow>, String> {
    if for_statistics {
        with_live_playtime(app, move |connection| data::recent_playtime_sessions(connection, app_id)).await
    } else {
        with_database(app, move |connection| data::game_history(connection, app_id)).await
    }
}

#[tauri::command]
async fn open_game_folder(app: AppHandle, app_id: i64) -> Result<(), String> {
    let folder = app.state::<Arc<monitor::Monitor>>().folder(app_id).ok_or("This game's installation folder is unknown.")?;
    tauri::async_runtime::spawn_blocking(move || {
        if !folder.is_dir() { return Err("This game's installation folder is unavailable.".into()); }
        launchers::open_shell_target(&folder.to_string_lossy())
    }).await.map_err(|error| error.to_string())?
}

#[tauri::command]
async fn open_steam_uninstall(app: AppHandle, app_id: u32) -> Result<(), String> {
    if app.state::<Arc<monitor::Monitor>>().running().contains(&i64::from(app_id)) {
        return Err("Close the running game before requesting uninstall.".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        if !read_steam_games()?.iter().any(|game| game.id == i64::from(app_id) && game.available) {
            return Err("This game is absent from the installed Steam library.".into());
        }
        launchers::open_shell_target(&format!("steam://uninstall/{app_id}"))
    }).await.map_err(|error| error.to_string())?
}

#[tauri::command]
async fn edit_memberships(app: AppHandle, collection: i64, games: Vec<i64>, enabled: bool) -> Result<Vec<data::Collection>, String> {
    if games.is_empty() || games.len() > 4096 { return Err("Select between 1 and 4096 games.".into()); }
    with_database(app, move |connection| {
        data::set_memberships(connection, collection, &games, enabled)?;
        data::collections(connection)
    }).await
}

#[derive(Serialize)]
struct Drive {
    mount: String,
    available: u64,
    total: u64,
}

#[derive(Serialize)]
struct Snapshot {
    drives: Vec<Drive>,
    process_count: usize,
}

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
enum Tab {
    #[default]
    Overview,
    Games,
    #[serde(rename = "Mod Manager")]
    ModManager,
    Storage,
    Statistics,
    Activity,
    Notes,
    Settings,
    Information,
}

#[tauri::command]
fn active_tab(tab: tauri::State<'_, Mutex<Tab>>) -> Result<Tab, String> {
    tab.lock().map(|active| *active).map_err(|error| error.to_string())
}

#[tauri::command]
fn set_active_tab(tab: tauri::State<'_, Mutex<Tab>>, selected: Tab) -> Result<(), String> {
    *tab.lock().map_err(|error| error.to_string())? = selected;
    Ok(())
}

fn database_path(app: &AppHandle) -> Result<PathBuf, String> {
    app.state::<data_location::Location>().file("nyx.sqlite3")
}

async fn with_database<T: Send + 'static>(
    app: AppHandle,
    action: impl FnOnce(&mut rusqlite::Connection) -> rusqlite::Result<T> + Send + 'static,
) -> Result<T, String> {
    let path = database_path(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        action(&mut data::connect(&path)?).map_err(|error| error.to_string())
    }).await.map_err(|error| error.to_string())?
}

async fn with_live_playtime<T: Send + 'static>(
    app: AppHandle,
    action: impl FnOnce(&mut rusqlite::Connection) -> rusqlite::Result<T> + Send + 'static,
) -> Result<T, String> {
    let monitor = app.state::<Arc<monitor::Monitor>>().inner().clone();
    with_database(app, move |connection| monitor.read_playtime(connection, action)).await
}

#[tauri::command]
async fn get_auto_detect(app: AppHandle) -> Result<bool, String> {
    with_database(app, |connection| data::auto_detect(connection)).await
}

#[tauri::command]
async fn set_auto_detect(app: AppHandle, enabled: bool) -> Result<(), String> {
    with_database(app, move |connection| data::set_auto_detect(connection, enabled)).await
}

#[tauri::command]
async fn application_data(app: AppHandle) -> Result<data::ApplicationData, String> {
    with_database(app, |connection| data::application_data(connection)).await
}

#[tauri::command]
async fn clear_application_data(app: AppHandle, items: Vec<data::DataSelection>) -> Result<usize, String> {
    if items.len() > 4 { return Err("Select up to four record categories.".into()); }
    let monitor = app.state::<Arc<monitor::Monitor>>().inner().clone();
    with_database(app, move |connection| {
        let _guard = STEAM_SYNC_LOCK.lock().map_err(|_| rusqlite::Error::InvalidQuery)?;
        let clears_achievements = items.iter().any(data::DataSelection::is_steam_achievements);
        let removed = monitor.clear_playtime(connection, items)?;
        if clears_achievements && removed.is_some() { STEAM_ACHIEVEMENT_REVISION.fetch_add(1, Ordering::Relaxed); }
        Ok(removed)
    }).await?
        .ok_or_else(|| "This data changed after review. Review the updated count and try again.".into())
}

#[tauri::command]
async fn delete_game_session(app: AppHandle, app_id: i64, session: data::SessionRow) -> Result<(), String> {
    if with_database(app, move |connection| data::remove_session(connection, app_id, session)).await? {
        Ok(())
    } else {
        Err("This session changed after review. Refresh and try again.".into())
    }
}

const PLAYTIME_FILE_LIMIT: u64 = 32 * 1024 * 1024;

#[tauri::command]
async fn export_playtime_backup(app: AppHandle) -> Result<Option<usize>, String> {
    let backup = with_live_playtime(app, |connection| data::export_playtime(connection)).await?;
    let file = rfd::AsyncFileDialog::new().set_title("Export NYX playtime")
        .set_file_name("nyx-playtime.json").add_filter("NYX playtime backup", &["json"]).save_file().await;
    let Some(file) = file else { return Ok(None) };
    let path = file.path().to_owned();
    tauri::async_runtime::spawn_blocking(move || {
        let bytes = serde_json::to_vec(&backup).map_err(|error| error.to_string())?;
        if bytes.len() as u64 > PLAYTIME_FILE_LIMIT || backup.len() > 200_000 {
            return Err("The playtime backup exceeds the file limit.".into());
        }
        let mut output = fs::OpenOptions::new().write(true).create_new(true).open(&path)
            .map_err(|error| format!("Choose a new backup file: {error}"))?;
        if let Err(error) = output.write_all(&bytes).and_then(|()| output.sync_all()) {
            drop(output);
            let _ = fs::remove_file(path);
            return Err(error.to_string());
        }
        Ok(Some(backup.len()))
    }).await.map_err(|error| error.to_string())?
}

#[tauri::command]
async fn import_playtime_backup(app: AppHandle) -> Result<Option<usize>, String> {
    let file = rfd::AsyncFileDialog::new().set_title("Import NYX playtime")
        .add_filter("NYX playtime backup", &["json"]).pick_file().await;
    let Some(file) = file else { return Ok(None) };
    let path = file.path().to_owned();
    let backup = tauri::async_runtime::spawn_blocking(move || -> Result<data::PlaytimeBackup, String> {
        let mut bytes = Vec::new();
        fs::File::open(path).and_then(|input| input.take(PLAYTIME_FILE_LIMIT + 1).read_to_end(&mut bytes))
            .map_err(|error| error.to_string())?;
        if bytes.len() as u64 > PLAYTIME_FILE_LIMIT { return Err("The playtime backup exceeds the file limit.".into()); }
        let backup: data::PlaytimeBackup = serde_json::from_slice(&bytes).map_err(|_| "This is not a valid NYX playtime backup.")?;
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|error| error.to_string())?.as_secs() as i64;
        if !backup.validate(now + 86_400) { return Err("This playtime backup has unsupported or invalid entries.".into()); }
        Ok(backup)
    }).await.map_err(|error| error.to_string())??;
    with_database(app, move |connection| data::import_playtime(connection, backup)).await.map(Some)
}

#[tauri::command]
async fn recent_events(app: AppHandle) -> Result<Vec<data::Event>, String> {
    with_database(app, |connection| data::recent_events(connection)).await
}

#[tauri::command]
async fn steam_favourites(app: AppHandle) -> Result<Vec<i64>, String> {
    with_database(app, |connection| data::steam_favourites(connection)).await
}

#[tauri::command]
async fn set_steam_favourite(app: AppHandle, app_id: i64, enabled: bool) -> Result<(), String> {
    with_database(app, move |connection| data::set_steam_favourite(connection, app_id, enabled)).await
}

fn steam_executable() -> Result<PathBuf, String> {
    let registered: Option<String> = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey("Software\\Valve\\Steam")
        .and_then(|key| key.get_value("SteamPath"))
        .ok();
    registered
        .map(PathBuf::from)
        .into_iter()
        .chain(std::env::var_os("ProgramFiles(x86)").map(|root| PathBuf::from(root).join("Steam")))
        .map(|root| root.join("steam.exe"))
        .find(|path| path.is_file())
        .ok_or_else(|| "Steam executable was not found.".into())
}

fn steam_libraries() -> Result<Vec<PathBuf>, String> {
    let executable = steam_executable()?;
    let root = executable.parent().ok_or("Steam installation path is invalid.")?;
    let mut libraries = vec![root.to_path_buf()];
    let index = root.join("steamapps").join("libraryfolders.vdf");
    let paths = Regex::new(r#"(?im)^\s*"path"\s+"([^"\r\n]+)""#).map_err(|error| error.to_string())?;
    match fs::read_to_string(&index) {
        Ok(contents) => libraries.extend(paths.captures_iter(&contents)
            .map(|entry| PathBuf::from(entry[1].replace("\\\\", "\\")))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("Could not read Steam library locations: {error}")),
    }

    libraries.sort();
    libraries.dedup();
    Ok(libraries)
}

#[tauri::command]
async fn steam_library_locations() -> Result<Vec<PathBuf>, String> {
    tauri::async_runtime::spawn_blocking(steam_libraries).await.map_err(|error| error.to_string())?
}

fn read_steam_games() -> Result<Vec<Game>, String> {
    let libraries = steam_libraries()?;
    let names = Regex::new(r#"(?im)^\s*"name"\s+"([^"\r\n]+)""#).map_err(|error| error.to_string())?;
    let folders = Regex::new(r#"(?im)^\s*"installdir"\s+"([^"\r\n]+)""#).map_err(|error| error.to_string())?;
    let sizes = Regex::new(r#"(?im)^\s*"SizeOnDisk"\s+"(\d+)""#).map_err(|error| error.to_string())?;
    let states = Regex::new(r#"(?im)^\s*"StateFlags"\s+"(\d+)""#).map_err(|error| error.to_string())?;
    let mut games = BTreeMap::new();
    for library in libraries {
        let entries = match fs::read_dir(library.join("steamapps")) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(format!("Could not read a Steam library: {error}")),
        };
        for entry in entries {
            let entry = entry.map_err(|error| error.to_string())?;
            let file = entry.file_name();
            let Some(id) = file.to_str()
                .and_then(|name| name.strip_prefix("appmanifest_"))
                .and_then(|name| name.strip_suffix(".acf"))
                .and_then(|id| id.parse::<u32>().ok()) else { continue };
            let manifest = match fs::read_to_string(entry.path()) {
                Ok(manifest) => manifest,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error.to_string()),
            };
            if let Some(name) = names.captures(&manifest) {
                let Some(flags) = states.captures(&manifest).and_then(|capture| capture[1].parse::<u64>().ok()) else { continue };
                let installation = folders.captures(&manifest).and_then(|capture| {
                    let relative = Path::new(&capture[1]);
                    if !matches!((relative.components().next(), relative.components().nth(1)),
                        (Some(std::path::Component::Normal(_)), None)) { return None; }
                    let folder = library.join("steamapps").join("common").join(relative);
                    steam_install_state(flags, folder.is_dir(), false).0.then_some(folder)
                });
                let staging = library.join("steamapps").join("downloading").join(id.to_string()).is_dir();
                let (_, installing) = steam_install_state(flags, installation.is_some(), staging);
                let size_bytes = installation.as_ref().and_then(|_| sizes.captures(&manifest))
                    .and_then(|capture| capture[1].parse().ok());
                let game = Game {
                    id: i64::from(id), name: name[1].to_owned(), library: library.clone(),
                    source: "Steam", available: installation.is_some(), installation, size_bytes, owned: false, installing,
                };
                if games.get(&id).is_none_or(|existing: &Game| !existing.available && (game.available || !existing.installing)) {
                    games.insert(id, game);
                }
            }
        }
    }
    Ok(games.into_values().collect())
}

fn steam_install_state(flags: u64, folder_exists: bool, staging_exists: bool) -> (bool, bool) {
    const FULLY_INSTALLED: u64 = 4;
    const UNINSTALLING: u64 = 2048;
    const PAUSED: u64 = 512;
    const ACTIVE_OR_QUEUED: u64 = 256 | 1024 | 131072 | 262144 | 524288 | 1048576 | 2097152 | 4194304;
    let installed = flags & FULLY_INSTALLED != 0 && flags & UNINSTALLING == 0 && folder_exists;
    let installing = !installed && flags & (PAUSED | UNINSTALLING) == 0
        && flags & ACTIVE_OR_QUEUED != 0 && (staging_exists || flags & (ACTIVE_OR_QUEUED & !1024) != 0);
    (installed, installing)
}

static STEAM_SYNC_LOCK: Mutex<()> = Mutex::new(());
static STEAM_ACHIEVEMENT_REVISION: AtomicU64 = AtomicU64::new(0);

#[tauri::command]
fn open_steam_api_key_page() -> Result<(), String> {
    launchers::open_shell_target("https://steamcommunity.com/dev/apikey")
}

#[tauri::command]
async fn steam_sync_account() -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(steam_sync::account).await.map_err(|error| error.to_string())?
}

#[tauri::command]
async fn sync_steam_library(app: AppHandle, account: Option<String>, key: Option<String>) -> Result<usize, String> {
    let database = database_path(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = STEAM_SYNC_LOCK.lock().map_err(|_| "The Steam connection is busy.")?;
        let (account, key) = steam_sync::credentials(account, key)?;
        let games = steam_sync::fetch(&account, &key)?;
        let json = serde_json::to_string(&games).map_err(|_| "Could not prepare the Steam library.")?;
        let mut connection = data::connect(&database)?;
        let transaction = connection.transaction().map_err(|error| error.to_string())?;
        transaction.execute("INSERT OR REPLACE INTO steam_owned_cache VALUES (1, ?1, ?2)", (&account, &json))
            .map_err(|error| error.to_string())?;
        transaction.execute("DELETE FROM steam_achievement_opt_in WHERE account <> ?1", [&account]).map_err(|error| error.to_string())?;
        transaction.execute("DELETE FROM steam_achievement_cache WHERE account <> ?1", [&account]).map_err(|error| error.to_string())?;
        steam_sync::save(&account, &key)?;
        transaction.commit().map_err(|error| error.to_string())?;
        STEAM_ACHIEVEMENT_REVISION.fetch_add(1, Ordering::Relaxed);
        Ok(games.len())
    }).await.map_err(|error| error.to_string())?
}

#[tauri::command]
async fn disconnect_steam_library(app: AppHandle) -> Result<(), String> {
    let database = database_path(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = STEAM_SYNC_LOCK.lock().map_err(|_| "The Steam connection is busy.")?;
        steam_sync::disconnect()?;
        let connection = data::connect(&database)?;
        connection.execute_batch("BEGIN IMMEDIATE; DELETE FROM steam_owned_cache; DELETE FROM steam_achievement_opt_in;
            DELETE FROM steam_achievement_cache; COMMIT;").map_err(|error| error.to_string())?;
        STEAM_ACHIEVEMENT_REVISION.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }).await.map_err(|error| error.to_string())?
}

fn steam_achievements_allowed(connection: &rusqlite::Connection, account: &str) -> rusqlite::Result<bool> {
    connection.query_row("SELECT EXISTS(SELECT 1 FROM steam_achievement_opt_in WHERE account = ?1)", [account], |row| row.get(0))
}

#[tauri::command]
async fn steam_achievements_enabled(app: AppHandle) -> Result<bool, String> {
    let database = database_path(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = STEAM_SYNC_LOCK.lock().map_err(|_| "The Steam connection is busy.")?;
        let Some(account) = steam_sync::account()? else { return Ok(false) };
        steam_achievements_allowed(&data::connect(&database)?, &account).map_err(|error| error.to_string())
    }).await.map_err(|error| error.to_string())?
}

#[tauri::command]
async fn set_steam_achievements_enabled(app: AppHandle, enabled: bool) -> Result<(), String> {
    let database = database_path(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = STEAM_SYNC_LOCK.lock().map_err(|_| "The Steam connection is busy.")?;
        let connection = data::connect(&database)?;
        if enabled {
            let account = steam_sync::account()?.ok_or("Connect Steam in Settings → Platforms first.")?;
            connection.execute("INSERT OR REPLACE INTO steam_achievement_opt_in VALUES (1, ?1)", [&account])
        } else {
            connection.execute("DELETE FROM steam_achievement_opt_in", [])
        }.map_err(|error| error.to_string())?;
        STEAM_ACHIEVEMENT_REVISION.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }).await.map_err(|error| error.to_string())?
}

#[derive(serde::Serialize)]
struct SteamAchievementProgress {
    updated_at: i64,
    entries: Vec<steam_sync::Achievement>,
}

#[derive(serde::Serialize)]
struct AchievementGame {
    app_id: u32,
    updated_at: i64,
    earned: usize,
    total: usize,
}

#[derive(serde::Serialize)]
struct RecentAchievement {
    app_id: u32,
    achievement: steam_sync::Achievement,
}

#[derive(Default, serde::Serialize)]
struct AchievementOverview {
    enabled: bool,
    games: Vec<AchievementGame>,
    recent: Vec<RecentAchievement>,
}

#[tauri::command]
async fn steam_achievement_overview(app: AppHandle) -> Result<AchievementOverview, String> {
    let database = database_path(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let connection = data::connect(&database)?;
        let Some(account) = steam_sync::account()? else { return Ok(AchievementOverview::default()) };
        if !steam_achievements_allowed(&connection, &account).map_err(|error| error.to_string())? {
            return Ok(AchievementOverview::default());
        }
        let mut overview = AchievementOverview { enabled: true, ..Default::default() };
        let mut query = connection.prepare("SELECT app_id, updated_at, entries FROM steam_achievement_cache WHERE account = ?1")
            .map_err(|error| error.to_string())?;
        let mut rows = query.query([&account]).map_err(|error| error.to_string())?;
        while let Some(row) = rows.next().map_err(|error| error.to_string())? {
            let app_id = row.get(0).map_err(|error| error.to_string())?;
            let updated_at = row.get(1).map_err(|error| error.to_string())?;
            let json: String = row.get(2).map_err(|error| error.to_string())?;
            let Ok(entries) = serde_json::from_str::<Vec<steam_sync::Achievement>>(&json) else { continue };
            let earned = entries.iter().filter(|entry| entry.achieved == 1).count();
            overview.games.push(AchievementGame { app_id, updated_at, earned, total: entries.len() });
            overview.recent.extend(entries.into_iter().filter(|entry| entry.achieved == 1 && entry.unlocktime > 0)
                .map(|achievement| RecentAchievement { app_id, achievement }));
        }
        overview.recent.sort_unstable_by_key(|entry| std::cmp::Reverse(entry.achievement.unlocktime));
        overview.recent.truncate(16);
        Ok(overview)
    }).await.map_err(|error| error.to_string())?
}

#[tauri::command]
async fn steam_achievement_progress(app: AppHandle, app_id: u32, refresh: bool) -> Result<Option<SteamAchievementProgress>, String> {
    if app_id == 0 { return Err("Invalid Steam app ID.".into()); }
    let database = database_path(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let guard = STEAM_SYNC_LOCK.lock().map_err(|_| "The Steam connection is busy.")?;
        let connection = data::connect(&database)?;
        let Some(account) = steam_sync::account()? else { return Err("Connect Steam in Settings → Platforms first.".into()) };
        if !steam_achievements_allowed(&connection, &account).map_err(|error| error.to_string())? {
            return Err("Enable Steam achievements in Settings → Platforms to view progress.".into());
        }
        if !refresh {
            let cached: Option<(i64, String)> = connection.query_row(
                "SELECT updated_at, entries FROM steam_achievement_cache WHERE account = ?1 AND app_id = ?2", (&account, app_id),
                |row| Ok((row.get(0)?, row.get(1)?)),
            ).optional().map_err(|error| error.to_string())?;
            return cached.map(|(updated_at, json)| {
                let entries = serde_json::from_str(&json).map_err(|_| "The cached achievements are unreadable. Refresh from Steam to replace them.")?;
                Ok(SteamAchievementProgress { updated_at, entries })
            }).transpose();
        }
        let (_, key) = steam_sync::credentials(Some(account.clone()), None)?;
        let revision = STEAM_ACHIEVEMENT_REVISION.load(Ordering::Relaxed);
        drop(guard);
        let entries = steam_sync::fetch_achievements(&account, &key, app_id)?;
        let json = serde_json::to_string(&entries).map_err(|_| "Could not prepare achievements for local caching.")?;
        let updated_at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
        let _guard = STEAM_SYNC_LOCK.lock().map_err(|_| "The Steam connection is busy.")?;
        if revision != STEAM_ACHIEVEMENT_REVISION.load(Ordering::Relaxed) {
            return Err("Steam settings or the achievement cache changed during the request. Refresh to try again.".into());
        }
        connection.execute("INSERT OR REPLACE INTO steam_achievement_cache (account, app_id, updated_at, entries) VALUES (?1, ?2, ?3, ?4)",
            (&account, app_id, updated_at, &json)).map_err(|error| error.to_string())?;
        Ok(Some(SteamAchievementProgress { updated_at, entries }))
    }).await.map_err(|error| error.to_string())?
}

fn merge_steam_ownership(connection: &rusqlite::Connection, games: &mut Vec<Game>) -> Result<(), String> {
    let Some(account) = steam_sync::account()? else { return Ok(()) };
    let cached = connection.query_row("SELECT games FROM steam_owned_cache WHERE account = ?1", [&account], |row| row.get::<_, String>(0))
        .optional().map_err(|error| error.to_string())?;
    let Some(cached) = cached else { return Ok(()) };
    let owned = serde_json::from_str::<Vec<steam_sync::OwnedGame>>(&cached).map_err(|_| "Steam library cache is invalid.")?;
    let mut existing: std::collections::BTreeSet<_> = games.iter().map(|game| game.id).collect();
    for game in games.iter_mut() {
        if game.source == "Steam" {
            game.owned = u32::try_from(game.id).ok().is_some_and(|id| owned.iter().any(|owned| owned.appid == id));
        }
    }
    games.extend(owned.into_iter().filter(|item| existing.insert(i64::from(item.appid))).map(|item| Game {
        id: i64::from(item.appid), name: item.name, library: PathBuf::new(), source: "Steam",
        available: false, installation: None, size_bytes: None, owned: true, installing: false,
    }));
    Ok(())
}

#[tauri::command]
async fn discover_games(app: AppHandle) -> Result<LibraryScan, String> {
    let db = database_path(&app)?;
    let local_data = app.path().local_data_dir().map_err(|error| error.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        let mut scan = LibraryScan { games: Vec::new(), warnings: Vec::new() };
        if steam_executable().is_ok() {
            match read_steam_games() {
                Ok(games) => scan.games.extend(games),
                Err(error) => scan.warnings.push(format!("Steam: {error}")),
            }
        }
        let connection = match data::connect(&db) {
            Ok(connection) => connection,
            Err(error) => {
                scan.warnings.push(format!("Local library: {error}"));
                return scan;
            }
        };
        match epic::installed(&local_data) {
            Ok(games) => {
                for game in games.into_values() {
                    match data::register_external(&connection, &game.key, None, None) {
                        Ok(id) => scan.games.push(Game {
                            id, name: game.name, installation: Some(game.location.clone()),
                            library: game.location, source: "Epic", available: true, size_bytes: None, owned: false, installing: false,
                        }),
                        Err(error) => {
                            scan.warnings.push(format!("Epic library: {error}"));
                            break;
                        }
                    }
                }
            }
            Err(error) => scan.warnings.push(error),
        }
        match riot::installed() {
            Ok(games) => {
                for riot in games.into_values() {
                    if let Some(game) = scan.games.iter_mut().find(|entry| entry.source == "Epic" && riot.matches_epic(&entry.name)) {
                        // Reuse the Epic entry so existing covers, favourites and collection memberships still apply.
                        game.source = "Riot";
                        game.library = riot.location;
                        game.installation = Some(game.library.clone());
                        game.name = riot.name.into();
                        continue;
                    }
                    match data::register_external(&connection, &riot.key, None, None) {
                        Ok(id) => scan.games.push(Game {
                            id, name: riot.name.into(), installation: Some(riot.location.clone()),
                            library: riot.location, source: "Riot", available: true, size_bytes: None, owned: false, installing: false,
                        }),
                        Err(error) => {
                            scan.warnings.push(format!("Riot library: {error}"));
                            break;
                        }
                    }
                }
            }
            Err(error) => scan.warnings.push(error),
        }
        match data::standalone_games(&connection) {
            Ok(games) => scan.games.extend(games.into_iter().map(|(id, name, executable)| {
                let path = PathBuf::from(executable);
                let available = path.is_file();
                Game { id, name, available, installation: available.then(|| path.clone()),
                    library: path, source: "Standalone", size_bytes: None, owned: false, installing: false }
            })),
            Err(error) => scan.warnings.push(format!("Standalone library: {error}")),
        }
        let adapters = launchers::scan(true);
        scan.warnings.extend(adapters.warnings);
        if let Ok(mut artwork) = app.state::<Mutex<AdapterArtwork>>().lock() {
            artwork.0 = adapters.entries.values().filter_map(|entry|
                entry.artwork.clone().map(|path| (entry.key.clone(), path))
            ).collect();
        }
        for entry in adapters.entries.into_values() {
            let available = entry.available();
            match data::register_external(&connection, &entry.key, None, None) {
                Ok(id) => scan.games.push(Game {
                    id, name: entry.name, installation: Some(entry.location.clone()),
                    library: entry.location, source: entry.source, available, size_bytes: None, owned: false, installing: false,
                }),
                Err(error) => scan.warnings.push(format!("{} library: {error}", entry.source)),
            }
        }
        if let Err(error) = merge_steam_ownership(&connection, &mut scan.games) { scan.warnings.push(error); }
        let tracker = app.state::<Arc<monitor::Monitor>>();
        if let Ok(options) = read_library_options(&connection) {
            tracker.enabled.store(options.tracking, Ordering::Relaxed);
        }
        tracker.replace_targets(scan.games.iter().filter_map(|game| {
            game.installation.clone().map(|path| if game.source == "Lunar Client" { monitor::Target::lunar(game.id, path) } else { monitor::Target::new(game.id, path, game.source == "Standalone") })
        }).collect());
        scan
    }).await.map_err(|error| error.to_string())
}

fn game_executable(path: &Path) -> Result<PathBuf, String> {
    let resolved = fs::canonicalize(path).map_err(|error| format!("Game executable is unavailable: {error}"))?;
    if !resolved.is_file() || !resolved.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| ext.eq_ignore_ascii_case("exe")) {
        return Err("Choose a Windows .exe file.".into());
    }
    Ok(resolved)
}

#[tauri::command]
async fn add_standalone_game(app: AppHandle, name: String) -> Result<bool, String> {
    let name = name.trim().to_owned();
    if name.is_empty() || name.chars().count() > 100 || name.chars().any(char::is_control) {
        return Err("Enter a game name from 1 to 100 characters.".into());
    }
    let selected = rfd::AsyncFileDialog::new()
        .set_title("Choose a standalone game executable")
        .add_filter("Windows executable", &["exe"])
        .pick_file().await;
    let Some(file) = selected else { return Ok(false) };
    let executable = game_executable(file.path())?;
    let path = executable.to_str().ok_or("The executable path could not be represented as text.")?.to_owned();
    let key = format!("standalone:{path}");
    with_database(app, move |connection| {
        data::register_external(connection, &key, Some(&name), Some(&path))
    }).await?;
    Ok(true)
}

#[tauri::command]
async fn remove_standalone_game(app: AppHandle, app_id: i64) -> Result<(), String> {
    if with_database(app, move |connection| data::remove_standalone_game(connection, app_id)).await? {
        Ok(())
    } else {
        Err("Only manually added games can be removed from the library.".into())
    }
}

fn read_cover(cache: &Path, app_id: u32) -> Option<Vec<u8>> {
    read_steam_art(cache, app_id, &[
        "library_600x900_2x.jpg",
        "library_600x900.jpg",
        "library_capsule.jpg",
        "library_header.jpg",
        "header.jpg",
    ], false)
}

fn read_steam_art(cache: &Path, app_id: u32, names: &[&str], banner: bool) -> Option<Vec<u8>> {
    let max_bytes = if banner { 8 * 1024 * 1024 } else { 2 * 1024 * 1024 };
    let app_folder = cache.join(app_id.to_string());
    let mut folders = vec![app_folder.clone()];
    if let Ok(entries) = fs::read_dir(app_folder) {
        folders.extend(entries.take(64).flatten().filter_map(|entry| {
            let name = entry.file_name();
            let hash = name.to_str()?;
            (matches!(hash.len(), 40 | 64) && hash.bytes().all(|byte| byte.is_ascii_hexdigit()))
                .then(|| entry.path())
        }));
    }
    let root = fs::canonicalize(cache).ok()?;
    let mut candidates = names.iter().flat_map(|name| {
        std::iter::once(cache.join(format!("{app_id}_{name}")))
            .chain(folders.iter().map(move |folder| folder.join(name)))
    });
    candidates.find_map(|candidate| {
        let path = fs::canonicalize(candidate).ok()?;
        if !path.starts_with(&root) || !fs::metadata(&path).ok()?.is_file() {
            return None;
        }
        let mut bytes = Vec::new();
        fs::File::open(path).ok()?.take(max_bytes + 1).read_to_end(&mut bytes).ok()?;
        if bytes.len() as u64 > max_bytes || !bytes.starts_with(&[0xff, 0xd8, 0xff]) { return None; }
        if banner && !is_landscape_jpeg(&bytes) { return None; }
        Some(bytes)
    })
}

#[tauri::command]
async fn game_artwork(app: AppHandle, app_id: i64, thumbnail: Option<bool>) -> Result<tauri::ipc::Response, String> {
    if thumbnail == Some(true) {
        if let Ok(Some(bytes)) = with_database(app.clone(), move |connection|
            data::additional_artwork(connection, app_id, "icon")
        ).await {
            return Ok(tauri::ipc::Response::new(bytes));
        }
    }
    if let Ok(Some(bytes)) = with_database(app.clone(), move |connection| data::custom_cover(connection, app_id)).await {
        return Ok(tauri::ipc::Response::new(bytes));
    }
    let Ok(steam_id) = u32::try_from(app_id) else {
        let local_data = app.path().local_data_dir().map_err(|error| error.to_string())?;
        let (key, executable) = with_database(app.clone(), move |connection| data::external_game(connection, app_id)).await?;
        let cached_artwork = app.state::<Mutex<AdapterArtwork>>().lock().ok()
            .and_then(|artwork| artwork.0.get(&key).cloned());
        let bytes = tauri::async_runtime::spawn_blocking(move || {
            if let Some(executable) = executable { return riot::icon_png(Path::new(&executable)); }
            if key.starts_with("epic:") {
                if let Some(bytes) = epic::cached_cover(&local_data, &key) {
                    return Some(bytes);
                }
                let epic = epic::installed(&local_data).ok()?.remove(&key)?;
                let riot = riot::installed().ok()?.into_values().find(|game| game.matches_epic(&epic.name))?;
                return riot::icon_png(&riot.executable);
            }
            if key.starts_with("riot:") {
                let game = riot::installed().ok()?.remove(&key)?;
                return riot::icon_png(&game.executable);
            }
            launchers::artwork(cached_artwork.as_deref()?)
        })
            .await.map_err(|error| error.to_string())?;
        return Ok(tauri::ipc::Response::new(bytes.unwrap_or_default()));
    };
    tauri::async_runtime::spawn_blocking(move || {
        let executable = steam_executable()?;
        let root = executable.parent().ok_or("Steam installation path is invalid.")?;
        let cache = root.join("appcache").join("librarycache");
        Ok(tauri::ipc::Response::new(read_cover(&cache, steam_id).unwrap_or_default()))
    }).await.map_err(|error| error.to_string())?
}

#[tauri::command]
async fn game_banner(app: AppHandle, app_id: i64) -> Result<tauri::ipc::Response, String> {
    let custom = with_database(app.clone(), move |connection| data::custom_banner(connection, app_id)).await?;
    if let Some(bytes) = custom {
        return Ok(tauri::ipc::Response::new(bytes));
    }
    let image = if let Ok(steam_id) = u32::try_from(app_id) {
        tauri::async_runtime::spawn_blocking(move || {
            let executable = steam_executable().ok()?;
            let cache = executable.parent()?.join("appcache").join("librarycache");
            read_steam_art(&cache, steam_id, &["library_hero_2x.jpg", "library_hero.jpg", "library_header.jpg", "header.jpg"], true)
        }).await.map_err(|error| error.to_string())?
    } else {
        let local_data = app.path().local_data_dir().map_err(|error| error.to_string())?;
        let (key, _) = with_database(app, move |connection| data::external_game(connection, app_id)).await?;
        tauri::async_runtime::spawn_blocking(move || epic::cached_banner(&local_data, &key))
            .await.map_err(|error| error.to_string())?
    };
    Ok(tauri::ipc::Response::new(image.unwrap_or_default()))
}

#[tauri::command]
async fn recent_game_seconds(app: AppHandle, app_id: i64) -> Result<i64, String> {
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH).map_err(|error| error.to_string())?.as_secs() as i64 - 14 * 86_400;
    with_live_playtime(app, move |connection| data::game_seconds_since(connection, app_id, since)).await
}

fn is_landscape_jpeg(bytes: &[u8]) -> bool {
    let mut decoder = jpeg_decoder::Decoder::new(bytes);
    decoder.read_info().is_ok() && decoder.info().is_some_and(|info| info.width > info.height)
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ArtKind { Hero, Logo, Icon, Hover }

impl ArtKind {
    fn specification(self) -> (&'static str, u32, u32, bool) {
        match self {
            Self::Hero => ("hero", 1920, 1080, false),
            Self::Logo => ("logo", 600, 260, true),
            Self::Icon => ("icon", 256, 256, true),
            Self::Hover => ("hover", 600, 900, false),
        }
    }
}

#[tauri::command]
async fn game_art_types(app: AppHandle, app_id: i64) -> Result<Vec<String>, String> {
    with_database(app, move |connection| {
        let mut kinds = data::artwork_types(connection, app_id)?;
        if kinds.iter().any(|kind| kind == "landscape") {
            kinds.retain(|kind| kind != "landscape");
            if !kinds.iter().any(|kind| kind == "hero") { kinds.push("hero".into()); }
        }
        Ok(kinds)
    }).await
}

#[tauri::command]
async fn get_game_art(app: AppHandle, app_id: i64, kind: ArtKind) -> Result<tauri::ipc::Response, String> {
    let name = kind.specification().0;
    let bytes = with_database(app, move |connection| {
        if name == "hero" { data::custom_banner(connection, app_id) }
        else { data::additional_artwork(connection, app_id, name) }
    }).await?;
    Ok(tauri::ipc::Response::new(bytes.unwrap_or_default()))
}

fn validate_artwork(bytes: &[u8], width: u32, height: u32, transparent: bool) -> Result<(), &'static str> {
    const MAX_BYTES: usize = 2 * 1024 * 1024;
    if bytes.len() > MAX_BYTES { return Err("Artwork exceeds 2 MiB."); }
    if transparent {
        let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        decoder.set_limits(png::Limits { bytes: 8 * 1024 * 1024 });
        let mut reader = decoder.read_info().map_err(|_| "Invalid PNG artwork.")?;
        if (reader.info().width, reader.info().height) != (width, height) {
            return Err("The PNG has the wrong artwork dimensions.");
        }
        let mut output = vec![0; reader.output_buffer_size().ok_or("Oversized PNG artwork.")?];
        reader.next_frame(&mut output).map_err(|_| "Invalid PNG artwork.")?;
    } else {
        let mut decoder = jpeg_decoder::Decoder::new(bytes);
        decoder.set_max_decoding_buffer_size((width * height * 4) as usize);
        decoder.read_info().map_err(|_| "Invalid JPEG artwork.")?;
        if !decoder.info().is_some_and(|info| u32::from(info.width) == width && u32::from(info.height) == height) {
            return Err("The JPEG has the wrong artwork dimensions.");
        }
        decoder.decode().map_err(|_| "Invalid JPEG artwork.")?;
    }
    Ok(())
}

#[tauri::command]
async fn save_game_art(app: AppHandle, app_id: i64, kind: ArtKind, bytes: Option<Vec<u8>>) -> Result<(), String> {
    let (name, width, height, transparent) = kind.specification();
    let bytes = tauri::async_runtime::spawn_blocking(move || {
        if let Some(image) = bytes.as_deref() { validate_artwork(image, width, height, transparent)?; }
        Ok::<_, &'static str>(bytes)
    }).await.map_err(|error| error.to_string())??;
    with_database(app, move |connection| {
        if name == "hero" && bytes.is_none() { data::clear_custom_banner(connection, app_id) }
        else { data::save_additional_artwork(connection, app_id, name, bytes) }
    }).await
}

const ARTWORK_PACK_LIMIT: u64 = 20 * 1024 * 1024;

#[derive(Deserialize, Serialize)]
struct ArtworkPack {
    version: u32,
    images: BTreeMap<String, String>,
}

fn read_artwork_pack(path: &Path) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut input = Vec::new();
    fs::File::open(path).and_then(|file| file.take(ARTWORK_PACK_LIMIT + 1).read_to_end(&mut input))
        .map_err(|error| error.to_string())?;
    if input.len() as u64 > ARTWORK_PACK_LIMIT { return Err("Artwork pack exceeds 20 MiB.".into()); }
    let pack: ArtworkPack = serde_json::from_slice(&input).map_err(|_| "Invalid NYX artwork pack.")?;
    if pack.version != 1 || pack.images.is_empty() || pack.images.len() > 6 {
        return Err("Unsupported NYX artwork pack format.".into());
    }
    pack.images.into_iter().map(|(name, encoded)| {
        let (width, height, transparent) = match name.as_str() {
            "cover" => (600, 900, false),
            "hero" => (1920, 1080, false),
            "landscape" => (920, 430, false),
            "logo" => (600, 260, true),
            "icon" => (256, 256, true),
            "hover" => (600, 900, false),
            _ => return Err("Unknown artwork type in pack.".into()),
        };
        let bytes = STANDARD.decode(encoded).map_err(|_| "Invalid artwork encoding.")?;
        if name == "cover" && bytes.len() > 512 * 1024 { return Err("Cover exceeds 512 KiB.".into()); }
        validate_artwork(&bytes, width, height, transparent)?;
        Ok((name, bytes))
    }).collect()
}

#[tauri::command]
async fn export_game_art(app: AppHandle, app_id: i64) -> Result<bool, String> {
    let images = with_database(app, move |connection| {
        let mut images = BTreeMap::new();
        if let Some(bytes) = data::custom_cover(connection, app_id)? {
            images.insert("cover".into(), STANDARD.encode(bytes));
        }
        for kind in data::artwork_types(connection, app_id)? {
            if let Some(bytes) = data::additional_artwork(connection, app_id, &kind)? {
                images.insert(kind, STANDARD.encode(bytes));
            }
        }
        Ok(images)
    }).await?;
    if images.is_empty() { return Err("There is no custom artwork to export.".into()); }
    let selected = rfd::AsyncFileDialog::new().set_title("Export NYX artwork")
        .set_file_name("nyx-artwork.nyxart").add_filter("NYX artwork pack", &["nyxart"]).save_file().await;
    let Some(file) = selected else { return Ok(false) };
    let path = file.path().to_owned();
    tauri::async_runtime::spawn_blocking(move || {
        let bytes = serde_json::to_vec(&ArtworkPack { version: 1, images }).map_err(|error| error.to_string())?;
        let mut output = fs::OpenOptions::new().write(true).create_new(true).open(&path)
            .map_err(|error| error.to_string())?;
        if let Err(error) = output.write_all(&bytes).and_then(|()| output.sync_all()) {
            drop(output);
            let _ = fs::remove_file(path);
            return Err(error.to_string());
        }
        Ok(true)
    }).await.map_err(|error| error.to_string())?
}

#[tauri::command]
async fn import_game_art(app: AppHandle, app_id: i64) -> Result<bool, String> {
    let selected = rfd::AsyncFileDialog::new().set_title("Import NYX artwork")
        .add_filter("NYX artwork pack", &["nyxart"]).pick_file().await;
    let Some(file) = selected else { return Ok(false) };
    let path = file.path().to_owned();
    let images = tauri::async_runtime::spawn_blocking(move || read_artwork_pack(&path))
        .await.map_err(|error| error.to_string())??;
    with_database(app, move |connection| data::import_artwork(connection, app_id, images)).await?;
    Ok(true)
}

#[tauri::command]
async fn reset_game_art(app: AppHandle, app_id: i64) -> Result<(), String> {
    with_database(app, move |connection| data::reset_artwork(connection, app_id)).await
}

#[tauri::command]
async fn custom_cover_ids(app: AppHandle) -> Result<Vec<i64>, String> {
    with_database(app, |connection| data::custom_cover_ids(connection)).await
}

#[tauri::command]
async fn set_custom_cover(app: AppHandle, app_id: i64, jpeg: Option<Vec<u8>>) -> Result<(), String> {
    if let Some(bytes) = jpeg.as_ref() {
        if bytes.len() > 512 * 1024 {
            return Err("The cropped cover exceeds 512 KiB.".into());
        }
        tauri::async_runtime::spawn_blocking({
            let bytes = bytes.clone();
            move || {
                let mut decoder = jpeg_decoder::Decoder::new(bytes.as_slice());
                decoder.set_max_decoding_buffer_size(600 * 900 * 4);
                decoder.read_info().map_err(|_| "Invalid JPEG cover.")?;
                if !decoder.info().is_some_and(|info| info.width == 600 && info.height == 900) {
                    return Err("The cover must be 600 × 900 pixels.");
                }
                decoder.decode().map_err(|_| "Invalid JPEG cover.")?;
                Ok(())
            }
        }).await.map_err(|error| error.to_string())??;
    }
    with_database(app, move |connection| data::set_custom_cover(connection, app_id, jpeg)).await
}

#[tauri::command]
async fn game_collections(app: AppHandle) -> Result<Vec<data::Collection>, String> {
    with_database(app, |connection| data::collections(connection)).await
}

#[tauri::command]
async fn library_shelves(app: AppHandle) -> Result<Vec<data::Shelf>, String> {
    with_database(app, |connection| data::shelves(connection)).await
}

#[tauri::command]
async fn sidebar_order(app: AppHandle) -> Result<Vec<i64>, String> {
    with_database(app, |connection| data::sidebar_order(connection)).await
}

#[tauri::command]
async fn save_sidebar_order(app: AppHandle, order: Vec<i64>) -> Result<(), String> {
    with_database(app, move |connection| data::save_sidebar_order(connection, &order)).await
}

#[tauri::command]
async fn change_collection(app: AppHandle, change: data::CollectionChange) -> Result<Vec<data::Collection>, String> {
    if let data::CollectionChange::Create { name } | data::CollectionChange::Rename { name, .. } = &change {
        if name.trim().is_empty() || name.trim().chars().count() > 60 || name.chars().any(char::is_control) {
            return Err("Enter a collection name from 1 to 60 characters.".into());
        }
    }
    if let data::CollectionChange::Style { color, icon, .. } = &change {
        if !matches!(color.as_str(), "violet" | "blue" | "green" | "amber" | "pink" | "gray")
            || !matches!(icon.as_str(), "folder" | "star" | "heart" | "bolt" | "moon") {
            return Err("Invalid collection style.".into());
        }
    }
    with_database(app, move |connection| data::change_collection(connection, change)).await
}

#[tauri::command]
async fn stop_game(app: AppHandle, app_id: i64, force: bool) -> Result<(), String> {
    let monitor = app.state::<Arc<monitor::Monitor>>().inner().clone();
    tauri::async_runtime::spawn_blocking(move || monitor.stop_game(app_id, force))
        .await.map_err(|error| error.to_string())?
}

#[tauri::command]
async fn install_game(client: launchers::InstallClient, game_reference: Option<String>) -> Result<launchers::InstallHandoff, String> {
    tauri::async_runtime::spawn_blocking(move || launchers::install_handoff(client, game_reference.as_deref()))
        .await.map_err(|error| error.to_string())?
}

#[tauri::command]
async fn launch_game(app: AppHandle, app_id: i64) -> Result<Option<String>, String> {
    let db = database_path(&app)?;
    let local_data = app.path().local_data_dir().map_err(|error| error.to_string())?;
    let result = tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
        if u32::try_from(app_id).is_ok() {
            if !read_steam_games()?.iter().any(|game| game.id == app_id && game.available) {
                return Err("This app ID is absent from the readable Steam manifests.".into());
            }
            return Command::new(steam_executable()?)
                .args(["-applaunch", &app_id.to_string()])
                .spawn().map(|_| ()).map_err(|error| error.to_string());
        }
        let connection = data::connect(&db)?;
        let (key, executable) = data::external_game(&connection, app_id).map_err(|error| error.to_string())?;
        if let Some(path) = executable {
            let path = game_executable(Path::new(&path))?;
            let directory = path.parent().ok_or("The game folder is unavailable.")?;
            let args = data::standalone_args(&connection, app_id).map_err(|error| error.to_string())?;
            return Command::new(&path).current_dir(directory).args(args).spawn().map(|_| ()).map_err(|error| error.to_string());
        }
        if key.starts_with("riot:") {
            return riot::installed()?.remove(&key)
                .ok_or("This game is absent from Riot Client's current installation records.")?.launch();
        }
        if !key.starts_with("epic:") {
            return launchers::scan(key.starts_with("xbox:")).entries.remove(&key)
                .ok_or("This game is absent from its client's current Windows installation records.")?.launch();
        }
        let epic = epic::installed(&local_data)?.remove(&key)
            .ok_or("This game is absent from the current Epic installation manifests.")?;
        if let Ok(games) = riot::installed() {
            if let Some(game) = games.into_values().find(|game| game.matches_epic(&epic.name)) {
                return game.launch();
            }
        }
        epic::launch(&key)
    }).await.map_err(|error| error.to_string())?;
    let handed_off = result.is_ok();
    let log = with_database(app, move |connection| data::record_launch(connection, app_id, handed_off)).await;
    result.map(|()| log.err())
}

#[tauri::command]
async fn inspect_system() -> Result<Snapshot, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let mut system = System::new();
        system.refresh_processes(ProcessesToUpdate::All, true);
        let drives = Disks::new_with_refreshed_list().iter().map(|disk| Drive {
            mount: disk.mount_point().display().to_string(),
            available: disk.available_space(),
            total: disk.total_space(),
        }).collect();
        Snapshot { drives, process_count: system.processes().len() }
    }).await.map_err(|error| error.to_string())
}

#[tauri::command]
async fn pick_storage_folder() -> Option<PathBuf> {
    rfd::AsyncFileDialog::new().set_title("Select a folder to scan")
        .pick_folder().await.map(|folder| folder.path().to_path_buf())
}

#[tauri::command]
fn start_storage_scan(explorer: tauri::State<'_, storage_explorer::Explorer>, root: PathBuf) -> Result<u64, String> {
    explorer.start(root)
}

#[tauri::command]
fn storage_scan_status(explorer: tauri::State<'_, storage_explorer::Explorer>) -> Result<Option<storage_explorer::Snapshot>, String> {
    explorer.current()
}

#[tauri::command]
fn cancel_storage_scan(explorer: tauri::State<'_, storage_explorer::Explorer>, id: u64) -> Result<(), String> {
    explorer.cancel(id)
}

#[tauri::command]
async fn storage_scan_folders(app: AppHandle, id: u64, parent: usize, sort: storage_explorer::Sort, descending: bool, offset: usize)
    -> Result<storage_explorer::FolderPage, String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<storage_explorer::Explorer>().folders(id, parent, sort, descending, offset)
    }).await.map_err(|error| error.to_string())?
}

#[tauri::command]
async fn scan_cleanup_review(app: AppHandle, compare_duplicates: bool) -> Result<cleanup_review::Report, String> {
    let local = app.path().local_data_dir().map_err(|error| error.to_string())?;
    let downloads = app.path().download_dir().ok();
    let windows = std::env::var_os("SystemRoot").map(PathBuf::from)
        .filter(|path| path.is_absolute()).ok_or("Could not identify the Windows system folder.")?;
    tauri::async_runtime::spawn_blocking(move || {
        let mut report = app.state::<cleanup_review::CleanupReview>().scan(
            &local, &windows, downloads.as_deref(), compare_duplicates,
        )?;
        report.include_recycle_bins();
        Ok(report)
    }).await.map_err(|error| error.to_string())?
}

#[tauri::command]
fn cleanup_review_entries(review: tauri::State<'_, cleanup_review::CleanupReview>, group: String, offset: usize)
    -> Result<cleanup_review::EntryPage, String> {
    review.entries(&group, offset)
}

#[tauri::command]
async fn prepare_cleanup(app: AppHandle, scan_id: u64, selected: Vec<cleanup_review::Selection>) -> Result<cleanup_review::Preview, String> {
    tauri::async_runtime::spawn_blocking(move || app.state::<cleanup_review::CleanupReview>().prepare(scan_id, selected))
        .await.map_err(|error| error.to_string())?
}

#[tauri::command]
async fn apply_cleanup(app: AppHandle, id: u64, mode: cleanup_review::Removal, confirmation: Option<String>)
    -> Result<cleanup_review::CleanupOutcome, String> {
    tauri::async_runtime::spawn_blocking(move || app.state::<cleanup_review::CleanupReview>().remove(id, mode, confirmation.as_deref()))
        .await.map_err(|error| error.to_string())?
}

#[tauri::command]
fn discard_cleanup(review: tauri::State<'_, cleanup_review::CleanupReview>, id: u64) -> Result<(), String> {
    review.discard(id)
}

#[tauri::command]
fn drag_title_bar(window: tauri::WebviewWindow) -> Result<(), String> {
    use windows_sys::Win32::{
        Foundation::{POINT, RECT},
        UI::{Input::KeyboardAndMouse::{GetAsyncKeyState, ReleaseCapture, VK_LBUTTON},
            WindowsAndMessaging::{GetCursorPos, GetWindowRect, IsZoomed, PostMessageW, SetWindowPos, ShowWindow,
                HTCAPTION, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SW_RESTORE, WM_NCLBUTTONDOWN}},
    };
    if window.label() != "main" { return Err("Drag the main NYX window.".into()); }
    let owner = window.clone();
    window.run_on_main_thread(move || {
        let Ok(handle) = owner.hwnd() else { return };
        unsafe {
            if GetAsyncKeyState(VK_LBUTTON as i32) >= 0 { return; }
            let mut cursor = POINT::default();
            if GetCursorPos(&mut cursor) == 0 { return; }
            ReleaseCapture();
            if IsZoomed(handle.0) != 0 {
                let mut maximized = RECT::default();
                if GetWindowRect(handle.0, &mut maximized) == 0 { return; }
                let width = (maximized.right - maximized.left).max(1);
                let ratio = ((cursor.x - maximized.left) as f64 / width as f64).clamp(0.0, 1.0);
                let caption_offset = (cursor.y - maximized.top).clamp(6, 22);
                ShowWindow(handle.0, SW_RESTORE);
                let mut restored = RECT::default();
                if GetWindowRect(handle.0, &mut restored) == 0 { return; }
                let anchor = ((restored.right - restored.left) as f64 * ratio).round() as i32;
                SetWindowPos(handle.0, std::ptr::null_mut(), cursor.x - anchor, cursor.y - caption_offset,
                    0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
            }
            // WM_NCLBUTTONDOWN expects two signed screen coordinates packed in LPARAM.
            let point = (cursor.x as u16 as u32) | ((cursor.y as u16 as u32) << 16);
            PostMessageW(handle.0, WM_NCLBUTTONDOWN, HTCAPTION as usize, point as isize);
        }
    }).map_err(|error| error.to_string())
}

fn theme_title_bar(window: &tauri::WebviewWindow) {
    use windows_sys::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR,
    };
    let Ok(handle) = window.hwnd() else { return };
    for (attribute, color) in [
        (DWMWA_CAPTION_COLOR, 0x001c1311_u32),
        (DWMWA_TEXT_COLOR, 0x00fff3f5_u32),
        (DWMWA_BORDER_COLOR, 0x003a2827_u32),
    ] {
        // The handle is owned by Tauri and the color is a Windows COLORREF.
        unsafe {
            DwmSetWindowAttribute(handle.0, attribute as u32, (&color as *const u32).cast(), 4);
        }
    }
}

fn restore_window(app: &AppHandle) {
    static RESTORE: Mutex<()> = Mutex::new(());
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let Ok(_restore) = RESTORE.try_lock() else { return };
        let result = if let Some(window) = app.get_webview_window("main") {
            window.show().and_then(|()| window.unminimize()).and_then(|()| window.set_focus())
        } else {
            WebviewWindowBuilder::from_config(&app, &app.config().app.windows[0])
                .and_then(|builder| builder.build())
                .and_then(|window| { theme_title_bar(&window); window.show()?; window.set_focus() })
        };
        if let Err(error) = result {
            eprintln!("Could not open NYX: {error}");
        }
    });
}

#[derive(Clone, Copy, serde::Deserialize, serde::Serialize)]
struct GeneralSettings {
    start_in_tray: bool,
    close_to_tray: bool,
    start_with_windows: bool,
}

impl Default for GeneralSettings {
    fn default() -> Self { Self { start_in_tray: false, close_to_tray: true, start_with_windows: false } }
}

const WINDOWS_RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

fn read_general_settings(connection: &rusqlite::Connection) -> rusqlite::Result<GeneralSettings> {
    connection.query_row("SELECT start_in_tray, close_to_tray FROM preferences WHERE id = 1", [], |row| Ok(GeneralSettings {
        start_in_tray: row.get(0)?, close_to_tray: row.get(1)?, start_with_windows: false,
    }))
}

#[tauri::command]
async fn general_settings(app: AppHandle) -> Result<GeneralSettings, String> {
    let mut settings = with_database(app, |connection| read_general_settings(connection)).await?;
    settings.start_with_windows = RegKey::predef(HKEY_CURRENT_USER).open_subkey(WINDOWS_RUN_KEY)
        .and_then(|key| key.get_value::<String, _>("NYX Source")).is_ok();
    Ok(settings)
}

#[tauri::command]
async fn save_general_settings(app: AppHandle, start_in_tray: bool, close_to_tray: bool) -> Result<(), String> {
    with_database(app.clone(), move |connection| {
        connection.execute("UPDATE preferences SET start_in_tray = ?1, close_to_tray = ?2 WHERE id = 1", (start_in_tray, close_to_tray))?;
        Ok(())
    }).await?;
    if let Ok(mut settings) = app.state::<Mutex<GeneralSettings>>().lock() {
        settings.start_in_tray = start_in_tray;
        settings.close_to_tray = close_to_tray;
    }
    Ok(())
}

#[tauri::command]
fn set_windows_startup(enabled: bool) -> Result<(), String> {
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(WINDOWS_RUN_KEY).map_err(|error| error.to_string())?;
    if enabled {
        let executable = std::env::current_exe().map_err(|error| error.to_string())?;
        key.set_value("NYX Source", &format!("\"{}\"", executable.display())).map_err(|error| error.to_string())
    } else {
        match key.delete_value("NYX Source") {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            result => result.map_err(|error| error.to_string()),
        }
    }
}

fn main() {
    let context: tauri::Context<tauri::Wry> = tauri::generate_context!();
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--verify-bundled-assets")) {
        let assets = context.assets();
        let valid = assets.get(&"/index.html".into()).is_some_and(|index| {
            let html = String::from_utf8_lossy(&index);
            let references = Regex::new(r#"(?:src|href)="(/assets/[^"]+)""#).expect("static regex");
            let paths: Vec<_> = references.captures_iter(&html).map(|capture| {
                capture.get(1).expect("asset path").as_str()
            }).collect();
            paths.iter().any(|path| path.ends_with(".js"))
                && paths.iter().any(|path| path.ends_with(".css"))
                && paths.iter().all(|path| assets.get(&(*path).into()).is_some_and(|bytes| !bytes.is_empty()))
        });
        std::process::exit(if valid { 0 } else { 1 });
    }
    let commands: fn(tauri::ipc::Invoke<tauri::Wry>) -> bool = tauri::generate_handler![
            mods::sharing::export_mod_profile, mods::sharing::import_mod_profile,
            mods::management::toggle_mods, mods::management::profile_folders, mods::management::import_mod, mods::management::mod_details, mods::mod_profiles, mods::mod_installation, mods::browse_mods, mods::open_mod_link, mods::repair_mod_layout, mods::apply_mods, notes::notebook,
            discover_games, launch_game, stop_game, install_game, steam_library_locations, open_steam_api_key_page, steam_sync_account, sync_steam_library, disconnect_steam_library, add_standalone_game, remove_standalone_game, inspect_system,
            steam_achievements_enabled, set_steam_achievements_enabled, steam_achievement_progress, steam_achievement_overview,
            get_auto_detect, set_auto_detect, recent_events, application_data, clear_application_data,
            data_location::data_location, data_location::pick_data_folder,
            data_location::schedule_data_location, data_location::restart_for_data_location,
            general_settings, save_general_settings, set_windows_startup,
            overlay::overlay_preferences, overlay::save_overlay_preferences,
            pick_storage_folder, start_storage_scan, storage_scan_status, cancel_storage_scan, storage_scan_folders,
            scan_cleanup_review, cleanup_review_entries, prepare_cleanup, apply_cleanup, discard_cleanup,
            game_artwork, steam_favourites, set_steam_favourite,
            active_tab, set_active_tab, drag_title_bar, custom_cover_ids, set_custom_cover,
            game_collections, library_shelves, change_collection, sidebar_order, save_sidebar_order,
            library_options, save_library_options, game_profiles, save_game_profile,
            overview_activity, play_summaries, gaming_statistics, running_games, game_history, delete_game_session, export_playtime_backup, import_playtime_backup, recent_game_seconds, game_banner, open_game_folder, open_steam_uninstall, edit_memberships,
            game_art_types, get_game_art, save_game_art, export_game_art, import_game_art, reset_game_art
    ];
    tauri::Builder::default()
        .manage(Arc::new(notes::Vault::default()))
        .manage(Mutex::new(Tab::default()))
        .manage(Mutex::new(AdapterArtwork::default()))
        .manage(Arc::new(monitor::Monitor::default()))
        .manage(overlay::Overlay::default())
        .manage(storage_explorer::Explorer::default())
        .manage(cleanup_review::CleanupReview::default())
        .manage(Mutex::new(GeneralSettings::default()))
        .invoke_handler(commands)
        .setup(|app| {
            match data_location::Location::initialise(app.handle()) {
                Ok(location) => { app.manage(location); }
                Err(error) => {
                    rfd::MessageDialog::new().set_title("NYX data location").set_description(&error)
                        .set_level(rfd::MessageLevel::Error).show();
                    return Err(std::io::Error::other(error).into());
                }
            }
            notes::Vault::start(app.state::<Arc<notes::Vault>>().inner().clone());
            let mut startup = GeneralSettings::default();
            if let Ok(database) = database_path(app.handle()) {
                if let Ok(settings) = data::connect(&database).and_then(|connection| read_general_settings(&connection).map_err(|error| error.to_string())) {
                    startup = settings;
                }
                overlay::start(app.handle().clone(), database.clone());
                monitor::start(app.state::<Arc<monitor::Monitor>>().inner().clone(), app.handle().clone());
            }
            *app.state::<Mutex<GeneralSettings>>().lock().unwrap() = startup;
            if let Some(window) = app.get_webview_window("main") {
                theme_title_bar(&window);
                if !startup.start_in_tray { window.show()?; }
            }
            let open = MenuItem::with_id(app, "open", "Open NYX", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Exit", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open, &quit])?;
            let mut tray = TrayIconBuilder::new()
                .menu(&menu)
                .show_menu_on_left_click(false)
                .tooltip("NYX");
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.on_tray_icon_event(|tray, event| {
                if matches!(event, TrayIconEvent::Click {
                    button: MouseButton::Left, button_state: MouseButtonState::Up, ..
                }) {
                    restore_window(tray.app_handle());
                }
            }).on_menu_event(|app, event| match event.id().as_ref() {
                "open" => restore_window(app),
                "quit" => app.exit(0),
                _ => {}
            }).build(app)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() != "main" { return; }
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                if window.state::<Mutex<GeneralSettings>>().lock().map_or(true, |settings| settings.close_to_tray) {
                    window.state::<Arc<notes::Vault>>().lock_all();
                    let _ = window.hide();
                } else {
                    window.app_handle().exit(0);
                }
            }
        })
        .build(context)
        .expect("NYX could not initialize")
        .run(|app, event| {
            if let tauri::RunEvent::ExitRequested { code, api, .. } = event {
                if code.is_none() {
                    api.prevent_exit();
                } else if let Err(error) = app.state::<Arc<monitor::Monitor>>().save_on_exit(app) {
                    eprintln!("Could not save NYX playtime before exit: {error}");
                }
            }
        });
}

#[cfg(test)]
mod artwork_tests {
    use super::*;

    #[test]
    fn general_window_preferences_survive_database_reopen() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("target")
            .join(format!("nyx-general-settings-test-{}.sqlite3", std::process::id()));
        let connection = data::connect(&path).unwrap();
        let defaults = read_general_settings(&connection).unwrap();
        assert!(!defaults.start_in_tray && defaults.close_to_tray);
        connection.execute("UPDATE preferences SET start_in_tray = 1, close_to_tray = 0 WHERE id = 1", []).unwrap();
        drop(connection);
        let settings = read_general_settings(&data::connect(&path).unwrap()).unwrap();
        fs::remove_file(path).unwrap();
        assert!(settings.start_in_tray && !settings.close_to_tray);
    }

    #[test]
    fn steam_install_state_handles_leftover_files_and_active_installs() {
        assert_eq!(steam_install_state(4, true, false), (true, false));
        assert_eq!(steam_install_state(4, false, false), (false, false));
        assert_eq!(steam_install_state(514, true, true), (false, false));
        assert_eq!(steam_install_state(1026, false, true), (false, true));
        assert_eq!(steam_install_state(1026, true, false), (false, false));
        assert_eq!(steam_install_state(4 | 2048, true, false), (false, false));
    }

    #[test]
    fn transparent_artwork_must_be_a_decodable_png_of_the_expected_dimensions() {
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, 2, 2);
        encoder.set_color(png::ColorType::Rgba);
        encoder.write_header().unwrap().write_image_data(&[0; 16]).unwrap();
        assert!(validate_artwork(&bytes, 2, 2, true).is_ok());
        assert!(validate_artwork(&bytes, 256, 256, true).is_err());
        assert!(validate_artwork(&bytes, 2, 2, false).is_err());
    }
}
