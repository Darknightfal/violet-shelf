use crate::data;
use std::{
    collections::{BTreeMap, BTreeSet}, path::{Path, PathBuf},
    os::windows::fs::OpenOptionsExt,
    sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}}, thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

#[derive(Clone)]
pub(crate) struct Target {
    pub id: i64,
    path: PathBuf,
    comparable: PathBuf,
    exact: bool,
    lunar: bool,
}

impl Target {
    pub fn new(id: i64, path: PathBuf, exact: bool) -> Self {
        let comparable = comparable_path(&path);
        Self { id, path, comparable, exact, lunar: false }
    }

    pub fn lunar(id: i64, path: PathBuf) -> Self {
        Self { lunar:true, ..Self::new(id,path,false) }
    }
}

pub(crate) struct Monitor {
    pub enabled: AtomicBool,
    targets: Mutex<Vec<Target>>,
    running: Mutex<BTreeSet<i64>>,
    playtime: Mutex<Playtime>,
}

const CHECKPOINT_SECONDS: i64 = 5 * 60;

struct TrackedSession {
    game: i64,
    id: Option<i64>,
    started: i64,
    seen: i64,
    saved_at: i64,
}

#[derive(Default)]
struct Playtime {
    sessions: BTreeMap<i64, TrackedSession>,
    retiring: Vec<TrackedSession>,
    previous_sample: i64,
    recovered: bool,
    stopped: bool,
}

impl Playtime {
    fn retire_all(&mut self) {
        self.retiring.extend(std::mem::take(&mut self.sessions).into_values());
    }

    fn observe(&mut self, running: &BTreeSet<i64>, now: i64) {
        let interrupted = now < self.previous_sample || now - self.previous_sample > 30;
        self.previous_sample = now;
        self.sessions.retain(|game, session| {
            if !interrupted && running.contains(game) {
                session.seen = now;
                return true;
            }
            self.retiring.push(TrackedSession { ..*session });
            false
        });
        for &game in running {
            self.sessions.entry(game).or_insert(TrackedSession {
                game, id: None, started: now, seen: now, saved_at: now,
            });
        }
    }

    fn save(&mut self, connection: &mut rusqlite::Connection) -> rusqlite::Result<()> {
        let mut result = Ok(());
        self.retiring.retain(|session| {
            match data::save_tracked_session(connection, session.game, session.id, session.started, session.seen, true) {
                Ok(_) => false,
                Err(error) => { result = Err(error); true }
            }
        });
        for session in self.sessions.values_mut().filter(|s| s.seen - s.saved_at >= CHECKPOINT_SECONDS) {
            match data::save_tracked_session(connection, session.game, session.id, session.started, session.seen, false) {
                Ok(id) => {
                    if id.is_none() { session.started = session.seen; }
                    session.id = id;
                    session.saved_at = session.seen;
                }
                Err(error) => result = Err(error),
            }
        }
        result
    }
}

impl Default for Monitor {
    fn default() -> Self {
        Self { enabled: AtomicBool::new(true), targets: Mutex::default(), running: Mutex::default(), playtime: Mutex::default() }
    }
}

impl Monitor {
    pub fn replace_targets(&self, mut targets: Vec<Target>) {
        targets.sort_by_key(|target| (std::cmp::Reverse(target.exact), std::cmp::Reverse(target.path.as_os_str().len())));
        if let Ok(mut active) = self.targets.lock() { *active = targets; }
    }

    pub fn folder(&self, id: i64) -> Option<PathBuf> {
        let targets = self.targets.lock().ok()?;
        let target = targets.iter().find(|target| target.id == id)?;
        if target.exact { target.path.parent().map(Path::to_path_buf) } else { Some(target.path.clone()) }
    }

    pub fn running(&self) -> Vec<i64> {
        self.running.lock().map(|running| running.iter().copied().collect()).unwrap_or_default()
    }

    pub(crate) fn match_game_window(&self, window: windows_sys::Win32::Foundation::HWND, executable: &Path) -> Option<i64> {
        window_game(&self.targets.lock().ok()?, window, executable)
    }

