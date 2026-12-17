use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf, Prefix},
    sync::Mutex,
    time::Duration,
};

use ring::rand::{SecureRandom, SystemRandom};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

const DATABASES: [&str; 2] = ["nyx.sqlite3", "notes.sqlite3"];
const SIDECARS: [&str; 4] = ["", "-journal", "-wal", "-shm"];
const MARKER: &str = ".nyx-data-location";
const CONFIG: &str = "data-location.json";
const FOLDER: &str = "NYX Source";
const LEGACY_FOLDER: &str = "NYX Source Data";
type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Serialize, Deserialize)]
struct Selection {
    directory: PathBuf,
    id: String,
}

#[derive(Clone, Serialize, Deserialize)]
struct Pending {
    selection: Selection,
    migrate: bool,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Configuration {
    active: Option<Selection>,
    pending: Option<Pending>,
}

pub(crate) struct Location {
    default: PathBuf,
    settings: Mutex<Configuration>,
    message: Option<String>,
    _session: File,
}

#[derive(Serialize)]
pub(crate) struct Status {
    directory: PathBuf,
    available: bool,
    pending_directory: Option<PathBuf>,
    message: Option<String>,
}

fn io_error(error: io::Error) -> String { error.to_string() }

fn metadata(path: &Path) -> Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(entry) if entry.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 => {
            Err(format!("NYX cannot use a redirected item at {}.", path.display()))
        }
        Ok(entry) => Ok(Some(entry)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(io_error(error)),
    }
}

fn regular(path: &Path) -> Result<bool> {
    match metadata(path)? {
        Some(entry) if entry.is_file() => Ok(true),
        Some(_) => Err(format!("Expected a file at {}.", path.display())),
        None => Ok(false),
    }
}

