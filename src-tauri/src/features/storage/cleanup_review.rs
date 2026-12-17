use crate::{cleanup_actions::{self, Identity, Stamp}, storage_explorer::skip_attributes};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, DirEntry, ReadDir},
    io::{self, Read},
    os::windows::{ffi::OsStrExt, fs::{MetadataExt, OpenOptionsExt}},
    path::{Component, Path, PathBuf, Prefix},
    sync::Mutex,
    time::Duration,
};

const ENTRY_LIMIT: usize = 100_000;
const PAGE_SIZE: usize = 75;
const DUPLICATE_READ_LIMIT: u64 = 1024 * 1024 * 1024;

#[derive(Clone, Serialize)]
struct Entry {
    path: PathBuf,
    bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    match_number: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    index: Option<usize>,
    #[serde(skip)]
    stamp: Option<Stamp>,
}

#[derive(Clone, Serialize)]
struct Summary {
    id: &'static str,
    label: &'static str,
    count: usize,
    bytes: u64,
    manual: bool,
}

struct Group {
    summary: Summary,
    entries: Vec<Entry>,
}

impl Group {
    fn new(id: &'static str, label: &'static str) -> Self {
        Self { summary: Summary { id, label, count: 0, bytes: 0, manual: false }, entries: Vec::new() }
    }

    fn manual(id: &'static str, label: &'static str) -> Self {
        let mut group = Self::new(id, label);
        group.summary.manual = true;
        group
    }
}

#[derive(Clone, Serialize)]
struct Recycled {
    drive: PathBuf,
    bytes: u64,
    items: u64,
}

#[derive(Clone, Serialize)]
pub(crate) struct Report {
    scan_id: u64,
    groups: Vec<Summary>,
    skipped: usize,
    limited: bool,
    duplicates_limited: bool,
    recycle_bins: Vec<Recycled>,
}

impl Report {
    pub(crate) fn include_recycle_bins(&mut self) {
        self.recycle_bins = recycle_bins();
    }
}

#[derive(Default)]
pub(crate) struct CleanupReview(Mutex<ReviewState>);

#[derive(Default)]
struct ReviewState {
    groups: Vec<Group>,
    report: Option<Report>,
    windows: PathBuf,
    scan_id: u64,
    review_id: u64,
    pending: Option<Plan>,
}

struct Plan {
    id: u64,
    files: Vec<(PathBuf, u64, Identity)>,
}

#[derive(Deserialize)]
pub(crate) struct Selection {
    group: String,
    index: Option<usize>,
}

#[derive(Serialize)]
pub(crate) struct Preview {
    id: u64,
    count: usize,
    bytes: u64,
    skipped: usize,
    paths: Vec<PathBuf>,
}

#[derive(Serialize)]
pub(crate) struct CleanupOutcome {
    removed: usize,
    bytes: u64,
    skipped: usize,
    errors: Vec<String>,
    report: Report,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Removal { Recycle, Permanent }

#[derive(Serialize)]
pub(crate) struct EntryPage {
    entries: Vec<Entry>,
    total: usize,
}

fn checked_directory(path: &Path, windows: &Path) -> io::Result<ReadDir> {
    let comparable = |path: &Path| {
        let value = path.to_string_lossy();
        PathBuf::from(value.trim_start_matches(r"\\?\").to_lowercase())
    };
    if !path.is_absolute() || path.components().any(|part| matches!(part, Component::ParentDir))
        || comparable(path).starts_with(comparable(windows)) {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "Protected or invalid location"));
    }
    let ancestors: Vec<_> = path.ancestors().filter(|parent| parent.has_root()).collect();
    for ancestor in ancestors.into_iter().rev() {
        let metadata = fs::symlink_metadata(ancestor)?;
        if !metadata.is_dir() || skip_attributes(&metadata) {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "Linked or offline location"));
        }
    }
    fs::read_dir(path)
}

