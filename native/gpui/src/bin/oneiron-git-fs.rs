//! One private transaction per process. Only the Node owner can authorize publication.
//! Directory bytes go straight into its streaming SHA-256, never the UI protocol.
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    fs::File,
    io::{self, BufRead, Write},
    path::Path,
};

#[derive(PartialEq, Eq)]
struct Stamp {
    id: String,
    kind: Kind,
    mode: u32,
    size: u64,
    modified: i128,
    changed: i128,
    links: u64,
}

#[derive(Debug, PartialEq, Eq)]
enum Kind { Directory, File, Link, #[cfg(unix)] Special }

fn component(s: &str) -> Result<&str> {
    ensure!(!matches!(s, "" | "." | "..") && !s.contains(['/', '\0', '\u{fffd}']), "invalid Git component");
    #[cfg(windows)]
    ensure!(!s.contains(['\\', ':']), "invalid Git component");
    Ok(s)
}

fn directory(dir: &File, out: &mut impl Write) -> Result<()> {
    let before = fs::stamp(dir)?;
    ensure!(before.kind == Kind::Directory, "invalid Git directory");
    let names = fs::names(dir)?;
    writeln!(out, "{}", names.len())?;
    for name in &names {
        let name = component(name)?;
        let info = fs::at(dir, name)?;
        // JSON quotes embedded newlines. Each payload has a byte count or child count.
        writeln!(out, "{} {:?}:{}:{}:{}:{}:{}:{}", serde_json::to_string(name)?, info.kind,
            info.id, info.mode, info.size, info.modified, info.changed, info.links)?;
        match info.kind {
            Kind::Directory | Kind::File => {
                let mut item = fs::child(dir, name, info.kind == Kind::Directory)?;
                ensure!(fs::stamp(&item)? == info, "Git entry changed");
                if info.kind == Kind::Directory {
                    directory(&item, out)?;
                } else {
                    ensure!(io::copy(&mut item, out)? == info.size, "Git file changed");
                }
                ensure!(fs::stamp(&item)? == info, "Git entry changed");
            }
            Kind::Link => {
                let link = fs::link(dir, name)?;
                writeln!(out, "{}", link.len())?;
                out.write_all(&link)?;
            }
            #[cfg(unix)]
            Kind::Special => anyhow::bail!("unsupported Git special source"),
        }
        ensure!(fs::at(dir, name)? == info, "Git source changed");
    }
    ensure!(names == fs::names(dir)? && fs::stamp(dir)? == before, "Git directory changed");
    Ok(())
}

fn transaction(request: &Value, input: &mut impl BufRead, output: &mut impl Write, cleanup: &mut bool) -> Result<()> {
    let field = |key: &str| request[key].as_str().context("missing Git field");
    let root = Path::new(field("root")?);
    ensure!(root.is_absolute(), "invalid Git root");
    let op = field("operation")?;
    let open = || -> Result<File> {
        let dir = fs::root(root)?;
        let info = fs::stamp(&dir)?;
        ensure!(info.kind == Kind::Directory && info.id == field("rootId")?, "Git root identity changed");
        Ok(dir)
    };
    if op == "snapshot" {
        let dir = open()?;
        directory(&dir, output)?;
        open()?;
        return Ok(());
    }
    ensure!(matches!(op, "unlink" | "replace"), "invalid Git operation");
    let mut parts = field("path")?.split('/');
    let name = component(parts.next_back().context("missing Git file")?)?;
    let parent = || -> Result<Vec<File>> {
        let mut handles = vec![open()?];
        for part in parts.clone() {
            let child = fs::child(handles.last().unwrap(), component(part)?, true)?;
            ensure!(fs::stamp(&child)?.kind == Kind::Directory, "Git symlink ancestor refused");
            handles.push(child);
        }
        ensure!(fs::stamp(handles.last().unwrap())?.id == field("parentId")?, "Git parent changed");
        Ok(handles)
    };
    let mut handles = parent()?;
    let dir = handles.pop().unwrap();
    let leaf = fs::at(&dir, name)?;
    ensure!(leaf.kind == Kind::File && leaf.id == field("leafId")?, "Git working file changed");
    let mut approve = |staged: &str| -> Result<()> {
        writeln!(output, "ready:{staged}")?;
        output.flush()?;
        let mut reply = String::new();
        input.read_line(&mut reply)?;
        ensure!(reply == "publish\n", "Git publication cancelled");
        parent()?;
        ensure!(fs::at(&dir, name)? == leaf, "Git working file changed");
        Ok(())
    };
    if op == "unlink" {
        approve("")?;
        return fs::unlink(&dir, name, &leaf);
    }
    let temp = component(field("temporary")?)?;
    ensure!(temp.starts_with(".pion-merge-") && temp != name, "invalid Git temporary name");
    let bytes = field("content")?.as_bytes();
    let mut file = fs::create(&dir, temp, leaf.mode)?;
    let mut staged = None;
    let publish = (|| -> Result<()> {
        file.write_all(bytes)?;
        fs::finish(&mut file, &dir, temp, leaf.mode)?;
        let info = staged.insert(fs::stamp(&file)?);
        ensure!(info.kind == Kind::File && info.size == bytes.len() as u64, "Git temporary write failed");
        approve(&info.id)?;
        ensure!(fs::stamp(&file)? == *info && fs::at(&dir, temp)? == *info, "Git temporary entry changed");
        fs::replace(&dir, temp, name, &file)
    })();
    if publish.is_err() {
        // The named entry must still belong to this open file. Leave a replacement alone.
        let remove = (|| -> Result<()> {
            let info = fs::stamp(&file)?;
            ensure!(info.links == 1 && staged.is_none_or(|expected| info == expected), "Git temporary changed");
            fs::unlink(&dir, temp, &info)
        })();
        *cleanup = remove.is_err();
    }
    publish
}

pub fn main() -> ! {
    let mut cleanup = false;
    let run = (|| -> Result<()> {
        let mut input = io::stdin().lock();
        let mut request = String::new();
        input.read_line(&mut request)?;
        let request = serde_json::from_str(&request)?;
        let mut output = io::BufWriter::new(io::stdout().lock());
        transaction(&request, &mut input, &mut output, &mut cleanup)?;
        output.flush()?;
        Ok(())
    })();
    std::process::exit(if cleanup { 2 } else { i32::from(run.is_err()) })
}

#[cfg(unix)]
mod fs {
    use super::*;
    use std::{
        ffi::{CStr, CString},
        fs::{OpenOptions, Permissions},
        os::{fd::{AsRawFd, FromRawFd}, unix::fs::{OpenOptionsExt, PermissionsExt}},
    };

