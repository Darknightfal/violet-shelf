use crate::storage_explorer::skip_attributes;
use std::{
    fs::{File, Metadata, OpenOptions},
    io,
    os::windows::{ffi::OsStrExt, fs::{MetadataExt, OpenOptionsExt}, io::AsRawHandle},
    path::{Path, PathBuf},
    sync::{atomic::{AtomicBool, Ordering}, Arc, Mutex},
};
use windows::{
    core::{implement, Error, HRESULT, PCWSTR, Ref, Result},
    Win32::{
        System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED},
        UI::Shell::{
            FileOperation, IFileOperation, IFileOperationProgressSink, IFileOperationProgressSink_Impl, IShellItem,
            SHCreateItemFromParsingName, FOFX_ADDUNDORECORD, FOFX_EARLYFAILURE, FOFX_RECYCLEONDELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION,
            FOF_NOERRORUI, FOF_SILENT, TSF_DELETE_RECYCLE_IF_POSSIBLE,
        },
    },
};
use windows_sys::Win32::Storage::FileSystem::{
    FileDispositionInfo, GetFileInformationByHandle, SetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    FILE_DISPOSITION_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
};

const DELETE_ACCESS: u32 = 0x0001_0000;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stamp {
    bytes: u64,
    created: u64,
    written: u64,
}

impl Stamp {
    pub(crate) fn from(metadata: &Metadata) -> Self {
        Self { bytes: metadata.len(), created: metadata.creation_time(), written: metadata.last_write_time() }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Identity {
    volume: u32,
    index: u64,
    stamp: Stamp,
    directory: bool,
}

fn open_candidate(path: &Path, deleting: bool, directory: bool) -> io::Result<(File, Identity)> {
    let file = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES | if deleting { DELETE_ACCESS } else { 0 })
        .share_mode(if deleting { FILE_SHARE_READ } else { FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE })
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | if directory { FILE_FLAG_BACKUP_SEMANTICS } else { 0 }).open(path)?;
    let metadata = file.metadata()?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 { return Err(io::Error::last_os_error()); }
    const SYSTEM: u32 = 0x4;
    if (if directory { deleting || !metadata.is_dir() } else { !metadata.is_file() || info.nNumberOfLinks != 1 }) || skip_attributes(&metadata) || metadata.file_attributes() & SYSTEM != 0 {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "Protected, linked, or offline file"));
    }
    let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    Ok((file, Identity { volume: info.dwVolumeSerialNumber, index, directory, stamp: Stamp::from(&metadata) }))
}

pub(crate) fn folder_identity(path: &Path) -> io::Result<Identity> {
    open_candidate(path, false, true).map(|(_, identity)| identity)
}

pub(crate) fn identify(path: &Path, stamp: Stamp) -> io::Result<Identity> {
    let (_, identity) = open_candidate(path, false, false)?;
    if identity.stamp != stamp { return Err(io::Error::other("File changed after the scan")); }
    Ok(identity)
}

fn verify(path: &Path, expected: Identity, deleting: bool) -> io::Result<File> {
    let (file, actual) = open_candidate(path, deleting, expected.directory)?;
    if actual != expected { return Err(io::Error::other("File changed after review")); }
    Ok(file)
}

pub(crate) fn pin_directories(path: &Path) -> io::Result<Vec<File>> {
    let ancestors: Vec<_> = path.parent().into_iter().flat_map(Path::ancestors).filter(|ancestor| ancestor.has_root()).collect();
    ancestors.into_iter().rev().map(|ancestor| {
        let handle = OpenOptions::new().access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS).open(ancestor)?;
        let metadata = handle.metadata()?;
        if !metadata.is_dir() || skip_attributes(&metadata) {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "Folder changed or is linked or offline"));
        }
        Ok(handle)
    }).collect()
}