    pub(crate) fn has_targets(&self) -> bool {
        self.targets.lock().is_ok_and(|targets| !targets.is_empty())
    }

    pub(crate) fn read_playtime<T>(
        &self, connection: &mut rusqlite::Connection,
        action: impl FnOnce(&mut rusqlite::Connection) -> rusqlite::Result<T>,
    ) -> rusqlite::Result<T> {
        let state = self.playtime.lock().map_err(|_| rusqlite::Error::InvalidQuery)?;
        data::include_live_playtime(connection, state.sessions.values().chain(&state.retiring)
            .map(|s| (s.game, s.id, s.started, s.seen)))?;
        action(connection)
    }

    pub(crate) fn clear_playtime(
        &self, connection: &mut rusqlite::Connection, items: Vec<data::DataSelection>,
    ) -> rusqlite::Result<Option<usize>> {
        let mut state = self.playtime.lock().map_err(|_| rusqlite::Error::InvalidQuery)?;
        let clears_playtime = items.iter().any(data::DataSelection::is_play_history);
        let removed = data::clear_selected_data(connection, items)?;
        if clears_playtime && removed.is_some() {
            state.sessions.clear();
            state.retiring.clear();
        }
        Ok(removed)
    }

    pub(crate) fn save_on_exit(&self, app: &tauri::AppHandle) -> Result<(), String> {
        self.finish_tracking(|| crate::database_path(app))
    }

    fn finish_tracking(&self, database: impl FnOnce() -> Result<PathBuf, String>) -> Result<(), String> {
        let mut state = self.playtime.lock().map_err(|_| "Could not access live playtime.")?;
        state.stopped = true;
        let now = timestamp();
        if !state.sessions.is_empty() && now >= state.previous_sample && now - state.previous_sample <= 30
            && self.enabled.load(Ordering::Relaxed) {
            let running = self.detect_running(&mut System::new());
            for session in state.sessions.values_mut().filter(|session| running.contains(&session.game)) {
                session.seen = now;
            }
        }
        state.retire_all();
        if state.retiring.is_empty() { return Ok(()); }
        let mut connection = data::connect(&database()?)?;
        state.save(&mut connection).map_err(|error| error.to_string())
    }

    fn detect_running(&self, system: &mut System) -> BTreeSet<i64> {
        self.targets.lock().map(|targets| {
            if targets.is_empty() { return BTreeSet::new(); }
            system.refresh_processes_specifics(
                ProcessesToUpdate::All, true, ProcessRefreshKind::nothing().with_exe(UpdateKind::OnlyIfNotSet),
            );
            let mut running = BTreeSet::new();
            let mut java = BTreeMap::new();
            let lunar = targets.iter().find(|target| target.lunar);
            for process in system.processes().values() {
                let Some(exe) = process.exe() else { continue };
                if lunar.is_some() && java_executable(exe) {
                    java.insert(process.pid().as_u32(),exe);
                }
                if let Some(id) = process_game(&targets,exe) { running.insert(id); }
            }
            if let Some(target) = lunar {
                if !java.is_empty() && lunar_running(&java) { running.insert(target.id); }
            }
            running
        }).unwrap_or_default()
    }
}

use windows_sys::Win32::{Foundation::{HWND, LPARAM},UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
}};

fn java_executable(path: &Path) -> bool {
    path.file_name().and_then(|n|n.to_str()).is_some_and(|name|
        name.eq_ignore_ascii_case("javaw.exe") || name.eq_ignore_ascii_case("java.exe"))
}

