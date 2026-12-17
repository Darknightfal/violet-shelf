use serde::{Deserialize, Serialize};
use std::{
    fs::{self, Metadata, ReadDir},
    os::windows::fs::MetadataExt,
    path::{Component, Path, PathBuf, Prefix},
    sync::{atomic::{AtomicBool, AtomicU64, Ordering}, Arc, Mutex},
    time::{Duration, Instant},
};

const MAX_FOLDERS: usize = 120_000;
const MAX_DEPTH: usize = 256;
const PAGE_SIZE: usize = 60;

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Phase { Scanning, Complete, Cancelled, Limited, Failed }

#[derive(Clone, Copy, Default, Serialize)]
struct Progress {
    folders: u64,
    files: u64,
    bytes: u64,
    skipped_links: u64,
    unreadable: u64,
}

#[derive(Serialize)]
struct FolderRow {
    id: usize,
    name: String,
    bytes: u64,
    files: u64,
    children: usize,
    unreadable: bool,
    path: Option<String>,
}

#[derive(Serialize)]
struct Crumb {
    id: usize,
    name: String,
}

#[derive(Serialize)]
struct TopFolder {
    #[serde(flatten)]
    folder: FolderRow,
    trail: Vec<Crumb>,
}

struct Folder {
    parent: Option<usize>,
    name: String,
    bytes: u64,
    files: u64,
    children: Vec<usize>,
    unreadable: bool,
}

impl Folder {
    fn new(parent: Option<usize>, name: String) -> Self {
        Self { parent, name, bytes: 0, files: 0, children: Vec::new(), unreadable: false }
    }

    fn row(&self, id: usize, path: Option<String>) -> FolderRow {
        FolderRow { id, name: self.name.clone(), bytes: self.bytes, files: self.files,
            children: self.children.len(), unreadable: self.unreadable, path }
    }
}

struct Tree {
    folders: Vec<Folder>,
    largest: Vec<usize>,
}

impl Tree {
    fn trail(&self, id: usize) -> Vec<Crumb> {
        let mut trail = Vec::new();
        let mut current = id;
        while let Some(parent) = self.folders[current].parent {
            trail.push(Crumb { id: current, name: self.folders[current].name.clone() });
            current = parent;
        }
        trail.reverse();
        trail
    }
}

struct View {
    phase: Phase,
    progress: Progress,
    tree: Option<Tree>,
    error: Option<String>,
}

struct Scan {
    id: u64,
    root: PathBuf,
    cancel: AtomicBool,
    view: Mutex<View>,
}

#[derive(Default)]
pub(crate) struct Explorer {
    sequence: AtomicU64,
    active: Mutex<Option<Arc<Scan>>>,
}

#[derive(Serialize)]
pub(crate) struct Snapshot {
    id: u64,
    root: PathBuf,
    phase: Phase,
    progress: Progress,
    largest: Vec<TopFolder>,
    error: Option<String>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Sort { Size, Name, Files }

#[derive(Serialize)]
pub(crate) struct FolderPage {
    rows: Vec<FolderRow>,
    total: usize,
}

pub(crate) fn skip_attributes(metadata: &Metadata) -> bool {
    const SKIP: u32 = 0x400 | 0x1000 | 0x40000 | 0x400000;
    metadata.file_attributes() & SKIP != 0
}

fn open_root(root: &Path) -> Result<ReadDir, String> {
    let prefix = root.components().next();
    if !root.is_absolute() || !matches!(prefix, Some(Component::Prefix(prefix))
        if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_) | Prefix::UNC(_, _) | Prefix::VerbatimUNC(_, _)))
        || root.components().any(|part| matches!(part, Component::ParentDir)) {
        return Err("Select an absolute drive or folder path.".into());
    }
    let ancestors: Vec<_> = root.ancestors().filter(|path| path.has_root()).collect();
    for ancestor in ancestors.into_iter().rev() {
        let metadata = fs::symlink_metadata(ancestor)
            .map_err(|error| format!("Cannot read {}: {error}", ancestor.display()))?;
        if !metadata.is_dir() || skip_attributes(&metadata) {
            return Err(format!("{} is a link, offline folder, or unavailable directory.", ancestor.display()));
        }
    }
    fs::read_dir(root).map_err(|error| format!("Cannot scan {}: {error}", root.display()))
}