fn local_directory(path: &Path) -> Result<PathBuf> {
    let directory = fs::canonicalize(path).map_err(io_error)?;
    if !matches!(directory.components().next(),
        Some(std::path::Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))) {
        return Err("Choose a folder on a local Windows drive.".into());
    }
    if !directory.is_dir() { return Err("Choose a directory for NYX data.".into()); }
    // Keep a normal drive path in Settings and in the SQLite URI.
    Ok(directory.to_str().and_then(|value| value.strip_prefix(r"\\?\"))
        .map(PathBuf::from).unwrap_or(directory))
}

fn destination(default: &Path, current: &Path, parent: &Path, folder: &str) -> Result<PathBuf> {
    let target = local_directory(parent)?.join(folder);
    let same_tree = |base: &Path| {
        let base = base.to_string_lossy().to_lowercase();
        let target = target.to_string_lossy().to_lowercase();
        target == base || target.starts_with(&(base.clone() + "\\")) || base.starts_with(&(target + "\\"))
    };
    if same_tree(default) || same_tree(current) { return Err("Choose a location outside the current NYX data directories.".into()); }
    if metadata(&target)?.is_some() { return Err(format!("{} already exists. Choose another parent folder.", target.display())); }
    Ok(target)
}

fn identifier() -> Result<String> {
    let mut bytes = [0u8; 16];
    SystemRandom::new().fill(&mut bytes).map_err(|_| "Could not create a migration ID.")?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn valid_id(id: &str) -> bool { id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit()) }

fn config_read(default: &Path) -> Result<Configuration> {
    let file = default.join(CONFIG);
    if !regular(&file)? { return Ok(Configuration::default()); }
    let parsed: Configuration = serde_json::from_slice(&fs::read(file).map_err(io_error)?)
        .map_err(|_| "NYX could not read its saved data location.".to_owned())?;
    for selection in parsed.active.iter().chain(parsed.pending.iter().map(|pending| &pending.selection)) {
        if !valid_id(&selection.id) || !selection.directory.is_absolute() || selection.directory.file_name().is_none_or(|name| name != FOLDER && name != LEGACY_FOLDER) {
            return Err("NYX found an invalid saved data location.".into());
        }
    }
    Ok(parsed)
}

fn write_config(default: &Path, settings: &Configuration) -> Result<()> {
    let temporary = default.join(format!("{}.tmp-{}", CONFIG, identifier()?));
    let target = default.join(CONFIG);
    regular(&target)?;
    let bytes = serde_json::to_vec(settings).map_err(|error| error.to_string())?;
    let result = (|| {
        let mut file = OpenOptions::new().create_new(true).write(true).open(&temporary).map_err(io_error)?;
        file.write_all(&bytes).and_then(|_| file.sync_all()).map_err(io_error)?;
        drop(file);
        fs::rename(&temporary, &target).map_err(io_error)
    })();
    if result.is_err() { let _ = fs::remove_file(temporary); }
    result
}

fn verify_location(selection: &Selection) -> Result<()> {
    let marker = selection.directory.join(MARKER);
    if !metadata(&selection.directory)?.is_some_and(|entry| entry.is_dir())
        || !regular(&marker)?
        || fs::read_to_string(marker).ok().as_deref() != Some(&selection.id) {
        return Err(format!("NYX data is unavailable at {}. Reconnect the drive and restart NYX.", selection.directory.display()));
    }
    Ok(())
}

pub(crate) fn open_database(path: &Path, flags: OpenFlags) -> rusqlite::Result<Connection> {
    let extended = path.parent().zip(path.file_name()).and_then(|(parent, name)| fs::canonicalize(parent).ok().map(|folder| folder.join(name)));
    Connection::open_with_flags_and_vfs(extended.as_deref().unwrap_or(path), flags, "win32-longpath")
}

fn verify_database(path: &Path) -> Result<()> {
    let connection = open_database(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|error| error.to_string())?;
    let result = connection.query_row("PRAGMA quick_check", [], |row| row.get::<_, String>(0))
        .map_err(|error| error.to_string())?;
    if result != "ok" { return Err("The copied database did not pass its integrity check.".into()); }
    Ok(())
}

fn snapshot(source: &Path, stage: &Path, name: &str) -> Result<()> {
    let input = source.join(name);
    let has_main = regular(&input)?;
    for suffix in &SIDECARS[1..] {
        if regular(&source.join(format!("{name}{suffix}")))? && !has_main {
            return Err("Database recovery files exist without the main database.".into());
        }
    }
    if !has_main { return Ok(()); }
    let output = stage.join(name);
    let connection = open_database(&input, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|error| error.to_string())?;
    connection.busy_timeout(Duration::from_secs(4)).map_err(|error| error.to_string())?;
    {
        let mut copy = open_database(&output, OpenFlags::default()).map_err(|error| error.to_string())?;
        let backup = rusqlite::backup::Backup::new(&connection, &mut copy).map_err(|error| error.to_string())?;
        if !matches!(backup.step(-1).map_err(|error| error.to_string())?, rusqlite::backup::StepResult::Done) {
            return Err("The source database was busy during migration.".into());
        }
    }
    verify_database(&output)?;
    OpenOptions::new().read(true).write(true).open(output).and_then(|file| file.sync_all()).map_err(io_error)
}

fn prepare(default: &Path, settings: &Configuration, pending: &Pending) -> Result<()> {
    let target = &pending.selection;
    let source = settings.active.as_ref().map_or(default, |entry| entry.directory.as_path());
    let parent = target.directory.parent().ok_or("The destination has no parent folder.")?;
    if metadata(&target.directory)?.is_some() {
        // An interruption may leave a fully committed copy before the location pointer is saved.
        return verify_location(target);
    }
    let folder = target.directory.file_name().and_then(|name| name.to_str()).ok_or("Invalid NYX data folder name.")?;
    if folder != FOLDER && folder != LEGACY_FOLDER { return Err("Invalid NYX data folder name.".into()); }
    let expected = destination(default, source, parent, folder)?;
    if expected != target.directory { return Err("The destination folder changed. Select it again.".into()); }
    if pending.migrate {
        if let Some(active) = &settings.active { verify_location(active)?; }
    }
    let stage = parent.join(format!(".nyx-migration-{}", target.id));
    if metadata(&stage)?.is_some() {
        let staging = Selection { directory: stage.clone(), id: target.id.clone() };
        verify_location(&staging)?;
        if !cleanup_source(&stage, None) { return Err("Could not clear the previous staging copy.".into()); }
    } else {
        fs::create_dir(&stage).map_err(io_error)?;
        let mut marker = OpenOptions::new().create_new(true).write(true).open(stage.join(MARKER)).map_err(io_error)?;
        marker.write_all(target.id.as_bytes()).and_then(|_| marker.sync_all()).map_err(io_error)?;
    }
    let result = (|| {
        if pending.migrate {
            for name in DATABASES {
                snapshot(source, &stage, name).map_err(|error| format!("Could not copy {name}. {error}"))?;
            }
        }
        fs::rename(&stage, &target.directory).map_err(io_error)
    })();
    if result.is_err() && metadata(&stage).ok().flatten().is_some_and(|entry| entry.is_dir()) {
        for name in DATABASES {
            for suffix in SIDECARS {
                let file = stage.join(format!("{name}{suffix}"));
                if regular(&file).unwrap_or(false) { let _ = fs::remove_file(file); }
            }
        }
        let _ = fs::remove_file(stage.join(MARKER));
        let _ = fs::remove_dir(stage);
    }
    result
}

fn cleanup_source(default: &Path, previous: Option<&Selection>) -> bool {
    if previous.is_some_and(|entry| verify_location(entry).is_err()) { return false; }
    let path = previous.map_or(default, |entry| entry.directory.as_path());
    // Validate the whole set before touching it. Never recurse or remove browser files.
    let candidates = DATABASES.into_iter().flat_map(|name| SIDECARS.map(|suffix| path.join(format!("{name}{suffix}"))));
    let mut files = Vec::new();
    for path in candidates {
        match regular(&path) {
            Ok(true) => files.push(path),
            Ok(false) => (),
            Err(_) => return false,
        }
    }
    let mut removed = true;
    for file in files { removed &= fs::remove_file(file).is_ok(); }
    if removed && previous.is_some() {
        if let Ok(entries) = fs::read_dir(path) {
            let auxiliary = [MARKER, "playtime-monitor.lock"];
            let entries: Vec<_> = entries.collect();
            if entries.iter().all(|entry| entry.as_ref().is_ok_and(|file| {
                auxiliary.iter().any(|name| file.file_name() == *name) && regular(&file.path()).unwrap_or(false)
            })) {
                for name in auxiliary { let _ = fs::remove_file(path.join(name)); }
                let _ = fs::remove_dir(path);
            }
        }
    }
    removed
}

fn default_directory(local: &Path, legacy: &Path) -> Result<PathBuf> {
    let files = std::iter::once(legacy.join(CONFIG)).chain(DATABASES.into_iter().flat_map(|name| {
        SIDECARS.map(|suffix| legacy.join(format!("{name}{suffix}")))
    }));
    for path in files {
        if regular(&path)? { return Ok(legacy.to_path_buf()); }
    }
    Ok(local.join(FOLDER))
}

impl Location {
    pub(crate) fn initialise(app: &AppHandle) -> Result<Self> {
        let local = app.path().local_data_dir().map_err(|error| error.to_string())?;
        let legacy = app.path().app_local_data_dir().map_err(|error| error.to_string())?;
        let default = default_directory(&local, &legacy)?;
        fs::create_dir_all(&default).map_err(io_error)?;
        let default = local_directory(&default)?;
        let path = default.join("data-location.lock");
        regular(&path)?;
        let mut attempts = 0;
        let session = loop {
            match OpenOptions::new().create(true).write(true).truncate(false).share_mode(0).open(&path) {
                Ok(file) => break file,
                Err(error) if error.raw_os_error() == Some(32) && attempts < 15 => {
                    attempts += 1;
                    std::thread::sleep(Duration::from_millis(125));
                }
                Err(error) => return Err(format!("Close any other NYX window before starting NYX. {error}")),
            }
        };
        let mut settings = config_read(&default)?;
        let mut message = None;
        if let Some(pending) = settings.pending.clone() {
            let source = settings.active.as_ref().map_or(default.as_path(), |entry| entry.directory.as_path());
            let tracker = if pending.migrate {
                let path = source.join("playtime-monitor.lock");
                regular(&path).and_then(|_| OpenOptions::new().create(true).write(true).truncate(false).share_mode(0)
                    .open(path).map(Some).map_err(|error| format!("Close any other NYX instance before migrating. {error}")))
            } else { Ok(None) };
            match tracker.and_then(|guard| prepare(&default, &settings, &pending).map(|_| guard)) {
                Ok(guard) => {
                    let previous = settings.active.replace(pending.selection);
                    settings.pending = None;
                    // Do not open either app database until this pointer is durable.
                    write_config(&default, &settings)?;
                    drop(guard);
                    message = Some(if pending.migrate {
                        if cleanup_source(&default, previous.as_ref()) { "NYX data moved to the new location.".into() }
                        else { "NYX is using the new location. Some original database files could not be removed.".into() }
                    } else { "NYX is using the new location. Your previous data is still in its original folder.".into() });
                }
                Err(error) => {
                    settings.pending = None;
                    write_config(&default, &settings)?;
                    message = Some(format!("NYX kept its previous data location. {error}"));
                }
            }
        }
        Ok(Self { default, settings: Mutex::new(settings), message, _session: session })
    }

    pub(crate) fn file(&self, name: &str) -> Result<PathBuf> {
        let path = self.root()?.join(name);
        for suffix in SIDECARS { regular(&path.with_file_name(format!("{name}{suffix}")))?; }
        Ok(path)
    }

    fn root(&self) -> Result<PathBuf> {
        let settings = self.settings.lock().map_err(|_| "The NYX data location is unavailable.")?;
        match &settings.active {
            Some(selection) => {
                verify_location(selection)?;
                let root = local_directory(&selection.directory)?;
                if root != selection.directory { return Err("The selected NYX data directory was redirected.".into()); }
                Ok(root)
            }
            None => Ok(self.default.clone()),
        }
    }
}

#[tauri::command]
pub(crate) fn data_location(location: tauri::State<'_, Location>) -> Result<Status> {
    let available = location.root().is_ok();
    let settings = location.settings.lock().map_err(|_| "The NYX data location is unavailable.")?;
    Ok(Status {
        directory: settings.active.as_ref().map_or_else(|| location.default.clone(), |entry| entry.directory.clone()),
        available,
        pending_directory: settings.pending.as_ref().map(|pending| pending.selection.directory.clone()),
        message: location.message.clone(),
    })
}

#[tauri::command]
pub(crate) async fn pick_data_folder() -> Option<PathBuf> {
    rfd::AsyncFileDialog::new().set_title("Choose a parent folder for NYX")
        .pick_folder().await.map(|folder| folder.path().to_path_buf())
}

#[tauri::command]
pub(crate) fn schedule_data_location(location: tauri::State<'_, Location>, parent: PathBuf, migrate: bool) -> Result<PathBuf> {
    let mut settings = location.settings.lock().map_err(|_| "The NYX data location is unavailable.")?;
    let current = settings.active.as_ref().map_or(location.default.as_path(), |entry| entry.directory.as_path());
    if migrate {
        if let Some(active) = &settings.active { verify_location(active)?; }
    }
    let directory = destination(&location.default, current, &parent, FOLDER)?;
    let mut updated = settings.clone();
    updated.pending = Some(Pending { selection: Selection { directory: directory.clone(), id: identifier()? }, migrate });
    write_config(&location.default, &updated)?;
    *settings = updated;
    Ok(directory)
}

#[tauri::command]
pub(crate) fn restart_for_data_location(app: AppHandle, location: tauri::State<'_, Location>) -> Result<()> {
    if location.settings.lock().map_err(|_| "The NYX data location is unavailable.")?.pending.is_none() {
        return Err("Choose a new NYX data location before restarting.".into());
    }
    app.request_restart();
    Ok(())
}


#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (PathBuf, PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("nyx-location-test-{}", identifier().unwrap()));
        let source = root.join("source");
        let target = root.join("target");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&target).unwrap();
        (root, local_directory(&source).unwrap(), local_directory(&target).unwrap())
    }

    fn config_for(source: &Path, parent: &Path, migrate: bool) -> Pending {
        Pending { selection: Selection { directory: destination(source, source, parent, FOLDER).unwrap(), id: identifier().unwrap() }, migrate }
    }

    #[test]
    fn moves_both_database_snapshots_and_preserves_unrelated_files() {
        let (root, source, parent) = fixture();
        let main = Connection::open(source.join(DATABASES[0])).unwrap();
        main.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE game(id INTEGER); INSERT INTO game VALUES(440)").unwrap();
        let notes = Connection::open(source.join(DATABASES[1])).unwrap();
        notes.execute_batch("CREATE TABLE protected(payload BLOB); INSERT INTO protected VALUES(X'AA53F490')").unwrap();
        fs::write(source.join("unrelated.txt"), b"keep").unwrap();
        let pending = config_for(&source, &parent, true);
        let scheduled = Configuration { active: None, pending: Some(pending.clone()) };
        write_config(&source, &scheduled).unwrap();
        prepare(&source, &config_read(&source).unwrap(), &pending).unwrap();
        prepare(&source, &scheduled, &pending).unwrap();
        for name in DATABASES { verify_database(&pending.selection.directory.join(name)).unwrap(); }
        let copy = open_database(&pending.selection.directory.join(DATABASES[0]), OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        assert_eq!(copy.query_row("SELECT id FROM game", [], |row| row.get::<_, i32>(0)).unwrap(), 440);
        let notes_copy = open_database(&pending.selection.directory.join(DATABASES[1]), OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        assert_eq!(notes_copy.query_row("SELECT hex(payload) FROM protected", [], |row| row.get::<_, String>(0)).unwrap(), "AA53F490");
        drop((main, notes, copy, notes_copy));
        let committed = Configuration { active: Some(pending.selection), pending: None };
        write_config(&source, &committed).unwrap();
        assert!(config_read(&source).unwrap().pending.is_none());
        assert!(cleanup_source(&source, None));
        assert!(DATABASES.iter().all(|name| !source.join(name).exists()));
        assert_eq!(fs::read(source.join("unrelated.txt")).unwrap(), b"keep");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn fresh_install_uses_nyx_and_existing_installs_keep_their_location() {
        let (root, legacy, parent) = fixture();
        fs::create_dir(legacy.join("EBWebView")).unwrap();
        assert_eq!(default_directory(&parent, &legacy).unwrap(), parent.join(FOLDER));
        fs::write(legacy.join(DATABASES[1]), b"fixture").unwrap();
        assert_eq!(default_directory(&parent, &legacy).unwrap(), legacy);
        let selection = Selection { directory: parent.join(LEGACY_FOLDER), id: identifier().unwrap() };
        let old = Configuration { active: None, pending: Some(Pending { selection, migrate: false }) };
        write_config(&legacy, &old).unwrap();
        let loaded = config_read(&legacy).unwrap();
        prepare(&legacy, &loaded, loaded.pending.as_ref().unwrap()).unwrap();
        assert!(parent.join(LEGACY_FOLDER).is_dir());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn refuses_an_occupied_target_and_leaves_original_data_on_failure_or_fresh_start() {
        let (root, source, parent) = fixture();
        let pending = config_for(&source, &parent, true);
        fs::write(source.join(DATABASES[0]), b"not a database").unwrap();
        assert!(prepare(&source, &Configuration::default(), &pending).is_err());
        assert!(!pending.selection.directory.exists());
        assert_eq!(fs::read(source.join(DATABASES[0])).unwrap(), b"not a database");
        let fresh = config_for(&source, &parent, false);
        fs::create_dir(&fresh.selection.directory).unwrap();
        assert!(prepare(&source, &Configuration::default(), &fresh).is_err());
        fs::remove_dir(&fresh.selection.directory).unwrap();
        prepare(&source, &Configuration::default(), &fresh).unwrap();
        verify_location(&fresh.selection).unwrap();
        assert!(!fresh.selection.directory.join(DATABASES[0]).exists());
        assert_eq!(fs::read(source.join(DATABASES[0])).unwrap(), b"not a database");
        fs::remove_dir_all(root).unwrap();
    }
}
