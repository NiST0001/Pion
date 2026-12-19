//! File identity and close receipts for the shared preferences transaction.
use std::{fs::{File, OpenOptions}, io, path::Path};
#[cfg(unix)]
use std::os::unix::{fs::{MetadataExt, OpenOptionsExt}, io::IntoRawFd};
#[cfg(windows)]
use std::os::windows::{fs::{MetadataExt, OpenOptionsExt}, io::{AsRawHandle, IntoRawHandle, RawHandle}};

#[cfg(unix)]
type Identity = (u64, u64);

// The stable Windows MetadataExt lacks the volume and file ID. Query FILE_ID_INFO
// on the open handle so a replacement at the same path keeps its own identity.
#[cfg(windows)]
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Identity { volume: u64, id: [u8; 16] }

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetFileInformationByHandleEx(file: RawHandle, class: u32, info: *mut std::ffi::c_void, size: u32) -> i32;
    fn CloseHandle(file: RawHandle) -> i32;
}

pub(super) fn open(path: &Path) -> io::Result<File> {
    #[cfg(unix)]
    let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK;
    #[cfg(windows)]
    let flags = 0x0020_0000; // FILE_FLAG_OPEN_REPARSE_POINT
    OpenOptions::new().read(true).custom_flags(flags).open(path)
}

pub(super) fn create_new(path: &Path) -> io::Result<File> {
    // Windows also queries file information through these writer handles.
    OpenOptions::new().read(cfg!(windows)).write(true).create_new(true).open(path)
}

pub(super) fn close(file: File) -> io::Result<()> {
    // Consume the descriptor/handle once, including when the OS reports an error.
    #[cfg(unix)]
    let ok = unsafe { libc::close(file.into_raw_fd()) } == 0;
    #[cfg(windows)]
    let ok = unsafe { CloseHandle(file.into_raw_handle()) } != 0;
    if ok { Ok(()) } else { Err(io::Error::last_os_error()) }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Stamp {
    pub id: Identity,
    pub len: u64,
    pub regular: bool,
    #[cfg(unix)]
    times: [(i64, i64); 2],
    #[cfg(windows)]
    times: [u64; 2],
}

#[cfg(unix)]
impl Stamp {
    fn of(m: std::fs::Metadata) -> Self {
        Self { id: (m.dev(), m.ino()), len: m.len(), regular: m.is_file(),
            times: [(m.mtime(), m.mtime_nsec()), (m.ctime(), m.ctime_nsec())] }
    }
    pub fn file(file: &File) -> io::Result<Self> { file.metadata().map(Self::of) }
    pub fn source(path: &Path) -> io::Result<Self> { std::fs::metadata(path).map(Self::of) }
    pub fn named(path: &Path) -> io::Result<Self> { std::fs::symlink_metadata(path).map(Self::of) }
}

#[cfg(windows)]
impl Stamp {
    pub fn file(file: &File) -> io::Result<Self> {
        const FILE_ID_INFO: u32 = 18;
        let mut id = Identity::default();
        let size = size_of::<Identity>() as u32;
        if unsafe { GetFileInformationByHandleEx(file.as_raw_handle(), FILE_ID_INFO, std::ptr::from_mut(&mut id).cast(), size) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let m = file.metadata()?;
        Ok(Self { id, len: m.len(), regular: m.is_file(), times: [m.last_write_time(), m.creation_time()] })
    }
    pub fn source(path: &Path) -> io::Result<Self> { Self::named(path) }
    pub fn named(path: &Path) -> io::Result<Self> {
        let file = open(path)?;
        let stamp = Self::file(&file);
        close(file)?;
        stamp
    }
}
