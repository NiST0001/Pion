//! Explicit local clipboard PNG snapshot and Linux no-replace save.
//! GPUI pre-0.3.10 platform.rs exposes ClipboardEntry::Image(Image), encoded
//! bytes, NOT RenderImage; assets.rs documents RenderImage as BGRA. Decode the
//! encoded PNG directly to RGBA here: no guessed BGRA swap, asset cache or G1.
#![expect(dead_code, reason = "P6 clipboard PNG snapshot and no-replace save await glass workspace wiring")]
use std::{io::{self, Cursor, Write}, path::{Component, Path, PathBuf}, sync::Arc};
use image::{codecs::png::{PngDecoder, PngEncoder}, DynamicImage, ImageDecoder, ImageEncoder};
pub(crate) const PNG_BYTES: usize = 8 * 1024 * 1024;
const PIXEL_BYTES: usize = 2000 * 2000 * 4;

pub(crate) struct Snapshot { pub width: u32, pub height: u32, rgba: Vec<u8> }
impl Snapshot {
    pub fn byte_len(&self) -> usize { self.rgba.len() }
}
pub(crate) fn pixel_budget(width: u32, height: u32, frames: usize) -> Result<usize, String> {
    if frames != 1 || width == 0 || height == 0 || width > 2000 || height > 2000 {
        return Err("仅支持单帧、1–2000 px/边的静态 PNG。".into());
    }
    (width as usize).checked_mul(height as usize).and_then(|n| n.checked_mul(4))
        .filter(|n| *n <= PIXEL_BYTES).ok_or_else(|| "RGBA 像素预算超限。".into())
}
fn png_container(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() > PNG_BYTES || !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("PNG 签名或 8 MiB 预算校验失败。".into());
    }
    let mut offset = 8; let mut first = true; let mut data = false;
    while offset < bytes.len() {
        let header = bytes.get(offset..offset + 8).ok_or("PNG chunk header 不完整。")?;
        let length = u32::from_be_bytes(header[..4].try_into().unwrap()) as usize;
        let end = offset.checked_add(12).and_then(|n| n.checked_add(length)).filter(|n| *n <= bytes.len())
            .ok_or("PNG chunk 长度无效。")?;
        let kind = &header[4..8];
        if first && (kind != b"IHDR" || length != 13) { return Err("PNG IHDR 无效。".into()); }
        if !first && kind == b"IHDR" { return Err("PNG IHDR 重复。".into()); }
        first = false;
        if kind == b"acTL" || kind == b"fcTL" || kind == b"fdAT" { return Err("动画 PNG unsupported。".into()); }
        let mut crc = !0u32;
        for byte in &bytes[offset + 4..end - 4] {
            crc ^= u32::from(*byte);
            for _ in 0..8 { crc = (crc >> 1) ^ (0xedb88320u32 & 0u32.wrapping_sub(crc & 1)); }
        }
        if !crc != u32::from_be_bytes(bytes[end - 4..end].try_into().unwrap()) { return Err("PNG CRC 校验失败。".into()); }
        if kind == b"IDAT" { data = true; }
        if kind == b"IEND" {
            return if length == 0 && data && end == bytes.len() { Ok(()) } else { Err("PNG 结束或尾部校验失败。".into()) };
        }
        offset = end;
    }
    Err("PNG 缺少完整 IEND。".into())
}
pub(crate) fn snapshot_rgba(width: u32, height: u32, rgba: Vec<u8>) -> Result<Arc<Snapshot>, String> {
    if rgba.len() != pixel_budget(width, height, 1)? { return Err("RGBA 完整像素长度校验失败。".into()); }
    Ok(Arc::new(Snapshot { width, height, rgba }))
}
pub(crate) fn decode_png(bytes: &[u8]) -> Result<Arc<Snapshot>, String> {
    png_container(bytes)?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(2000); limits.max_image_height = Some(2000);
    limits.max_alloc = Some(64 * 1024 * 1024);
    let decoder = PngDecoder::with_limits(Cursor::new(bytes), limits).map_err(|e| e.to_string())?;
    let (width, height) = decoder.dimensions();
    let expected = pixel_budget(width, height, if decoder.is_apng().map_err(|e| e.to_string())? { 2 } else { 1 })?;
    let rgba = DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?.into_rgba8().into_raw();
    if rgba.len() != expected { return Err("PNG 完整像素长度校验失败。".into()); }
    snapshot_rgba(width, height, rgba)
}
struct BoundedPng(Vec<u8>);
impl Write for BoundedPng {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > PNG_BYTES.saturating_sub(self.0.len()) {
            return Err(io::Error::other("derived PNG exceeds 8 MiB"));
        }
        self.0.extend_from_slice(bytes); Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> { Ok(()) }
}
pub(crate) fn encode_png(snapshot: &Snapshot) -> Result<Vec<u8>, String> {
    let expected = pixel_budget(snapshot.width, snapshot.height, 1)?;
    if snapshot.rgba.len() != expected { return Err("RGBA 像素长度校验失败。".into()); }
    let mut output = BoundedPng(Vec::new());
    // Fresh encoder writes only pixels: full dimensions, no resize or source metadata.
    PngEncoder::new(&mut output).write_image(&snapshot.rgba, snapshot.width, snapshot.height,
        image::ExtendedColorType::Rgba8).map_err(|e| e.to_string())?;
    png_container(&output.0)?;
    Ok(output.0)
}
pub(crate) fn output_path(path: &Path) -> Result<(), String> {
    let value = path.to_str().ok_or("输出路径须为 UTF-8。")?;
    if !path.is_absolute() || value.len() > 4096 || value.chars().any(|c| c.is_control()
        || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        || path.components().any(|c| !matches!(c, Component::RootDir | Component::Normal(_)))
        || path.file_name().is_none() || path.extension().and_then(|s| s.to_str())
            .is_none_or(|s| !s.eq_ignore_ascii_case("png")) {
        return Err("请选择绝对 UTF-8 新 PNG 路径；控制字符与路径跳转拒绝。".into());
    }
    // components() normalizes embedded '.', so explicitly reject those too.
    if value.split('/').any(|p| p == "." || p == "..") { return Err("输出路径含跳转。".into()); }
    Ok(())
}
// Compare real FD/path snapshots; a reused pathname never supplies identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FileStamp {
    pub dev: u64, pub ino: u64, pub bytes: u64, pub links: u64, pub mode: u32,
    pub modified: (i64, i64), pub changed: (i64, i64),
}
impl FileStamp {
    pub fn same_inode(&self, other: &Self) -> bool { self.dev == other.dev && self.ino == other.ino }
    #[cfg(target_os = "linux")]
    fn from_metadata(meta: &std::fs::Metadata) -> Self {
        use std::os::unix::fs::MetadataExt;
        Self { dev: meta.dev(), ino: meta.ino(), bytes: meta.len(), links: meta.nlink(), mode: meta.mode(),
            modified: (meta.mtime(), meta.mtime_nsec()), changed: (meta.ctime(), meta.ctime_nsec()) }
    }
}
pub(crate) enum SaveOutcome { Saved(PathBuf), Failed(String), CloseUnknown }