pub(crate) fn delete_permanently(path: &Path, identity: Identity) -> io::Result<()> {
    let file = verify(path, identity, true)?;
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    if unsafe { SetFileInformationByHandle(file.as_raw_handle(), FileDispositionInfo,
        (&info as *const FILE_DISPOSITION_INFO).cast(), std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(crate) struct RecycleApartment;

impl RecycleApartment {
    pub(crate) fn new() -> Result<Self> {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?; }
        Ok(Self)
    }
}

impl Drop for RecycleApartment {
    fn drop(&mut self) { unsafe { CoUninitialize(); } }
}

fn recycle_allowed(flags: u32) -> bool { flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 != 0 }

#[implement(IFileOperationProgressSink)]
struct RecycleOnly {
    path: PathBuf,
    expected: Identity,
    completed: Arc<AtomicBool>,
    failure: Arc<Mutex<Option<String>>>,
}

impl IFileOperationProgressSink_Impl for RecycleOnly_Impl {
    fn StartOperations(&self) -> Result<()> { Ok(()) }
    fn FinishOperations(&self, _result: HRESULT) -> Result<()> { Ok(()) }
    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
    fn PreMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
    fn PreCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
    fn PreDeleteItem(&self, flags: u32, _: Ref<IShellItem>) -> Result<()> {
        let check = if recycle_allowed(flags) {
            verify(&self.path, self.expected, false).map(|_| ()).map_err(|error| error.to_string())
        } else {
            Err("Windows did not offer to recycle this file.".into())
        };
        if let Err(reason) = check {
            *self.failure.lock().unwrap() = Some(reason);
            return Err(Error::from_hresult(HRESULT(0x80004004_u32 as i32)));
        }
        Ok(())
    }
    fn PostDeleteItem(&self, flags: u32, _: Ref<IShellItem>, result: HRESULT, recycled: Ref<IShellItem>) -> Result<()> {
        if recycle_allowed(flags) && result.is_ok() && !recycled.is_null() {
            self.completed.store(true, Ordering::Relaxed);
        } else if let Err(error) = result.ok() {
            self.failure.lock().unwrap().get_or_insert_with(|| error.to_string());
        }
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: &PCWSTR, _: u32, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
    fn UpdateProgress(&self, _: u32, _: u32) -> Result<()> { Ok(()) }
    fn ResetTimer(&self) -> Result<()> { Ok(()) }
    fn PauseTimer(&self) -> Result<()> { Ok(()) }
    fn ResumeTimer(&self) -> Result<()> { Ok(()) }
}

pub(crate) fn recycle(path: &Path, identity: Identity, _apartment: &RecycleApartment) -> std::result::Result<(), String> {
    verify(path, identity, false).map_err(|error| error.to_string())?;
    // Rust accepts forward slashes in Windows paths, but the Shell parser does not.
    let wide: Vec<_> = path.as_os_str().encode_wide()
        .map(|unit| if unit == u16::from(b'/') { u16::from(b'\\') } else { unit })
        .chain([0]).collect();
    let completed = Arc::new(AtomicBool::new(false));
    let failure = Arc::new(Mutex::new(None));
    let sink: IFileOperationProgressSink = RecycleOnly { path: path.to_path_buf(), expected: identity, completed: completed.clone(), failure: failure.clone() }.into();
    let result = (|| -> Result<()> {
        unsafe {
            let operation: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)?;
            operation.SetOperationFlags(FOF_ALLOWUNDO | FOFX_ADDUNDORECORD | FOFX_RECYCLEONDELETE | FOFX_EARLYFAILURE | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT)?;
            let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None)?;
            operation.DeleteItem(&item, &sink)?;
            operation.PerformOperations()?;
            if operation.GetAnyOperationsAborted()?.as_bool() {
                return Err(Error::from_hresult(HRESULT(0x80004004_u32 as i32)));
            }
        }
        Ok(())
    })();
    if completed.load(Ordering::Relaxed) { return Ok(()); }
    if let Some(reason) = failure.lock().unwrap().take() { return Err(reason); }
    result.map_err(|error| error.to_string())?;
    Err("Windows did not confirm moving this file to the Recycle Bin.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_permanent_fallback_and_changed_files() {
        assert!(!recycle_allowed(0));
        assert!(recycle_allowed(TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32));
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("target")
            .join(format!("nyx-cleanup-action-test-{}", std::process::id()));
        fs_write(&file, b"cache");
        let stamp = Stamp::from(&std::fs::metadata(&file).unwrap());
        let identity = identify(&file, stamp).unwrap();
        fs_write(&file, b"changed cache");
        assert!(delete_permanently(&file, identity).is_err());
        assert!(file.is_file());
        let identity = identify(&file, Stamp::from(&std::fs::metadata(&file).unwrap())).unwrap();
        delete_permanently(&file, identity).unwrap();
        assert!(!file.exists());
    }

    fn fs_write(path: &Path, bytes: &[u8]) { std::fs::write(path, bytes).unwrap(); }

    #[test]
    #[ignore = "Requires a Windows desktop Recycle Bin; only moves a disposable fixture"]
    fn windows_recycles_a_disposable_fixture() {
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("target")
            .join(format!("nyx-recycle-check-{}.tmp", std::process::id()));
        fs_write(&file, b"Disposable NYX Recycle Bin verification");
        let identity = identify(&file, Stamp::from(&std::fs::metadata(&file).unwrap())).unwrap();
        let result = (|| -> std::result::Result<(), String> {
            let _folders = pin_directories(&file).map_err(|error| format!("Folder: {error}"))?;
            let apartment = RecycleApartment::new().map_err(|error| format!("COM: {error}"))?;
            recycle(&file, identity, &apartment)
        })();
        let remaining = file.exists();
        if remaining { std::fs::remove_file(&file).unwrap(); }
        assert!(!remaining && result.is_ok(), "{result:?}; fixture was still at original path: {remaining}");
    }
}
