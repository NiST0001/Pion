//! The pipe guardian owns a private directory per window. Only transfer
//! metadata crosses G1; an unconfirmed shutdown leaves its entries in place.
use serde_json::{Value, json};
use std::{fs::{self, File, OpenOptions}, io::{self, Write}, path::Path};
pub(crate) use platform::Namespace;

pub(crate) const MAX_BYTES: usize = isize::MAX as usize;
const UNKNOWN: &str = "clipboard transfer cleanup unconfirmed";
const UNAVAILABLE: &str = "clipboard transfer unavailable";
type Identity = (u64, u64);
pub(crate) struct Staged { nonce: String, identity: Identity }

pub(crate) fn nonce() -> io::Result<String> {
    let mut bytes = [0u8; 16];
    platform::random(&mut bytes)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

impl Namespace {
    pub(crate) fn stage(&self, sequence: u64, mime: &str, bytes: &[u8]) -> Result<(Staged, Value), &'static str> {
        if bytes.is_empty() || !matches!(mime, "image/png" | "image/jpeg") { return Err(UNAVAILABLE); }
        let nonce = nonce().map_err(|_| UNAVAILABLE)?;
        let mut file = self.create_file(&nonce).map_err(|_| UNAVAILABLE)?;
        let identity = platform::identity(&file);
        let written = identity.is_ok() && file.write_all(bytes).is_ok()
            && platform::seal(&file, bytes.len() as u64).unwrap_or(false);
        // Consume the writer once. An unknown close never publishes a capability.
        if !platform::close(file) { return Err(UNKNOWN); }
        let staged = Staged { nonce, identity: identity.map_err(|_| UNKNOWN)? };
        if !written {
            self.remove(&staged)?;
            return Err(UNAVAILABLE);
        }
        let (dev, ino) = staged.identity;
        let transfer = json!({"nonce": &staged.nonce, "sequence": sequence, "mimeType": mime,
            "byteLength": bytes.len(), "identity": format!("{dev}:{ino}")});
        Ok((staged, transfer))
    }
}

pub(crate) fn close_unknown(code: &str) -> bool { code == UNKNOWN }