#[cfg(not(target_os = "linux"))]
pub(crate) fn save_new(_image: Arc<Snapshot>, _path: PathBuf) -> SaveOutcome {
    SaveOutcome::Failed("unsupported：当前平台缺少已确认的 FD close 证明；Linux Wayland 保存端口待实机验收。".into())
}

#[cfg(target_os = "linux")]
pub(crate) fn save_new(image: Arc<Snapshot>, path: PathBuf) -> SaveOutcome {
    use std::{ffi::CString, fs::{File, OpenOptions, Metadata}, io::{Read, Seek, SeekFrom},
        os::{fd::{AsRawFd, FromRawFd, IntoRawFd, RawFd}, unix::fs::{MetadataExt, OpenOptionsExt}},
        sync::{Mutex, OnceLock}};
    // A close failure is never retried and never passed back to File::Drop.
    // Root it for process lifetime even if its panel/window has retired.
    struct Unknown {
        _image: Arc<Snapshot>, _path: PathBuf, _attempted_fds: Vec<(RawFd, Option<i32>)>,
        _operation_result: Result<(), String>,
    }
    static UNKNOWN: OnceLock<Mutex<Vec<Unknown>>> = OnceLock::new();
    fn close_once(file: File, unknown: &mut Vec<(RawFd, Option<i32>)>) {
        let fd = file.into_raw_fd();
        if unsafe { libc::close(fd) } != 0 { unknown.push((fd, io::Error::last_os_error().raw_os_error())); }
    }
    fn inode(a: &Metadata, b: &Metadata) -> bool { FileStamp::from_metadata(a).same_inode(&FileStamp::from_metadata(b)) }
    fn stamp(a: &Metadata, b: &Metadata) -> bool { FileStamp::from_metadata(a) == FileStamp::from_metadata(b) }
    let mut directory: Option<File> = None; let mut output: Option<File> = None;
    let result = (|| -> Result<(), String> {
        output_path(&path)?;
        let png = encode_png(&image)?; // Complete encoding before any file creation.
        let parent = path.parent().ok_or("输出路径缺少亲代。")?;
        let canonical = parent.canonicalize().map_err(|e| e.to_string())?;
        if canonical != parent { return Err("输出亲代须为 canonical 路径，符号链接拒绝。".into()); }
        let before = std::fs::symlink_metadata(parent).map_err(|e| e.to_string())?;
        if !before.is_dir() || before.file_type().is_symlink() { return Err("输出亲代须为真实目录。".into()); }
        directory = Some(OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW
            | libc::O_NONBLOCK | libc::O_CLOEXEC).open(parent).map_err(|e| e.to_string())?);
        let dir = directory.as_ref().unwrap();
        let dir_meta = dir.metadata().map_err(|e| e.to_string())?;
        let check_parent = || -> Result<(), String> {
            if parent.canonicalize().map_err(|e| e.to_string())? != canonical
                || !inode(&before, &dir_meta) || !inode(&dir_meta, &std::fs::symlink_metadata(parent).map_err(|e| e.to_string())?) {
                return Err("输出目录身份已变化；保留已有文件。".into());
            }
            Ok(())
        };
        check_parent()?;
        let name = CString::new(path.file_name().unwrap().as_encoded_bytes()).map_err(|e| e.to_string())?;
        let fd = unsafe { libc::openat(dir.as_raw_fd(), name.as_ptr(), libc::O_RDWR | libc::O_CREAT
            | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC, 0o600) };
        if fd < 0 { return Err(format!("新文件创建失败（无覆盖）：{}", io::Error::last_os_error())); }
        output = Some(unsafe { File::from_raw_fd(fd) });
        let file = output.as_mut().unwrap();
        let initial = file.metadata().map_err(|e| e.to_string())?;
        if !initial.is_file() || initial.nlink() != 1 || initial.len() != 0 || initial.mode() & 0o777 != 0o600 {
            return Err("新文件 inode/权限校验失败；保留原路径。".into());
        }
        file.write_all(&png).and_then(|_| file.flush()).and_then(|_| file.sync_all()).map_err(|e| e.to_string())?;
        let committed = file.metadata().map_err(|e| e.to_string())?;
        if !inode(&initial, &committed) || committed.nlink() != 1 || committed.len() != png.len() as u64 {
            return Err("输出 inode/长度已变化；保留原路径。".into());
        }
        file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
        let mut verify = vec![0; png.len()]; file.read_exact(&mut verify).map_err(|e| e.to_string())?;
        if verify != png { return Err("输出完整字节校验失败；保留原路径。".into()); }
        check_parent()?;
        let named = std::fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
        if named.file_type().is_symlink() || !stamp(&committed, &named)
            || !stamp(&committed, &file.metadata().map_err(|e| e.to_string())?) {
            return Err("输出路径/内容 stamp 已变化；保留已有文件。".into());
        }
        dir.sync_all().map_err(|e| e.to_string())?;
        Ok(())
    })();
    let mut unknown = Vec::new();
    if let Some(file) = output { close_once(file, &mut unknown); }
    if let Some(dir) = directory { close_once(dir, &mut unknown); }
    if !unknown.is_empty() {
        let root = UNKNOWN.get_or_init(|| Mutex::new(Vec::new()));
        root.lock().unwrap_or_else(|e| e.into_inner()).push(Unknown {
            _image: image, _path: path, _attempted_fds: unknown, _operation_result: result,
        });
        return SaveOutcome::CloseUnknown;
    }
    match result { Ok(()) => SaveOutcome::Saved(path), Err(error) => SaveOutcome::Failed(format!(
        "{error}；草稿保留。已创建的半文件如存在将保留，请自行检查；无自动重试、改路径或清理。")) }
}
