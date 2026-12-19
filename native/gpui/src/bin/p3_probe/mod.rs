//! Shared filesystem operations for the two P3 probes that own a fresh fixture.
use std::{fs::{self, OpenOptions}, io::{self, Write}, path::{Component, Path, PathBuf}};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, MetadataExt};

pub fn absolute(path: impl AsRef<Path>) -> Result<PathBuf, &'static str> {
    let path = path.as_ref();
    if path.components().any(|c| matches!(c, Component::CurDir | Component::ParentDir)) {
        return Err("normalized absolute UTF-8 paths required");
    }
    path.to_str().and_then(pion_native_dev::native_paths::normalize_cwd)
        .map(|s| node_path(s.into())).ok_or("normalized absolute UTF-8 paths required")
}

pub fn canonical(path: &Path) -> io::Result<PathBuf> {
    fs::canonicalize(path).map(node_path)
}

// Rust returns verbatim Win32 paths. The fixture and Node use drive/UNC paths.
fn node_path(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    if let Some(s) = path.to_str() {
        if let Some(unc) = s.strip_prefix(r"\\?\UNC\") { return format!(r"\\{unc}").into(); }
        if let Some(drive) = s.strip_prefix(r"\\?\").filter(|s| Path::new(s).is_absolute()) {
            return drive.into();
        }
    }
    path
}

pub fn create_dir(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    { fs::DirBuilder::new().mode(0o700).create(path) }
    #[cfg(windows)]
    { fs::create_dir(path) } // Inherit the parent directory ACL.
}

pub fn write_new(path: &Path, bytes: &[u8]) -> Result<(), &'static str> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)
        .map_err(|_| "exclusive fixture create failed")?;
    file.write_all(bytes).and_then(|_| file.sync_all()).map_err(|_| "fixture write failed")
}

#[cfg(unix)]
pub type Identity = (u64, u64);
#[cfg(windows)]
pub type Identity = [u64; 3]; // FILE_ID_INFO: volume serial and 128-bit file ID.

pub fn root_identity(path: &Path) -> io::Result<Identity> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_dir() { return Err(io::ErrorKind::NotADirectory.into()); }
    #[cfg(unix)]
    { Ok((metadata.dev(), metadata.ino())) }
    #[cfg(windows)]
    {
        use std::os::windows::{fs::OpenOptionsExt, io::{AsRawHandle, RawHandle}};
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetFileInformationByHandleEx(file: RawHandle, class: i32, info: *mut Identity, size: u32) -> i32;
        }
        const FILE_ID_INFO: i32 = 18;
        const BACKUP_SEMANTICS: u32 = 0x0200_0000;
        const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        let file = OpenOptions::new().access_mode(0).custom_flags(BACKUP_SEMANTICS | OPEN_REPARSE_POINT).open(path)?;
        let mut id = Identity::default();
        if unsafe { GetFileInformationByHandleEx(file.as_raw_handle(), FILE_ID_INFO, &mut id, size_of::<Identity>() as u32) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(id)
    }
}