#[cfg(unix)]
mod platform {
    use super::*;
    use std::{ffi::{CStr, CString}, io::Read, os::{fd::{AsRawFd, FromRawFd, IntoRawFd},
        unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt}}};

    pub(super) fn random(bytes: &mut [u8; 16]) -> io::Result<()> {
        File::open("/dev/urandom")?.read_exact(bytes)
    }
    pub(super) fn identity(file: &File) -> io::Result<Identity> {
        let stat = file.metadata()?;
        Ok((stat.dev(), stat.ino()))
    }
    pub(super) fn seal(file: &File, length: u64) -> io::Result<bool> {
        file.set_permissions(fs::Permissions::from_mode(0o400))?;
        let stat = file.metadata()?;
        Ok(stat.len() == length && stat.nlink() == 1 && stat.mode() & 0o7777 == 0o400)
    }
    pub(super) fn close(file: File) -> bool { unsafe { libc::close(file.into_raw_fd()) == 0 } }

    // Keep both directories anchored to their FDs on Linux and macOS.
    fn open_at(parent: &File, name: &CStr, flags: i32) -> io::Result<File> {
        let fd = unsafe { libc::openat(parent.as_raw_fd(), name.as_ptr(),
            flags | libc::O_NOFOLLOW | libc::O_CLOEXEC, 0o600) };
        if fd < 0 { return Err(io::Error::last_os_error()); }
        Ok(unsafe { File::from_raw_fd(fd) })
    }
    fn remove_at(parent: &File, name: &CStr, expected: Identity, directory: bool) -> Result<(), &'static str> {
        let fd = parent.as_raw_fd();
        let mut stat = std::mem::MaybeUninit::uninit();
        if unsafe { libc::fstatat(fd, name.as_ptr(), stat.as_mut_ptr(), libc::AT_SYMLINK_NOFOLLOW) } != 0 {
            return Err(UNKNOWN);
        }
        let stat = unsafe { stat.assume_init() };
        let kind = if directory { libc::S_IFDIR } else { libc::S_IFREG };
        if stat.st_mode & libc::S_IFMT != kind || (!directory && stat.st_nlink != 1)
            || (stat.st_dev as u64, stat.st_ino as u64) != expected { return Err(UNKNOWN); }
        let flags = if directory { libc::AT_REMOVEDIR } else { 0 };
        if unsafe { libc::unlinkat(fd, name.as_ptr(), flags) } != 0 { return Err(UNKNOWN); }
        Ok(())
    }

    pub(crate) struct Namespace { root: File, name: CString, directory: File }
    impl Namespace {
        pub(crate) fn create(profile: &Path, window: &str) -> Result<Self, &'static str> {
            let root = OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
                .open(fs::canonicalize(profile).map_err(|_| UNAVAILABLE)?).map_err(|_| UNAVAILABLE)?;
            let name = CString::new(format!(".pion-clipboard-{window}")).map_err(|_| UNAVAILABLE)?;
            if unsafe { libc::mkdirat(root.as_raw_fd(), name.as_ptr(), 0o700) } != 0 { return Err(UNAVAILABLE); }
            let directory = open_at(&root, &name, libc::O_RDONLY | libc::O_DIRECTORY).map_err(|_| UNKNOWN)?;
            let stat = directory.metadata().map_err(|_| UNKNOWN)?;
            if stat.uid() != unsafe { libc::geteuid() } || stat.mode() & 0o7777 != 0o700 { return Err(UNKNOWN); }
            Ok(Self { root, name, directory })
        }
        pub(super) fn create_file(&self, name: &str) -> io::Result<File> {
            open_at(&self.directory, &CString::new(name)?, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL)
        }
        pub(crate) fn remove(&self, staged: &Staged) -> Result<(), &'static str> {
            let name = CString::new(staged.nonce.as_str()).map_err(|_| UNKNOWN)?;
            remove_at(&self.directory, &name, staged.identity, false)
        }
        pub(crate) fn finish(self) -> Result<(), &'static str> {
            remove_at(&self.root, &self.name, identity(&self.directory).map_err(|_| UNKNOWN)?, true)
        }
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::{os::windows::{fs::OpenOptionsExt, io::{AsRawHandle, IntoRawHandle, RawHandle}}, path::PathBuf};

    const DELETE: u32 = 0x10000;
    const READ_ATTRIBUTES: u32 = 0x80;
    const WRITE_ATTRIBUTES: u32 = 0x100;
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const REPARSE_POINT: u32 = 0x400;
    const DIRECTORY: u32 = 0x10;

    #[repr(C)]
    #[derive(Default)]
    struct FileInfo { attributes: u32, times: [u32; 6], volume: u32, size: [u32; 2], links: u32, high: u32, low: u32 }
    impl FileInfo {
        fn id(&self) -> Identity { (self.volume.into(), (u64::from(self.high) << 32) | u64::from(self.low)) }
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandle(file: RawHandle, info: *mut FileInfo) -> i32;
        fn SetFileInformationByHandle(file: RawHandle, class: i32, info: *const u8, size: u32) -> i32;
        fn CloseHandle(file: RawHandle) -> i32;
    }
    #[link(name = "bcrypt")]
    unsafe extern "system" {
        fn BCryptGenRandom(provider: RawHandle, buffer: *mut u8, size: u32, flags: u32) -> i32;
    }
    pub(super) fn random(bytes: &mut [u8; 16]) -> io::Result<()> {
        const SYSTEM_PREFERRED_RNG: u32 = 2;
        let status = unsafe { BCryptGenRandom(std::ptr::null_mut(), bytes.as_mut_ptr(), bytes.len() as u32, SYSTEM_PREFERRED_RNG) };
        if status == 0 { Ok(()) } else { Err(io::Error::from_raw_os_error(status)) }
    }
    fn info(file: &File) -> io::Result<FileInfo> {
        let mut info = FileInfo::default();
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(info)
    }
    pub(super) fn identity(file: &File) -> io::Result<Identity> { Ok(info(file)?.id()) }
    pub(super) fn seal(file: &File, length: u64) -> io::Result<bool> {
        let mut permissions = file.metadata()?.permissions();
        permissions.set_readonly(true);
        file.set_permissions(permissions)?;
        let stat = file.metadata()?;
        Ok(stat.len() == length && stat.permissions().readonly() && info(file)?.links == 1)
    }
    pub(super) fn close(file: File) -> bool { unsafe { CloseHandle(file.into_raw_handle()) != 0 } }

    fn directory(path: &Path, access: u32) -> io::Result<File> {
        // Hold the named directory against rename through the guardian's lifetime.
        let file = OpenOptions::new().access_mode(READ_ATTRIBUTES | access).share_mode(3)
            .custom_flags(BACKUP_SEMANTICS | OPEN_REPARSE_POINT).open(path)?;
        if info(&file)?.attributes & (REPARSE_POINT | DIRECTORY) != DIRECTORY {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        Ok(file)
    }
    // FileDispositionInfo removes the verified handle, never a reopened name.
    fn remove_handle(file: File) -> Result<(), &'static str> {
        const FILE_DISPOSITION_INFO: i32 = 4;
        let marked = unsafe { SetFileInformationByHandle(file.as_raw_handle(), FILE_DISPOSITION_INFO, &1, 1) };
        if !close(file) || marked == 0 { return Err(UNKNOWN); }
        Ok(())
    }
    pub(crate) struct Namespace { _root: File, path: PathBuf, directory: File }
    impl Namespace {
        pub(crate) fn create(profile: &Path, window: &str) -> Result<Self, &'static str> {
            let profile = fs::canonicalize(profile).map_err(|_| UNAVAILABLE)?;
            let root = directory(&profile, 0).map_err(|_| UNAVAILABLE)?;
            let path = profile.join(format!(".pion-clipboard-{window}"));
            fs::create_dir(&path).map_err(|_| UNAVAILABLE)?; // Inherit the profile's ACL.
            let directory = directory(&path, DELETE).map_err(|_| UNKNOWN)?;
            Ok(Self { _root: root, path, directory })
        }
        pub(super) fn create_file(&self, name: &str) -> io::Result<File> {
            OpenOptions::new().read(true).write(true).create_new(true).open(self.path.join(name))
        }
        pub(crate) fn remove(&self, staged: &Staged) -> Result<(), &'static str> {
            let file = OpenOptions::new().access_mode(DELETE | READ_ATTRIBUTES | WRITE_ATTRIBUTES)
                .custom_flags(OPEN_REPARSE_POINT).open(self.path.join(&staged.nonce)).map_err(|_| UNKNOWN)?;
            let stat = info(&file).map_err(|_| UNKNOWN)?;
            if stat.attributes & (REPARSE_POINT | DIRECTORY) != 0 || stat.links != 1 || stat.id() != staged.identity {
                return Err(UNKNOWN);
            }
            let mut permissions = file.metadata().map_err(|_| UNKNOWN)?.permissions();
            permissions.set_readonly(false);
            file.set_permissions(permissions).map_err(|_| UNKNOWN)?;
            remove_handle(file)
        }
        pub(crate) fn finish(self) -> Result<(), &'static str> { remove_handle(self.directory) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;

    #[test]
    fn stages_once_in_owned_namespace_and_never_cleans_up_a_substitute() {
        let root = std::env::temp_dir().join(format!("pion-transfer-test-{}", nonce().unwrap()));
        fs::create_dir(&root).unwrap();
        let window = nonce().unwrap();
        let namespace = Namespace::create(&root, &window).unwrap();
        assert_eq!(Namespace::create(&root, &window).err(), Some(UNAVAILABLE));
        let original = b"original bytes";
        let (file, metadata) = namespace.stage(1, "image/png", original).unwrap();
        let path = root.join(format!(".pion-clipboard-{window}")).join(&file.nonce);
        assert_eq!(fs::read(&path).unwrap(), original);
        assert!(fs::metadata(&path).unwrap().permissions().readonly());
        #[cfg(unix)]
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o400);
        let (dev, ino) = file.identity;
        assert_eq!(metadata, json!({"sequence":1,"nonce":file.nonce,"byteLength":original.len(),
            "mimeType":"image/png","identity":format!("{dev}:{ino}")}));
        let moved = root.join("original");
        fs::rename(&path, &moved).unwrap();
        fs::write(&path, b"substitute").unwrap();
        assert_eq!(namespace.remove(&file), Err(UNKNOWN));
        assert_eq!(fs::read(&path).unwrap(), b"substitute");
        fs::remove_file(&path).unwrap();
        fs::rename(&moved, &path).unwrap();
        namespace.remove(&file).unwrap();
        namespace.finish().unwrap();
        fs::remove_dir(root).unwrap();
    }
}