fn scan(scan: &Scan) -> Result<(Phase, Progress, Tree), String> {
    let root = open_root(&scan.root)?;
    let mut folders = vec![Folder::new(None, scan.root.display().to_string())];
    let mut stack = vec![(0, root)];
    let mut progress = Progress { folders: 1, ..Progress::default() };
    let mut last_update = Instant::now();
    let phase = loop {
        if scan.cancel.load(Ordering::Relaxed) { break Phase::Cancelled; }
        let Some((parent, entries)) = stack.last_mut() else { break Phase::Complete };
        let parent = *parent;
        let Some(entry) = entries.next() else { stack.pop(); continue; };
        if last_update.elapsed() >= Duration::from_millis(200) {
            if let Ok(mut view) = scan.view.lock() { view.progress = progress; }
            last_update = Instant::now();
        }
        let Ok(entry) = entry else { progress.unreadable += 1; folders[parent].unreadable = true; continue };
        let path = entry.path();
        // Windows supplies entry metadata during enumeration without opening each file.
        let Ok(metadata) = entry.metadata() else {
            progress.unreadable += 1;
            folders[parent].unreadable = true;
            continue;
        };
        if skip_attributes(&metadata) {
            progress.skipped_links += 1;
        } else if metadata.is_dir() {
            if folders.len() >= MAX_FOLDERS || stack.len() >= MAX_DEPTH { break Phase::Limited; }
            let id = folders.len();
            folders.push(Folder::new(Some(parent), entry.file_name().to_string_lossy().into_owned()));
            folders[parent].children.push(id);
            progress.folders += 1;
            let entries = fs::symlink_metadata(&path).and_then(|current| {
                if skip_attributes(&current) || !current.is_dir() {
                    return Err(std::io::Error::other("Directory changed during the scan"));
                }
                fs::read_dir(&path)
            });
            match entries {
                Ok(entries) => stack.push((id, entries)),
                Err(_) => { progress.unreadable += 1; folders[id].unreadable = true; }
            }
        } else if metadata.is_file() {
            let length = metadata.len();
            folders[parent].bytes = folders[parent].bytes.saturating_add(length);
            folders[parent].files += 1;
            progress.files += 1;
            progress.bytes = progress.bytes.saturating_add(length);
        }
    };

    // Children are encountered after their parents, so reverse order accumulates one time.
    for id in (1..folders.len()).rev() {
        let child = &folders[id];
        let (parent, bytes, files) = (child.parent.unwrap_or_default(), child.bytes, child.files);
        folders[parent].bytes = folders[parent].bytes.saturating_add(bytes);
        folders[parent].files += files;
    }
    let mut largest: Vec<_> = (1..folders.len()).filter(|&id| folders[id].bytes > 0).collect();
    largest.sort_unstable_by_key(|&id| (std::cmp::Reverse(folders[id].bytes), id));
    largest.truncate(12);
    Ok((phase, progress, Tree { folders, largest }))
}

impl Explorer {
    fn get(&self, id: u64) -> Result<Arc<Scan>, String> {
        self.active.lock().map_err(|_| "Storage Explorer is unavailable.")?.as_ref()
            .filter(|scan| scan.id == id).cloned().ok_or_else(|| "This scan is no longer available.".into())
    }

    pub(crate) fn start(&self, root: PathBuf) -> Result<u64, String> {
        let mut active = self.active.lock().map_err(|_| "Storage Explorer is unavailable.")?;
        if let Some(scan) = active.as_ref() {
            if matches!(scan.view.lock().map_err(|_| "Could not read the current scan.")?.phase, Phase::Scanning) {
                return Err("Wait for the current scan to finish or cancel it.".into());
            }
        }
        let id = self.sequence.fetch_add(1, Ordering::Relaxed) + 1;
        let job = Arc::new(Scan { id, root, cancel: AtomicBool::new(false), view: Mutex::new(View {
            phase: Phase::Scanning, progress: Progress::default(), tree: None, error: None,
        }) });
        *active = Some(job.clone());
        tauri::async_runtime::spawn_blocking(move || {
            let result = scan(&job);
            if let Ok(mut view) = job.view.lock() {
                match result {
                    Ok((phase, progress, tree)) => {
                        view.phase = phase;
                        view.progress = progress;
                        view.tree = Some(tree);
                    }
                    Err(error) => { view.phase = Phase::Failed; view.error = Some(error); }
                }
            }
        });
        Ok(id)
    }

    pub(crate) fn snapshot(&self, id: u64) -> Result<Snapshot, String> {
        let job = self.get(id)?;
        let view = job.view.lock().map_err(|_| "Could not read the scan.")?;
        let largest = view.tree.as_ref().map(|tree| tree.largest.iter().map(|&id| {
            let trail = tree.trail(id);
            let mut path = job.root.clone();
            path.extend(trail.iter().map(|crumb| &crumb.name));
            TopFolder { folder: tree.folders[id].row(id, Some(path.display().to_string())), trail }
        }).collect()).unwrap_or_default();
        Ok(Snapshot { id, root: job.root.clone(), phase: view.phase, progress: view.progress, largest, error: view.error.clone() })
    }