fn is_hex(value: &str, length: usize) -> bool {
    value.len() == length && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn chromium_cache_name(name: &str) -> bool {
    name == "index" || name.strip_prefix("data_").is_some_and(|n| is_hex(n, 1))
        || name.strip_prefix("f_").is_some_and(|n| is_hex(n, 6))
        || name.split_once('_').is_some_and(|(hash, n)| is_hex(hash, 16) && matches!(n, "0" | "1" | "s"))
}

fn installer_candidate(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let Some((stem, extension)) = lower.rsplit_once('.') else { return false };
    if ["save", "config", "backup", "profile", "settings", "modpack"].iter().any(|term| stem.contains(term)) { return false; }
    matches!(extension, "msi" | "msix" | "msixbundle" | "appx" | "appxbundle")
        || (matches!(extension, "exe" | "zip" | "7z" | "rar")
            && ["setup", "install", "installer", "update"].iter().any(|word| stem.contains(word)))
}

fn hash_file(entry: &Entry) -> io::Result<[u8; 32]> {
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const SEQUENTIAL_SCAN: u32 = 0x0800_0000;
    let mut file = fs::OpenOptions::new().read(true).share_mode(1)
        .custom_flags(OPEN_REPARSE_POINT | SEQUENTIAL_SCAN).open(&entry.path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || skip_attributes(&metadata) || metadata.file_attributes() & 0x4 != 0 || metadata.len() != entry.bytes {
        return Err(io::Error::other("File changed or is unavailable"));
    }
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 { break; }
        hash.update(&buffer[..read]);
    }
    Ok(hash.finalize().into())
}

fn recycle_bins() -> Vec<Recycled> {
    use windows_sys::Win32::UI::Shell::{SHQueryRecycleBinW, SHQUERYRBINFO};
    let disks = sysinfo::Disks::new_with_refreshed_list();
    disks.iter().filter_map(|disk| {
        let drive = disk.mount_point();
        if !matches!(drive.components().next(), Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_))) {
            return None;
        }
        let wide: Vec<u16> = drive.as_os_str().encode_wide().chain([0]).collect();
        let mut info = SHQUERYRBINFO { cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32, ..SHQUERYRBINFO::default() };
        let status = unsafe { SHQueryRecycleBinW(wide.as_ptr(), &mut info) };
        (status >= 0).then(|| Recycled {
            drive: drive.to_path_buf(), bytes: info.i64Size.max(0) as u64, items: info.i64NumItems.max(0) as u64,
        })
    }).collect()
}

struct Review<'a> {
    windows: &'a Path,
    skipped: usize,
    examined: usize,
    limited: bool,
}

