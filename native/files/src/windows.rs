//! Win32 operations without equivalents in stable std::fs.
use std::{
    fs::{File, OpenOptions}, io,
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::{AsRawHandle, RawHandle}},
    path::Path, ptr, time::SystemTime,
};

const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const FILE_WRITE_ATTRIBUTES: u32 = 0x100;

#[repr(C)]
#[derive(Default)]
struct ByHandleFileInformation {
    attributes: u32,
    created: [u32; 2],
    accessed: [u32; 2],
    written: [u32; 2],
    volume: u32,
    size_high: u32,
    size_low: u32,
    links: u32,
    index_high: u32,
    index_low: u32,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetFileInformationByHandle(file: RawHandle, info: *mut ByHandleFileInformation) -> i32;
    fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
    fn GetLogicalDrives() -> u32;
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn ShellExecuteW(window: RawHandle, verb: *const u16, file: *const u16, args: *const u16,
        directory: *const u16, show: i32) -> isize;
}

pub fn wide(path: &Path) -> io::Result<Vec<u16>> {
    Ok(std::path::absolute(path)?.as_os_str().encode_wide().chain([0]).collect())
}

fn attributes(path: &Path, access: u32) -> io::Result<File> {
    OpenOptions::new().access_mode(access)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).open(path)
}

pub fn identity(path: &Path) -> io::Result<(u64, u64)> {
    let file = attributes(path, 0)?;
    let mut info = ByHandleFileInformation::default();
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((info.volume.into(), (u64::from(info.index_high) << 32) | u64::from(info.index_low)))
}

pub fn set_modified(path: &Path, modified: SystemTime) -> io::Result<()> {
    attributes(path, FILE_WRITE_ATTRIBUTES)?.set_modified(modified)
}

pub fn publish(from: &Path, to: &Path) -> io::Result<()> {
    let (from, to) = (wide(from)?, wide(to)?);
    // No REPLACE_EXISTING or COPY_ALLOWED: the worker owns both decisions.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn open(path: &Path) -> Result<(), String> {
    let file = wide(path).map_err(|e| e.to_string())?;
    let code = unsafe { ShellExecuteW(ptr::null_mut(), ptr::null(), file.as_ptr(), ptr::null(), ptr::null(), 1) };
    if code > 32 { Ok(()) } else { Err(format!("系统打开失败 · ShellExecuteW {code}")) }
}

pub fn drives() -> Result<u32, String> {
    let mask = unsafe { GetLogicalDrives() };
    if mask == 0 { Err(io::Error::last_os_error().to_string()) } else { Ok(mask) }
}