    fn check(value: i32) -> io::Result<i32> {
        if value == -1 { Err(io::Error::last_os_error()) } else { Ok(value) }
    }
    fn info(s: libc::stat) -> Stamp {
        let kind = match s.st_mode & libc::S_IFMT {
            libc::S_IFREG => Kind::File,
            libc::S_IFDIR => Kind::Directory,
            libc::S_IFLNK => Kind::Link,
            _ => Kind::Special,
        };
        Stamp { id: format!("{}:{}", s.st_dev as u64, s.st_ino), kind, mode: s.st_mode as u32,
            size: s.st_size as u64, links: s.st_nlink as u64,
            modified: i128::from(s.st_mtime) * 1_000_000_000 + i128::from(s.st_mtime_nsec),
            changed: i128::from(s.st_ctime) * 1_000_000_000 + i128::from(s.st_ctime_nsec) }
    }
    pub fn stamp(file: &File) -> Result<Stamp> {
        let mut s = unsafe { std::mem::zeroed() };
        check(unsafe { libc::fstat(file.as_raw_fd(), &mut s) })?;
        Ok(info(s))
    }
    pub fn at(dir: &File, name: &str) -> Result<Stamp> {
        let name = CString::new(name)?;
        let mut s = unsafe { std::mem::zeroed() };
        check(unsafe { libc::fstatat(dir.as_raw_fd(), name.as_ptr(), &mut s, libc::AT_SYMLINK_NOFOLLOW) })?;
        Ok(info(s))
    }
    pub fn root(path: &Path) -> Result<File> {
        #[cfg(target_os = "macos")]
        let flags = libc::O_NOFOLLOW_ANY;
        #[cfg(not(target_os = "macos"))]
        let flags = libc::O_NOFOLLOW;
        Ok(OpenOptions::new().read(true).custom_flags(flags | libc::O_DIRECTORY).open(path)?)
    }
    fn open(dir: &File, name: &str, flags: i32, mode: u32) -> Result<File> {
        let name = CString::new(name)?;
        let flags = flags | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK;
        let fd = check(unsafe { libc::openat(dir.as_raw_fd(), name.as_ptr(), flags, mode) })?;
        Ok(unsafe { File::from_raw_fd(fd) })
    }
    pub fn child(dir: &File, name: &str, directory: bool) -> Result<File> {
        open(dir, name, if directory { libc::O_DIRECTORY } else { libc::O_RDONLY }, 0)
    }
    pub fn names(dir: &File) -> Result<Vec<String>> {
        use std::os::fd::IntoRawFd;
        // A fresh open file description starts each enumeration at the first entry.
        let file = child(dir, ".", true)?;
        let handle = unsafe { libc::fdopendir(file.as_raw_fd()) };
        if handle.is_null() { return Err(io::Error::last_os_error().into()); }
        let _ = file.into_raw_fd(); // fdopendir owns the descriptor until closedir.
        let result = (|| -> Result<Vec<String>> {
            let mut names = Vec::new();
            loop {
                let mut item = unsafe { std::mem::zeroed() };
                let mut next = std::ptr::null_mut();
                let error = unsafe { libc::readdir_r(handle, &mut item, &mut next) };
                if error != 0 { return Err(io::Error::from_raw_os_error(error).into()); }
                if next.is_null() { break; }
                let name = unsafe { CStr::from_ptr(item.d_name.as_ptr()) }.to_str()?;
                if !matches!(name, "." | "..") { names.push(name.to_owned()); }
            }
            names.sort();
            Ok(names)
        })();
        check(unsafe { libc::closedir(handle) })?;
        result
    }
    pub fn link(dir: &File, name: &str) -> Result<Vec<u8>> {
        let name = CString::new(name)?;
        let mut bytes = vec![0u8; libc::PATH_MAX as usize + 1];
        let n = unsafe { libc::readlinkat(dir.as_raw_fd(), name.as_ptr(), bytes.as_mut_ptr().cast(), bytes.len()) };
        ensure!(n >= 0 && (n as usize) < bytes.len(), "invalid Git link");
        bytes.truncate(n as usize);
        Ok(bytes)
    }
    pub fn create(dir: &File, name: &str, mode: u32) -> Result<File> {
        open(dir, name, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL, mode & 0o777)
    }
    pub fn finish(file: &mut File, _: &File, _: &str, mode: u32) -> Result<()> {
        Ok(file.set_permissions(Permissions::from_mode(mode & 0o777))?)
    }
    pub fn replace(dir: &File, temp: &str, name: &str, _: &File) -> Result<()> {
        let (temp, name) = (CString::new(temp)?, CString::new(name)?);
        let fd = dir.as_raw_fd();
        check(unsafe { libc::renameat(fd, temp.as_ptr(), fd, name.as_ptr()) })?;
        Ok(())
    }
    pub fn unlink(dir: &File, name: &str, info: &Stamp) -> Result<()> {
        ensure!(at(dir, name)? == *info, "Git unlink target changed");
        let name = CString::new(name)?;
        check(unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), 0) })?;
        Ok(())
    }
}