impl Review<'_> {
    fn each(&mut self, path: &Path, mut visit: impl FnMut(&mut Self, DirEntry, &str)) {
        if self.limited { return; }
        let entries = match checked_directory(path, self.windows) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return,
            Err(_) => { self.skipped += 1; return; }
        };
        for entry in entries {
            if self.examined >= ENTRY_LIMIT { self.limited = true; return; }
            self.examined += 1;
            let Ok(entry) = entry else { self.skipped += 1; continue };
            let name = entry.file_name();
            if let Some(name) = name.to_str() { visit(self, entry, name); }
            if self.limited { return; }
        }
    }

    fn files(&mut self, path: &Path, group: &mut Group, recognise: impl Fn(&str) -> bool) {
        self.each(path, |review, entry, name| {
            if !recognise(name) { return; }
            let Ok(metadata) = entry.metadata() else { review.skipped += 1; return };
            const SYSTEM: u32 = 0x4;
            if !metadata.is_file() || skip_attributes(&metadata) || metadata.file_attributes() & SYSTEM != 0 {
                review.skipped += 1;
                return;
            }
            let bytes = metadata.len();
            group.summary.bytes = group.summary.bytes.saturating_add(bytes);
            group.entries.push(Entry { path: entry.path(), bytes, match_number: None, index: None, stamp: Some(Stamp::from(&metadata)) });
        });
    }

    fn downloads(&mut self, root: &Path, old: &mut Group, duplicates: &mut Group, compare: bool) -> bool {
        let mut same_size = BTreeMap::<u64, Vec<Entry>>::new();
        self.each(root, |review, entry, name| {
            if !installer_candidate(name) { return; }
            let Ok(metadata) = entry.metadata() else { review.skipped += 1; return };
            if !metadata.is_file() || skip_attributes(&metadata) || metadata.file_attributes() & 0x4 != 0 { return; }
            let item = Entry { path: entry.path(), bytes: metadata.len(), match_number: None, index: None, stamp: None };
            if metadata.modified().ok().and_then(|time| time.elapsed().ok()).is_some_and(|age| age >= Duration::from_secs(30 * 86_400)) {
                old.summary.bytes = old.summary.bytes.saturating_add(item.bytes);
                old.entries.push(item.clone());
            }
            if compare && item.bytes > 0 { same_size.entry(item.bytes).or_default().push(item); }
        });
        let mut budget = DUPLICATE_READ_LIMIT;
        let mut limited = false;
        let mut match_number = 0;
        for (bytes, entries) in same_size.into_iter().filter(|(_, entries)| entries.len() > 1) {
            let cost = bytes.saturating_mul(entries.len() as u64);
            if cost > budget { limited = true; continue; }
            budget -= cost;
            let mut matches = BTreeMap::<[u8; 32], Vec<Entry>>::new();
            for entry in entries {
                if let Ok(hash) = hash_file(&entry) { matches.entry(hash).or_default().push(entry); }
                else { self.skipped += 1; }
            }
            for mut copies in matches.into_values().filter(|copies| copies.len() > 1) {
                match_number += 1;
                copies.sort_unstable_by(|a, b| a.path.cmp(&b.path));
                for copy in &mut copies { copy.match_number = Some(match_number); }
                duplicates.summary.bytes = duplicates.summary.bytes.saturating_add(bytes.saturating_mul(copies.len() as u64));
                duplicates.entries.extend(copies);
            }
        }
        limited
    }
}