    pub(crate) fn current(&self) -> Result<Option<Snapshot>, String> {
        let id = self.active.lock().map_err(|_| "Storage Explorer is unavailable.")?.as_ref().map(|scan| scan.id);
        id.map(|id| self.snapshot(id)).transpose()
    }

    pub(crate) fn cancel(&self, id: u64) -> Result<(), String> {
        self.get(id)?.cancel.store(true, Ordering::Relaxed);
        Ok(())
    }

    pub(crate) fn folders(&self, id: u64, parent: usize, sort: Sort, descending: bool, offset: usize) -> Result<FolderPage, String> {
        let job = self.get(id)?;
        let view = job.view.lock().map_err(|_| "Could not read the scan.")?;
        let tree = view.tree.as_ref().ok_or("This scan has no folder results yet.")?;
        let mut children = tree.folders.get(parent).ok_or("This folder is unavailable.")?.children.clone();
        children.sort_unstable_by(|&a, &b| {
            let (a, b) = (&tree.folders[a], &tree.folders[b]);
            let order = match sort {
                Sort::Name => a.name.cmp(&b.name),
                Sort::Files => a.files.cmp(&b.files),
                Sort::Size => a.bytes.cmp(&b.bytes),
            };
            (if descending { order.reverse() } else { order }).then_with(|| a.name.cmp(&b.name))
        });
        let total = children.len();
        let rows = children.into_iter().skip(offset).take(PAGE_SIZE).map(|id| tree.folders[id].row(id, None)).collect();
        Ok(FolderPage { rows, total })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_logical_bytes_and_skips_links_when_available() {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("target")
            .join(format!("nyx-storage-scan-test-{}", std::process::id()));
        let parent = fixture.join("Large");
        let child = parent.join("Nested");
        fs::create_dir_all(&child).unwrap();
        fs::create_dir(fixture.join("Small")).unwrap();
        fs::write(fixture.join("root.bin"), [0u8; 7]).unwrap();
        fs::write(child.join("nested.bin"), [0u8; 48]).unwrap();
        fs::write(fixture.join("Small").join("small.bin"), [0u8; 13]).unwrap();
        let link = fixture.join("Loop");
        let linked = std::os::windows::fs::symlink_dir(&fixture, &link).is_ok();
        let job = Scan { id: 1, root: fixture.clone(), cancel: AtomicBool::new(false),
            view: Mutex::new(View { phase: Phase::Scanning, progress: Progress::default(), tree: None, error: None }) };
        let (phase, progress, tree) = scan(&job).unwrap();
        assert!(matches!(phase, Phase::Complete));
        assert_eq!((progress.folders, progress.files, progress.bytes), (4, 3, 68));
        assert_eq!(progress.skipped_links, u64::from(linked));
        assert_eq!(tree.folders[0].bytes, 68);
        assert_eq!(tree.folders[tree.largest[0]].bytes, 48);
        let nested = tree.folders.iter().position(|folder| folder.name == "Nested").unwrap();
        assert_eq!(tree.trail(nested).iter().map(|crumb| crumb.name.as_str()).collect::<Vec<_>>(), vec!["Large", "Nested"]);
        let explorer = Explorer { sequence: AtomicU64::new(1), active: Mutex::new(Some(Arc::new(Scan {
            id: 1, root: fixture.clone(), cancel: AtomicBool::new(false),
            view: Mutex::new(View { phase, progress, tree: Some(tree), error: None }),
        }))) };
        let rows = explorer.folders(1, 0, Sort::Size, false, 0).unwrap().rows;
        assert_eq!(rows.iter().map(|row| (&*row.name, row.bytes)).collect::<Vec<_>>(), vec![("Small", 13), ("Large", 48)]);
        job.cancel.store(true, Ordering::Relaxed);
        assert!(matches!(scan(&job).unwrap().0, Phase::Cancelled));
        if linked { fs::remove_dir(link).unwrap(); }
        fs::remove_file(child.join("nested.bin")).unwrap();
        fs::remove_file(fixture.join("Small").join("small.bin")).unwrap();
        fs::remove_file(fixture.join("root.bin")).unwrap();
        fs::remove_dir(child).unwrap();
        fs::remove_dir(parent).unwrap();
        fs::remove_dir(fixture.join("Small")).unwrap();
        fs::remove_dir(fixture).unwrap();
    }
}