#[cfg(windows)]
mod fs {
    use super::*;
    use std::{
        ffi::c_void,
        fs::OpenOptions,
        mem::{offset_of, size_of, size_of_val},
        os::windows::{fs::OpenOptionsExt, io::{AsRawHandle, FromRawHandle, RawHandle}},
        ptr,
    };
    const READ_ATTRIBUTES: u32 = 0x80;
    const SYNCHRONIZE: u32 = 0x10_0000;
    const DELETE: u32 = 0x1_0000;
    const REPARSE: u32 = 0x400;
    const OPEN_REPARSE_POINT: u32 = 0x20_0000;
    const FILE_DIRECTORY_FILE: u32 = 1;
    const FILE_NON_DIRECTORY_FILE: u32 = 0x40;
    const FILE_OPEN: u32 = 1;
    const FILE_CREATE: u32 = 2;
    const READ_DATA: u32 = 1; // Also FILE_LIST_DIRECTORY.
    const WRITE_DATA: u32 = 2;
    const TRAVERSE: u32 = 0x20;

    #[repr(C)]
    struct UnicodeString { length: u16, maximum: u16, data: *const u16 }
    #[repr(C)]
    struct Attributes {
        size: u32, root: RawHandle, name: *const UnicodeString, flags: u32,
        security: *mut c_void, qos: *mut c_void,
    }
    #[repr(C)]
    #[derive(Default)]
    struct ByHandle {
        attributes: u32, times: [u32; 6], volume: u32, size_high: u32, size_low: u32,
        links: u32, index_high: u32, index_low: u32,
    }
    #[repr(C)]
    #[derive(Default)]
    struct Basic { created: i64, accessed: i64, modified: i64, changed: i64, attributes: u32 }
    #[repr(C)]
    struct Rename {
        replace: u8, root: RawHandle, length: u32, name: [u16; 1],
    }
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtCreateFile(file: *mut RawHandle, access: u32, attrs: *const Attributes, status: *mut [usize; 2],
            allocation: *const i64, attributes: u32, share: u32, disposition: u32, options: u32,
            ea: *const c_void, ea_len: u32) -> i32;
        fn NtSetInformationFile(file: RawHandle, status: *mut [usize; 2], data: *const c_void,
            len: u32, class: u32) -> i32;
        fn RtlNtStatusToDosError(status: i32) -> u32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandle(file: RawHandle, data: *mut ByHandle) -> i32;
        fn GetFileInformationByHandleEx(file: RawHandle, class: u32, data: *mut c_void, len: u32) -> i32;
        fn DeviceIoControl(file: RawHandle, code: u32, input: *const c_void, input_len: u32,
            data: *mut c_void, len: u32, returned: *mut u32, overlapped: *mut c_void) -> i32;
    }
    fn nt(status: i32) -> io::Result<()> {
        if status < 0 { Err(io::Error::from_raw_os_error(unsafe { RtlNtStatusToDosError(status) } as i32)) } else { Ok(()) }
    }
    fn ok(result: i32) -> io::Result<()> {
        if result == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    }
    // Win32 CreateFile takes a full path. NtCreateFile accepts a single relative name
    // with an explicit RootDirectory, including the last component of the traversal.
    fn open(dir: &File, name: &str, access: u32, disposition: u32, options: u32) -> Result<File> {
        let data: Vec<_> = component(name)?.encode_utf16().collect();
        let length = u16::try_from(data.len() * 2)?;
        let name = UnicodeString { length, maximum: length, data: data.as_ptr() };
        let attrs = Attributes { size: size_of::<Attributes>() as u32, root: dir.as_raw_handle(),
            name: &name, flags: 0x40, security: ptr::null_mut(), qos: ptr::null_mut() };
        let mut file = ptr::null_mut();
        nt(unsafe { NtCreateFile(&mut file, access | READ_ATTRIBUTES | SYNCHRONIZE, &attrs, &mut [0; 2],
            ptr::null(), 0, 7, disposition, options | OPEN_REPARSE_POINT | 0x20, ptr::null(), 0) })?;
        Ok(unsafe { File::from_raw_handle(file) })
    }
    pub fn stamp(file: &File) -> Result<Stamp> {
        let h = file.as_raw_handle();
        let mut info = ByHandle::default();
        let mut basic = Basic::default();
        ok(unsafe { GetFileInformationByHandle(h, &mut info) })?;
        ok(unsafe { GetFileInformationByHandleEx(h, 0, ptr::from_mut(&mut basic).cast(), size_of::<Basic>() as u32) })?;
        let kind = if info.attributes & REPARSE != 0 { Kind::Link }
            else if info.attributes & 0x10 != 0 { Kind::Directory } else { Kind::File };
        let pair = |high, low| (u64::from(high) << 32) | u64::from(low);
        Ok(Stamp { id: format!("{}:{}", info.volume, pair(info.index_high, info.index_low)),
            mode: info.attributes, size: pair(info.size_high, info.size_low), links: info.links.into(),
            changed: basic.changed.into(), modified: basic.modified.into(), kind })
    }
    pub fn at(dir: &File, name: &str) -> Result<Stamp> {
        stamp(&open(dir, name, 0, FILE_OPEN, 0)?)
    }
    pub fn root(path: &Path) -> Result<File> {
        let mut parts = path.ancestors().collect::<Vec<_>>().into_iter().rev();
        // Start at the drive or UNC share and reject junctions at every level.
        let mut file = OpenOptions::new().access_mode(READ_ATTRIBUTES | TRAVERSE)
            .custom_flags(0x0200_0000 | OPEN_REPARSE_POINT).open(parts.next().context("missing root")?)?;
        for part in parts {
            ensure!(stamp(&file)?.kind == Kind::Directory, "Git symlink ancestor refused");
            let name = part.file_name().and_then(|s| s.to_str()).context("invalid Git component")?;
            let access = TRAVERSE | if part == path { READ_DATA } else { 0 };
            file = open(&file, name, access, FILE_OPEN, FILE_DIRECTORY_FILE)?;
        }
        Ok(file)
    }
    pub fn child(dir: &File, name: &str, directory: bool) -> Result<File> {
        if directory { open(dir, name, READ_DATA | TRAVERSE, FILE_OPEN, FILE_DIRECTORY_FILE) }
        else { open(dir, name, READ_DATA, FILE_OPEN, FILE_NON_DIRECTORY_FILE) }
    }
    pub fn names(dir: &File) -> Result<Vec<String>> {
        // FILE_ID_BOTH_DIR_INFO: NextEntryOffset, FileNameLength and FileName.
        let mut buffer = vec![0u64; 8192];
        let len = size_of_val(buffer.as_slice());
        let mut names = Vec::new();
        let mut class = 11; // FileIdBothDirectoryRestartInfo
        loop {
            let data = buffer.as_mut_ptr().cast::<u8>();
            if unsafe { GetFileInformationByHandleEx(dir.as_raw_handle(), class, data.cast(), len as u32) } == 0 {
                let error = io::Error::last_os_error();
                if error.raw_os_error() == Some(18) { break; } // ERROR_NO_MORE_FILES
                return Err(error.into());
            }
            class = 10; // FileIdBothDirectoryInfo
            let bytes = unsafe { std::slice::from_raw_parts(data, len) };
            let mut entry = bytes;
            loop {
                let next = u32::from_le_bytes(entry[0..4].try_into()?) as usize;
                let length = u32::from_le_bytes(entry[60..64].try_into()?) as usize;
                let name = entry[104..104 + length].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>();
                let name = String::from_utf16(&name)?;
                if !matches!(name.as_str(), "." | "..") { names.push(name); }
                if next == 0 { break; }
                entry = &entry[next..];
            }
        }
        names.sort();
        Ok(names)
    }
    pub fn link(dir: &File, name: &str) -> Result<Vec<u8>> {
        let file = open(dir, name, 0, FILE_OPEN, 0)?;
        ensure!(stamp(&file)?.kind == Kind::Link, "Git link changed");
        let mut data = vec![0u8; 16 * 1024]; // MAXIMUM_REPARSE_DATA_BUFFER_SIZE
        let mut length = 0;
        ok(unsafe { DeviceIoControl(file.as_raw_handle(), 0x0009_00a8, ptr::null(), 0,
            data.as_mut_ptr().cast(), data.len() as u32, &mut length, ptr::null_mut()) })?;
        data.truncate(length as usize);
        Ok(data)
    }
    pub fn create(dir: &File, name: &str, _: u32) -> Result<File> {
        open(dir, name, WRITE_DATA, FILE_CREATE, FILE_NON_DIRECTORY_FILE)
    }
    pub fn finish(file: &mut File, dir: &File, name: &str, _: u32) -> Result<()> {
        // Keep a second handle to the same file while closing the writer: Windows
        // finalizes LastWriteTime on writer close. Rename by that retained handle.
        let held = open(dir, name, DELETE, FILE_OPEN, FILE_NON_DIRECTORY_FILE)?;
        ensure!(stamp(&held)?.id == stamp(file)?.id, "Git temporary changed");
        *file = held;
        Ok(())
    }
    pub fn replace(dir: &File, _: &str, name: &str, file: &File) -> Result<()> {
        let data: Vec<_> = name.encode_utf16().collect();
        let bytes = offset_of!(Rename, name) + data.len() * 2;
        let mut space = vec![0usize; bytes.div_ceil(size_of::<usize>())];
        let info = space.as_mut_ptr().cast::<Rename>();
        unsafe {
            (*info).replace = 1;
            (*info).root = dir.as_raw_handle();
            (*info).length = (data.len() * 2) as u32;
            ptr::copy_nonoverlapping(data.as_ptr(), ptr::addr_of_mut!((*info).name).cast::<u16>(), data.len());
            nt(NtSetInformationFile(file.as_raw_handle(), &mut [0; 2], info.cast(), size_of_val(space.as_slice()) as u32, 10))?;
        }
        Ok(())
    }
    pub fn unlink(dir: &File, name: &str, info: &Stamp) -> Result<()> {
        let file = open(dir, name, DELETE, FILE_OPEN, FILE_NON_DIRECTORY_FILE)?;
        ensure!(stamp(&file)? == *info, "Git unlink target changed");
        // FileDispositionInformation applies to exactly this file handle.
        nt(unsafe { NtSetInformationFile(file.as_raw_handle(), &mut [0; 2], ptr::from_ref(&1u8).cast(), 1, 13) })?;
        Ok(())
    }
}
