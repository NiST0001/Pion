//! Linux-only writer for one window's private, temporary attachment handoff.
//! Only the guardian constructs basenames, holds directory FDs and removes entries.
//! This is a cooperating-app capability, not a sandbox against the same Unix UID.
//! Unknown shutdown retains its private staging entry by design, without stale scans.
use std::{fs::{self, File, Metadata, OpenOptions}, io::{self, Read, Write},
    os::{fd::{AsRawFd, IntoRawFd}, unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt}},
    path::{Path, PathBuf}};
use serde_json::{Value, json};

// Vec<u8>'s actual addressable allocation bound, shared with the import caller.
pub(crate) const MAX_BYTES: usize = isize::MAX as usize;
const UNKNOWN: &str = "clipboard transfer cleanup unconfirmed";
const UNAVAILABLE: &str = "clipboard transfer unavailable";

pub(crate) fn nonce() -> io::Result<String> {
    let mut bytes = [0u8; 16];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}
fn id(stat: &Metadata) -> (u64, u64) { (stat.dev(), stat.ino()) }
fn dir(path: &Path) -> io::Result<File> {
    OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(path)
}
fn anchored(file: &File) -> PathBuf { PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd())) }

pub(crate) struct Namespace {
    root: File,
    name: String,
    directory: File,
}
pub(crate) struct Staged { nonce: String, identity: (u64, u64) }

impl Namespace {
    pub(crate) fn create(profile: &Path, window: &str) -> Result<Self, &'static str> {
        let root = dir(&fs::canonicalize(profile).map_err(|_| UNAVAILABLE)?).map_err(|_| UNAVAILABLE)?;
        let name = format!(".pion-clipboard-{window}");
        let path = anchored(&root).join(&name);
        fs::DirBuilder::new().mode(0o700).create(&path).map_err(|_| UNAVAILABLE)?;
        // Failure after mkdir retains the unknown entry; never remove a substitute.
        let directory = dir(&path).map_err(|_| UNKNOWN)?;
        let stat = directory.metadata().map_err(|_| UNKNOWN)?;
        if stat.uid() != unsafe { libc::geteuid() } || stat.mode() & 0o7777 != 0o700 { return Err(UNKNOWN); }
        Ok(Self { root, name, directory })
    }

    pub(crate) fn stage(&self, sequence: u64, mime: &str, bytes: &[u8]) -> Result<(Staged, Value), &'static str> {
        if bytes.is_empty() || !matches!(mime, "image/png" | "image/jpeg") { return Err(UNAVAILABLE); }
        let nonce = nonce().map_err(|_| UNAVAILABLE)?;
        let path = anchored(&self.directory).join(&nonce);
        let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600)
            .custom_flags(libc::O_NOFOLLOW).open(&path).map_err(|_| UNAVAILABLE)?;
        let outcome = (|| {
            let identity = id(&file.metadata()?);
            let staged = Staged { nonce, identity };
            let written = file.write_all(bytes)
                .and_then(|_| file.set_permissions(fs::Permissions::from_mode(0o400)))
                .and_then(|_| file.metadata())
                .is_ok_and(|stat| stat.len() == bytes.len() as u64 && stat.nlink() == 1 && stat.mode() & 0o7777 == 0o400);
            Ok::<_, io::Error>((staged, written))
        })();
        // One actual Linux close; never retry a numeric FD. Closure uncertainty
        // keeps the namespace isolated and prevents publication of a capability.
        if unsafe { libc::close(file.into_raw_fd()) } != 0 { return Err(UNKNOWN); }
        let (staged, written) = outcome.map_err(|_| UNKNOWN)?;
        if !written {
            self.remove(&staged)?;
            return Err(UNAVAILABLE);
        }
        let (dev, ino) = staged.identity;
        let transfer = json!({"nonce": &staged.nonce, "sequence": sequence, "mimeType": mime,
            "byteLength": bytes.len(), "identity": format!("{dev}:{ino}")});
        Ok((staged, transfer))
    }

    pub(crate) fn remove(&self, staged: &Staged) -> Result<(), &'static str> {
        let path = anchored(&self.directory).join(&staged.nonce);
        let stat = fs::symlink_metadata(&path).map_err(|_| UNKNOWN)?;
        if !stat.is_file() || stat.nlink() != 1 || id(&stat) != staged.identity { return Err(UNKNOWN); }
        fs::remove_file(path).map_err(|_| UNKNOWN)
    }

    pub(crate) fn finish(self) -> Result<(), &'static str> {
        let path = anchored(&self.root).join(&self.name);
        let stat = fs::symlink_metadata(&path).map_err(|_| UNKNOWN)?;
        if !stat.is_dir() || id(&stat) != id(&self.directory.metadata().map_err(|_| UNKNOWN)?) { return Err(UNKNOWN); }
        // No recursive removal or stale sweep. Unknown files keep the namespace.
        fs::remove_dir(path).map_err(|_| UNKNOWN)
    }
}

pub(crate) fn close_unknown(code: &str) -> bool { code == UNKNOWN }

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn stages_once_in_owned_namespace_and_never_cleans_up_a_substitute() {
        let root = std::env::temp_dir().join(format!("pion-transfer-test-{}", nonce().unwrap()));
        fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
        let window = nonce().unwrap();
        let namespace = Namespace::create(&root, &window).unwrap();
        assert_eq!(Namespace::create(&root, &window).err(), Some(UNAVAILABLE));
        let original = b"original bytes"; // The Node snapshot store validates image content.
        let (file, metadata) = namespace.stage(1, "image/png", original).unwrap();
        let path = root.join(format!(".pion-clipboard-{window}")).join(&file.nonce);
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o400);
        assert!(metadata.get("data").is_none());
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