impl CleanupReview {
    pub(crate) fn scan(&self, local: &Path, windows: &Path, downloads: Option<&Path>, compare: bool)
        -> Result<Report, String> {
        let mut current = self.0.try_lock().map_err(|_| "A cleanup review is already running.")?;
        current.pending = None;
        let mut review = Review { windows, skipped: 0, examined: 0, limited: false };
        let mut dumps = Group::new("dumps", "Application crash dumps");
        review.files(&local.join("CrashDumps"), &mut dumps, |name| {
            name.to_ascii_lowercase().strip_suffix(".dmp").and_then(|name| name.rsplit_once('.'))
                .is_some_and(|(application, pid)| application.ends_with(".exe")
                    && !pid.is_empty() && pid.bytes().all(|digit| digit.is_ascii_digit()))
        });
        review.files(&local.join("Temp"), &mut dumps, |name| {
            let lower = name.to_ascii_lowercase();
            lower.strip_prefix("wer").and_then(|name| name.strip_suffix(".tmp.dmp"))
                .is_some_and(|id| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_hexdigit()))
        });
        let mut epic_cache = Group::new("epic_cache", "Epic launcher web cache");
        review.each(&local.join("EpicGamesLauncher").join("Saved"), |review, entry, name| {
            if name != "webcache" && !name.strip_prefix("webcache_")
                .is_some_and(|id| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit())) { return; }
            let root = entry.path();
            for path in ["Cache/Cache_Data", "GPUCache", "Code Cache/js", "Code Cache/wasm"] {
                review.files(&root.join(path), &mut epic_cache, chromium_cache_name);
            }
        });
        let mut launcher_cache = Group::new("launcher_cache", "EA app and Ubisoft web caches");
        for root in [local.join("Electronic Arts").join("EA Desktop").join("CEF").join("BrowserCache"),
            local.join("Ubisoft Game Launcher").join("cache")] {
            for path in [root.clone(), root.join("Cache").join("Cache_Data"), root.join("GPUCache"),
                root.join("Code Cache").join("js"), root.join("Code Cache").join("wasm")] {
                review.files(&path, &mut launcher_cache, chromium_cache_name);
            }
        }
        let mut old = Group::manual("old_downloads", "Older installer downloads");
        let mut duplicates = Group::manual("duplicates", "Matching installer copies");
        let duplicates_limited = downloads.is_some_and(|root| review.downloads(root, &mut old, &mut duplicates, compare));
        let mut groups = vec![dumps, epic_cache, launcher_cache, old];
        if compare { groups.push(duplicates); }
        for group in &mut groups {
            if group.summary.id != "duplicates" {
                group.entries.sort_unstable_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.path.cmp(&b.path)));
            }
            group.summary.count = group.entries.len();
        }
        current.scan_id += 1;
        let report = Report { scan_id: current.scan_id, groups: groups.iter().map(|group| group.summary.clone()).collect(),
            skipped: review.skipped, limited: review.limited, duplicates_limited, recycle_bins: Vec::new() };
        current.windows = windows.to_path_buf();
        current.groups = groups;
        current.report = Some(report.clone());
        Ok(report)
    }

    pub(crate) fn entries(&self, group: &str, offset: usize) -> Result<EntryPage, String> {
        let state = self.0.try_lock().map_err(|_| "Wait for the current review to finish.")?;
        let group = state.groups.iter().find(|item| item.summary.id == group).ok_or("Run a cleanup review first.")?;
        Ok(EntryPage {
            entries: group.entries.iter().enumerate().skip(offset).take(PAGE_SIZE).map(|(index, entry)| {
                let mut entry = entry.clone();
                if !group.summary.manual { entry.index = Some(index); }
                entry
            }).collect(),
            total: group.entries.len(),
        })
    }

    pub(crate) fn prepare(&self, scan_id: u64, selected: Vec<Selection>) -> Result<Preview, String> {
        let mut state = self.0.try_lock().map_err(|_| "Wait for the current cleanup operation to finish.")?;
        if state.report.is_none() || scan_id != state.scan_id { return Err("Scan again before reviewing a selection.".into()); }
        state.pending = None;
        let mut selected_paths = BTreeSet::new();
        let mut files = Vec::new();
        let mut skipped = 0;
        let mut bytes: u64 = 0;
        for selection in selected {
            let group = state.groups.iter().find(|group| group.summary.id == selection.group && !group.summary.manual)
                .ok_or("Only recognised caches and application crash dumps can be selected.")?;
            let entries = match selection.index {
                Some(index) => std::slice::from_ref(group.entries.get(index).ok_or("A selected file is no longer available.")?),
                None => group.entries.as_slice(),
            };
            for entry in entries {
                if !selected_paths.insert(entry.path.clone()) { continue; }
                let Some(stamp) = entry.stamp else { skipped += 1; continue };
                let Some(parent) = entry.path.parent() else { skipped += 1; continue };
                let identity = checked_directory(parent, &state.windows)
                    .and_then(|_| cleanup_actions::identify(&entry.path, stamp));
                if let Ok(identity) = identity {
                    bytes = bytes.saturating_add(entry.bytes);
                    files.push((entry.path.clone(), entry.bytes, identity));
                } else {
                    skipped += 1;
                }
            }
        }
        if files.is_empty() { return Err("No selected files are still eligible. Scan again for current results.".into()); }
        state.review_id += 1;
        let id = state.review_id;
        let preview = Preview { id, count: files.len(), bytes, skipped,
            paths: files.iter().take(12).map(|(path, _, _)| path.clone()).collect() };
        state.pending = Some(Plan { id, files });
        Ok(preview)
    }

    pub(crate) fn remove(&self, id: u64, mode: Removal, confirmation: Option<&str>) -> Result<CleanupOutcome, String> {
        let mut state = self.0.try_lock().map_err(|_| "Wait for the current cleanup operation to finish.")?;
        if state.pending.as_ref().is_none_or(|plan| plan.id != id) {
            return Err("Review the selected files before confirming cleanup.".into());
        }
        if matches!(mode, Removal::Permanent) && confirmation != Some("DELETE") {
            return Err("Type DELETE to confirm permanent deletion.".into());
        }
        let apartment = match mode {
            Removal::Recycle => Some(cleanup_actions::RecycleApartment::new().map_err(|error| error.to_string())?),
            Removal::Permanent => None,
        };
        let plan = state.pending.take().ok_or("The review is no longer available.")?;
        let mut removed = BTreeSet::new();
        let mut bytes: u64 = 0;
        let mut skipped = 0;
        let mut errors = Vec::new();
        for (path, length, identity) in plan.files {
            let result = cleanup_actions::pin_directories(&path).map_err(|error| error.to_string()).and_then(|_folders| {
                if let Some(apartment) = &apartment { cleanup_actions::recycle(&path, identity, apartment) }
                else { cleanup_actions::delete_permanently(&path, identity).map_err(|error| error.to_string()) }
            });
            match result {
                Ok(()) => { bytes = bytes.saturating_add(length); removed.insert(path); }
                Err(error) => {
                    skipped += 1;
                    if errors.len() < 8 { errors.push(format!("{}: {error}", path.display())); }
                }
            }
        }
        for group in &mut state.groups {
            if group.summary.manual { continue; }
            group.entries.retain(|entry| !removed.contains(&entry.path));
            group.summary.count = group.entries.len();
            group.summary.bytes = group.entries.iter().map(|entry| entry.bytes).fold(0, u64::saturating_add);
        }
        state.scan_id += 1;
        let mut report = state.report.clone().ok_or("The scan results are no longer available.")?;
        report.scan_id = state.scan_id;
        report.groups = state.groups.iter().map(|group| group.summary.clone()).collect();
        report.include_recycle_bins();
        state.report = Some(report.clone());
        Ok(CleanupOutcome { removed: removed.len(), bytes, skipped, errors, report })
    }

    pub(crate) fn discard(&self, id: u64) -> Result<(), String> {
        let mut state = self.0.try_lock().map_err(|_| "Wait for the current cleanup operation to finish.")?;
        if state.pending.as_ref().is_some_and(|plan| plan.id == id) { state.pending = None; }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "Requires the Windows desktop Recycle Bin"]
    fn recycles_selected_files_through_cleanup_review() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("target")
            .join(format!("nyx-recycle-review-{}", std::process::id()));
        let dumps = root.join("CrashDumps");
        fs::create_dir_all(&dumps).unwrap();
        let path = dumps.join(format!("NYX-disposable-test.exe.{}.dmp", std::process::id()));
        fs::write(&path, b"Disposable NYX cleanup test").unwrap();
        let review = CleanupReview::default();
        let mixed = PathBuf::from(root.to_str().unwrap().replace('\\', "/"));
        let report = review.scan(&mixed, &root.join("Windows"), None, false).unwrap();
        let preview = review.prepare(report.scan_id, vec![Selection { group: "dumps".into(), index: None }]).unwrap();
        assert!(preview.paths[0].to_str().unwrap().contains('/'));
        let drive = root.ancestors().last().unwrap();
        let before = recycle_bins().into_iter().find(|bin| bin.drive == drive).unwrap().items;
        let outcome = std::thread::spawn(move || review.remove(preview.id, Removal::Recycle, None)).join().unwrap();
        let remaining = path.exists();
        if remaining { fs::remove_file(&path).unwrap(); }
        fs::remove_dir(dumps).unwrap();
        fs::remove_dir(&root).unwrap();
        let outcome = outcome.unwrap();
        assert_eq!((outcome.removed, outcome.skipped, remaining), (1, 0, false), "{:?}", outcome.errors);
        let after = outcome.report.recycle_bins.iter().find(|bin| bin.drive == drive).unwrap().items;
        assert_eq!(after, before + 1, "Windows did not report the new Recycle Bin item");
    }

    #[test]
    fn reviews_only_recognised_files_and_keeps_the_exact_paths() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("target")
            .join(format!("nyx-cleanup-review-{}", std::process::id()));
        let dumps = root.join("CrashDumps");
        let steam = root.join("Steam");
        let cache = steam.join("appcache").join("httpcache").join("00");
        let windows = root.join("Windows");
        let protected = windows.join("Steam").join("appcache").join("httpcache").join("00");
        let temp = root.join("Temp");
        let downloads = root.join("Downloads");
        let shaders = root.join("D3DSCache");
        for directory in [&dumps, &cache, &protected, &temp, &downloads, &shaders] { fs::create_dir_all(directory).unwrap(); }
        let hash = format!("{}_{}", "0".repeat(40), "a".repeat(40));
        let recognised = [(dumps.join("game.exe.512.dmp"), 64), (cache.join(&hash), 32), (temp.join("WERaa1.tmp.dmp"), 16),
            (shaders.join("a1b2c3d4.bin"), 8), (downloads.join("Setup.msi"), 21), (downloads.join("Setup copy.msi"), 21)];
        let excluded = [dumps.join("settings.ini"), cache.join("game.sav"), temp.join("game.tmp"), protected.join(&hash),
            shaders.join("settings.bin"), downloads.join("save backup.zip"), downloads.join("Different setup.msi")];
        for (path, bytes) in &recognised { fs::write(path, vec![0; *bytes]).unwrap(); }
        for path in &excluded { fs::write(path, [0u8; 90]).unwrap(); }
        fs::write(&excluded[6], [1u8; 21]).unwrap();
        fs::OpenOptions::new().write(true).open(&recognised[4].0).unwrap()
            .set_modified(std::time::SystemTime::now() - Duration::from_secs(31 * 86_400)).unwrap();
        let review = CleanupReview::default();
        let report = review.scan(&root, &windows, Some(&downloads), true).unwrap();
        assert_eq!(report.groups.iter().filter(|group| !group.manual).map(|group| group.bytes).sum::<u64>(), 80);
        let copies = review.entries("duplicates", 0).unwrap();
        assert_eq!(copies.total, 2);
        assert!(copies.entries.iter().all(|entry| entry.match_number == Some(1)));
        assert_eq!(review.entries("old_downloads", 0).unwrap().entries[0].path, recognised[4].0);
        assert!(!report.duplicates_limited);
        for group in ["steam_cache", "shaders"] {
            assert!(review.entries(group, 0).is_err());
            assert!(review.prepare(report.scan_id, vec![Selection { group: group.into(), index: None }]).is_err());
        }
        assert!(review.prepare(report.scan_id, vec![Selection { group: "duplicates".into(), index: None }]).is_err());
        assert!(review.prepare(report.scan_id + 1, vec![Selection { group: "dumps".into(), index: Some(0) }]).is_err());
        let preview = review.prepare(report.scan_id, vec![Selection { group: "dumps".into(), index: Some(0) }]).unwrap();
        assert!(review.remove(preview.id, Removal::Permanent, None).is_err());
        assert!(recognised[0].0.is_file());
        review.discard(preview.id).unwrap();
        assert!(review.remove(preview.id, Removal::Permanent, Some("DELETE")).is_err());
        let preview = review.prepare(report.scan_id, vec![Selection { group: "dumps".into(), index: Some(0) }]).unwrap();
        let outcome = review.remove(preview.id, Removal::Permanent, Some("DELETE")).unwrap();
        assert_eq!((outcome.removed, outcome.bytes, outcome.skipped), (1, 64, 0));
        assert!(!recognised[0].0.exists());
        for (index, (path, _)) in recognised.into_iter().enumerate() {
            if index != 0 { assert!(path.is_file()); fs::remove_file(path).unwrap(); }
        }
        for path in excluded { assert!(path.is_file()); fs::remove_file(path).unwrap(); }
        for directory in [protected, windows.join("Steam/appcache/httpcache"), windows.join("Steam/appcache"),
            windows.join("Steam"), windows, cache, steam.join("appcache/httpcache"), steam.join("appcache"), steam,
            downloads, shaders, dumps, temp, root] {
            fs::remove_dir(directory).unwrap();
        }
    }
}