fn lunar_match(exe: &Path, class: &str, title: &str) -> bool {
    if !java_executable(exe) || !matches!(class, "GLFW30" | "LWJGL") { return false; }
    let title = title.to_ascii_lowercase();
    title.starts_with("lunar client") || (title.starts_with("minecraft") &&
        comparable_path(exe).to_string_lossy().contains(r"\.lunarclient\jre\"))
}

fn lunar_window(window: HWND, exe: &Path) -> bool {
    let mut class = [0u16;64];
    let mut title = [0u16;160];
    unsafe {
        if IsWindowVisible(window) == 0 { return false; }
        let c = GetClassNameW(window,class.as_mut_ptr(),class.len() as i32).max(0) as usize;
        let t = GetWindowTextW(window,title.as_mut_ptr(),title.len() as i32).max(0) as usize;
        lunar_match(exe,&String::from_utf16_lossy(&class[..c]),&String::from_utf16_lossy(&title[..t]))
    }
}

fn lunar_running(java: &BTreeMap<u32,&Path>) -> bool {
    struct Search<'a> { java: &'a BTreeMap<u32,&'a Path>, found: bool }
    unsafe extern "system" fn visit(window: HWND, param: LPARAM) -> i32 {
        let search = unsafe { &mut *(param as *mut Search<'_>) };
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(window,&mut pid); }
        search.found = search.java.get(&pid).is_some_and(|exe|lunar_window(window,exe));
        i32::from(!search.found)
    }
    let mut search = Search { java, found:false };
    unsafe { EnumWindows(Some(visit), &mut search as *mut Search<'_> as LPARAM); }
    search.found
}

fn window_game(targets: &[Target], window: HWND, executable: &Path) -> Option<i64> {
    if java_executable(executable) && lunar_window(window,executable) {
        if let Some(target) = targets.iter().find(|t|t.lunar) { return Some(target.id); }
    }
    stoppable_game(targets,executable)
}

fn timestamp() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|value| value.as_secs() as i64).unwrap_or(0)
}

fn process_game(targets: &[Target], executable: &Path) -> Option<i64> {
    let filename = executable.file_stem()?.to_str()?.to_ascii_lowercase();
    let comparable = comparable_path(executable);
    targets.iter().find(|game| {
        if game.lunar || filename == "lunar client" { return false; }
        if game.exact { return comparable == game.comparable }
        if ["crashreport", "crashhandler", "uninstall", "redist", "updater", "bootstrap", "anticheat", "beservice", "helper"]
            .iter().any(|pattern| filename.contains(pattern))
        {
            return false;
        }
        comparable.starts_with(&game.comparable)
    }).map(|game| game.id)
}

fn comparable_path(path: &Path) -> PathBuf {
    let display = path.to_string_lossy().replace('/', "\\");
    PathBuf::from(display.strip_prefix("\\\\?\\").unwrap_or(&display).to_ascii_lowercase())
}

// Stopping is stricter than tracking: only a verified game executable with a
// visible, unowned top-level window is eligible.
fn stoppable_game(targets: &[Target], executable: &Path) -> Option<i64> {
    let name = executable.file_stem()?.to_str()?.to_ascii_lowercase();
    if ["steam", "steamwebhelper", "epicgameslauncher", "epicwebhelper", "riotclientservices",
        "riotclientux", "battle.net", "agent", "eadesktop", "ealauncher", "upc", "ubisoftconnect",
        "rockstarservice", "gamingservices", "gamingservicesnet", "explorer", "nyx"].contains(&name.as_str())
        || name.contains("launcher") {
        return None;
    }
    process_game(targets, executable)
}

impl Monitor {
    pub(crate) fn stop_game(&self, id: i64, force: bool) -> Result<(), String> {
        use std::{ffi::OsString, os::windows::{ffi::OsStringExt, io::{AsRawHandle, FromRawHandle, OwnedHandle}}};
        use windows_sys::Win32::{
            Foundation::{HWND, LPARAM},
            System::Threading::{OpenProcess, QueryFullProcessImageNameW, TerminateProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE},
            UI::WindowsAndMessaging::{EnumWindows, GetWindow, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, GW_OWNER, WM_CLOSE},
        };

        struct Request<'a> {
            targets: &'a [Target],
            id: i64,
            force: bool,
            sent: BTreeSet<u32>,
            failed: bool,
        }

        unsafe extern "system" fn visit(window: HWND, parameter: LPARAM) -> i32 {
            // EnumWindows runs synchronously with this live, exclusive request pointer.
            let request = unsafe { &mut *(parameter as *mut Request<'_>) };
            unsafe {
                if IsWindowVisible(window) == 0 || !GetWindow(window, GW_OWNER).is_null() {
                    return 1;
                }
                let mut pid = 0;
                GetWindowThreadProcessId(window, &mut pid);
                if pid == 0 || pid == std::process::id() || request.sent.contains(&pid) {
                    return 1;
                }
                let access = PROCESS_QUERY_LIMITED_INFORMATION | if request.force { PROCESS_TERMINATE } else { 0 };
                let raw = OpenProcess(access, 0, pid);
                if raw.is_null() { return 1; }
                let process = OwnedHandle::from_raw_handle(raw);
                let mut path = [0u16; 32768];
                let mut length = path.len() as u32;
                if QueryFullProcessImageNameW(process.as_raw_handle(), 0, path.as_mut_ptr(), &mut length) == 0 {
                    return 1;
                }
                let executable = PathBuf::from(OsString::from_wide(&path[..length as usize]));
                if window_game(request.targets, window, &executable) != Some(request.id) {
                    return 1;
                }
                // Keep the verified process handle open and confirm the window still belongs to it.
                let mut current_pid = 0;
                GetWindowThreadProcessId(window, &mut current_pid);
                if current_pid != pid { return 1; }
                let sent = if request.force {
                    TerminateProcess(process.as_raw_handle(), 1)
                } else {
                    PostMessageW(window, WM_CLOSE, 0, 0)
                };
                if sent != 0 { request.sent.insert(pid); }
                else { request.failed = true; }
                1
            }
        }

        let targets = self.targets.lock().map_err(|_| "Could not read detected games.")?.clone();
        if !targets.iter().any(|target| target.id == id) {
            return Err("NYX could not verify this game's installation.".into());
        }
        let mut request = Request { targets: &targets, id, force, sent: BTreeSet::new(), failed: false };
        if unsafe { EnumWindows(Some(visit), &mut request as *mut Request<'_> as LPARAM) } == 0 {
            return Err("Windows could not enumerate game windows.".into());
        }
        if request.sent.is_empty() {
            return Err(if request.failed { "Windows declined the request to close the game." }
                else { "NYX could not find an accessible window for this game." }.into());
        }
        if request.failed {
            return Err("NYX sent the request, but Windows declined it for one or more game windows.".into());
        }
        Ok(())
    }
}

pub(crate) fn start(monitor: Arc<Monitor>, app: tauri::AppHandle) {
    let _ = thread::Builder::new().name("nyx-session-monitor".into()).spawn(move || {
        let Ok(database) = crate::database_path(&app) else { return };
        let Some(directory) = database.parent() else { return };
        if std::fs::create_dir_all(directory).is_err() { return; }
        let Ok(_tracker_lock) = std::fs::OpenOptions::new().write(true).create(true).truncate(false)
            .share_mode(0).open(directory.join("playtime-monitor.lock")) else { return };
        let mut system = System::new();
        loop {
            thread::sleep(Duration::from_secs(8));
            let Ok(mut state) = monitor.playtime.lock() else { return };
            if state.stopped { continue; }
            let running = if monitor.enabled.load(Ordering::Relaxed) {
                monitor.detect_running(&mut system)
            } else {
                BTreeSet::new()
            };
            if let Ok(mut snapshot) = monitor.running.lock() { *snapshot = running.clone(); }
            if !state.recovered {
                let Ok(mut connection) = data::connect(&database) else { continue };
                if data::recover_sessions(&mut connection).is_err() { continue; }
                state.recovered = true;
            }

            state.observe(&running, timestamp());
            if state.retiring.is_empty()
                && !state.sessions.values().any(|session| session.seen - session.saved_at >= CHECKPOINT_SECONDS) {
                continue;
            }
            if let Ok(mut connection) = data::connect(&database) {
                if let Err(error) = state.save(&mut connection) {
                    eprintln!("Could not checkpoint NYX playtime: {error}");
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_a_windows_process_and_saves_active_playtime_on_exit() {
        use std::os::windows::process::CommandExt;
        use std::process::{Child, Command};

        struct Process(Child);
        impl Drop for Process {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }

        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("target")
            .join(format!("playtime-process-{}.sqlite3", std::process::id()));
        let fixture = path.with_extension("exe");
        let system_root = std::env::var_os("SystemRoot").unwrap();
        std::fs::copy(PathBuf::from(system_root).join("System32/cmd.exe"), &fixture).unwrap();
        let launch = || Process(Command::new(&fixture).args(["/d", "/q", "/k"])
            .stdin(std::process::Stdio::piped()).creation_flags(0x08000000).spawn().unwrap());
        let monitor = Monitor::default();
        monitor.replace_targets(vec![Target::new(42, fixture.clone(), true)]);
        let mut child = launch();
        let mut system = System::new();
        let mut detect = || {
            for _ in 0..30 {
                let running = monitor.detect_running(&mut system);
                if running.contains(&42) { return running; }
                thread::sleep(Duration::from_millis(100));
            }
            panic!("The Windows fixture process was not detected");
        };
        let first = detect();
        let mut connection = data::connect(&path).unwrap();
        let start = timestamp() - 24;
        {
            let mut state = monitor.playtime.lock().unwrap();
            state.observe(&first, start);
            state.observe(&first, start + 8);
        }
        assert!(data::game_summaries(&connection).unwrap().is_empty());
        let mut reader = data::connect(&path).unwrap();
        assert_eq!(monitor.read_playtime(&mut reader, |live| data::game_seconds_since(live, 42, start)).unwrap(), 8);
        drop(reader);

        child.0.kill().unwrap();
        child.0.wait().unwrap();
        let stopped = monitor.detect_running(&mut System::new());
        assert!(stopped.is_empty());
        {
            let mut state = monitor.playtime.lock().unwrap();
            state.observe(&stopped, start + 16);
            state.save(&mut connection).unwrap();
        }
        assert_eq!(data::game_seconds_since(&connection, 42, start).unwrap(), 8);

        let mut child = launch();
        let running = detect();
        let restarted = timestamp() - 4;
        monitor.playtime.lock().unwrap().observe(&running, restarted);
        monitor.finish_tracking(|| Ok(path.clone())).unwrap();
        assert!(child.0.try_wait().unwrap().is_none());
        assert!(data::game_seconds_since(&connection, 42, start).unwrap() >= 12);
        assert!(data::game_history(&connection, 42).unwrap().is_empty());
        drop(child);
        drop(connection);
        std::fs::remove_file(path).unwrap();
        std::fs::remove_file(fixture).unwrap();
    }

    #[test]
    fn live_playtime_checkpoints_and_finalizes_without_counting_twice() {
        let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
        let path = directory.join(format!("playtime-checkpoints-{}.sqlite3", std::process::id()));
        let mut connection = data::connect(&path).unwrap();
        let mut state = Playtime::default();
        let game = 42;
        let running = BTreeSet::from([game]);
        let midnight: i64 = connection.query_row(
            "SELECT unixepoch('2026-12-10', 'utc')", [], |row| row.get(0),
        ).unwrap();
        let start = midnight - 300;
        for elapsed in (0..=296).step_by(8) {
            state.observe(&running, start + elapsed);
            state.save(&mut connection).unwrap();
        }
        assert!(data::game_summaries(&connection).unwrap().is_empty());
        let live_seconds = |state: &Playtime| {
            let live = data::connect(&path).unwrap();
            data::include_live_playtime(&live, state.sessions.values()
                .map(|s| (s.game, s.id, s.started, s.seen))).unwrap();
            let summary = serde_json::to_value(&data::game_summaries(&live).unwrap()[0]).unwrap();
            assert_eq!(summary["seconds"].as_i64(), Some(data::total_seconds_since(&live, start).unwrap()));
            data::game_seconds_since(&live, game, start).unwrap()
        };
        assert_eq!(live_seconds(&state), 296);

        state.observe(&running, start + 304);
        state.save(&mut connection).unwrap();
        state.observe(&running, start + 312);
        state.save(&mut connection).unwrap();
        assert_eq!(data::game_seconds_since(&connection, game, start).unwrap(), 304);
        assert_eq!(live_seconds(&state), 312);
        assert_eq!(state.sessions[&game].started, start);

        state.observe(&BTreeSet::new(), start + 320);
        state.save(&mut connection).unwrap();
        assert_eq!(data::game_seconds_since(&connection, game, start).unwrap(), 312);
        assert_eq!(data::game_seconds_since(&connection, game, midnight).unwrap(), 12);

        state.observe(&running, start + 328);
        state.observe(&running, start + 336);
        state.retire_all();
        state.save(&mut connection).unwrap();
        state.save(&mut connection).unwrap();
        assert_eq!(data::game_seconds_since(&connection, game, start).unwrap(), 320);
        assert!(data::game_history(&connection, game).unwrap().is_empty());
        drop(connection);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn lunar_window_rules() {
        let java = Path::new(r"D:\Custom\Java\javaw.exe");
        let launcher = Path::new(r"D:\Custom\Lunar Client.exe");
        let targets = [Target::lunar(42,PathBuf::from(r"D:\Custom"))];
        assert_eq!(process_game(&targets, launcher),None);
        assert_eq!(process_game(&targets, java),None);
        assert!(!lunar_match(launcher,"GLFW30","Lunar Client"));
        assert!(!lunar_match(java,"Chrome_WidgetWin_1","Lunar Client"));
        assert!(!lunar_match(java,"GLFW30","Minecraft 1.21"));
        assert!(lunar_match(java,"GLFW30","Lunar Client 26.2"));
        assert!(lunar_match(Path::new(r"E:\User\.lunarclient\jre\bin\java.exe"),"LWJGL","Minecraft 1.8.9"));
    }

    #[test]
    #[ignore = "Requires a running Lunar Client launcher"]
    fn lunar_live() {
        let game = crate::launchers::scan(false).entries.remove("lunar:minecraft").unwrap();
        assert!(game.available());
        let monitor = Monitor::default();
        monitor.replace_targets(vec![Target::lunar(42,game.location)]);
        let mut system = System::new();
        let running = monitor.detect_running(&mut system);
        assert!(system.processes().values().any(|p|p.name().eq_ignore_ascii_case("Lunar Client.exe")));
        assert_eq!(running.contains(&42), std::env::var_os("NYX_TEST_LUNAR_GAME").is_some());
    }

    #[test]
    fn stopping_requires_a_matching_game_and_rejects_launchers() {
        let games = [
            Target::new(8, "D:/Games/Example/OtherGame.exe".into(), true),
            Target::new(9, "D:/Games/steam.exe".into(), true),
            Target::new(7, "D:/Games/Example".into(), false),
        ];
        assert_eq!(stoppable_game(&games, Path::new("D:/Games/Example/Game.exe")), Some(7));
        assert_eq!(stoppable_game(&games, Path::new("D:/Games/Example/OtherGame.exe")), Some(8));
        assert_eq!(stoppable_game(&games, Path::new("D:/Games/Example/GameLauncher.exe")), None);
        assert_eq!(stoppable_game(&games, Path::new("D:/Games/Example/CrashReporter.exe")), None);
        assert_eq!(stoppable_game(&games, Path::new("D:/Games/steam.exe")), None);
        assert_eq!(stoppable_game(&games, Path::new("D:/Games/Elsewhere/Game.exe")), None);
    }

    #[test]
    fn matches_installations_without_matching_other_folders_or_crash_helpers() {
        let targets = [Target::new(7, "D:/Games/Example".into(), false)];
        assert_eq!(process_game(&targets, Path::new("d:/games/EXAMPLE/bin/Game.exe")), Some(7));
        assert_eq!(process_game(&targets, Path::new("D:/Games/Example/CrashReporter.exe")), None);
        assert_eq!(process_game(&targets, Path::new("D:/Games/Example2/Game.exe")), None);
    }
}
