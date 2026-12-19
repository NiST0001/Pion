//! Hosts invoke desktop launch and mount only from explicit commands.
#[cfg(unix)] use std::fs;
use std::{path::{Path, PathBuf}, process::{Command, Stdio}};

pub fn open(app: &str, path: &Path) -> Result<(), String> {
    // The file picker uses xdg-open as its default-application action.
    #[cfg(windows)]
    if app == "xdg-open" { return crate::windows::open(path); }
    #[cfg(target_os = "macos")]
    let mut cmd = if app == "xdg-open" { Command::new("/usr/bin/open") }
        else if app.ends_with(".app") || !Path::new(app).is_absolute() {
            let mut cmd = Command::new("/usr/bin/open");
            cmd.args(["-a", app]);
            cmd
        } else { Command::new(app) };
    #[cfg(not(target_os = "macos"))]
    let mut cmd = Command::new(app);
    let mut child = cmd.arg(path).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
        .spawn().map_err(|e| format!("{app} · {e}"))?;
    // A desktop application may live well beyond the browser that started it.
    std::thread::spawn(move || { let _ = child.wait(); });
    Ok(())
}

pub fn common(home: &Path) -> Vec<(String, PathBuf)> {
    #[cfg(target_os = "linux")]
    let dirs = {
        let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".config"));
        fs::read_to_string(config.join("user-dirs.dirs")).unwrap_or_default()
    };
    #[cfg(not(target_os = "linux"))]
    let dirs = "";
    let videos = if cfg!(target_os = "macos") { "Movies" } else { "Videos" };
    [("DESKTOP", "桌面", "Desktop"), ("DOWNLOAD", "下载", "Downloads"), ("DOCUMENTS", "文档", "Documents"),
     ("PICTURES", "图片", "Pictures"), ("MUSIC", "音乐", "Music"), ("VIDEOS", "视频", videos)]
        .into_iter().filter_map(|(key, label, default)| {
            let prefix = format!("XDG_{key}_DIR=");
            let path = dirs.lines().find_map(|s| s.strip_prefix(&prefix)).map(|s| {
                let s = s.trim_matches('"');
                s.strip_prefix("$HOME/").map_or_else(|| PathBuf::from(s), |s| home.join(s))
            }).unwrap_or_else(|| home.join(default));
            (home != path && path.is_absolute() && path.is_dir()).then_some((label.to_string(), path))
        }).collect()
}

pub struct Volume { pub device: String, pub label: String, pub mount: Option<PathBuf> }

#[cfg(unix)]
fn run(cmd: &mut Command) -> Result<String, String> {
    let output = cmd.stdin(Stdio::null()).output().map_err(|e| format!("{} · {e}", cmd.get_program().to_string_lossy()))?;
    if !output.status.success() { return Err(String::from_utf8_lossy(&output.stderr).trim().to_string()); }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(windows)]
pub fn volumes() -> Result<Vec<Volume>, String> {
    let drives = crate::windows::drives()?;
    Ok((b'A'..=b'Z').filter(|&letter| drives & (1 << (letter - b'A')) != 0).map(|letter| {
        let device = format!("{}:", char::from(letter));
        let mount = Some(PathBuf::from(format!("{device}\\")));
        Volume { device, label: "驱动器".into(), mount }
    }).collect())
}

#[cfg(target_os = "macos")]
pub fn volumes() -> Result<Vec<Volume>, String> {
    let entries = fs::read_dir("/Volumes").map_err(|e| e.to_string())?;
    Ok(entries.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|entry| {
        let path = entry.path();
        Volume { device: path.display().to_string(), label: entry.file_name().to_string_lossy().into_owned(), mount: Some(path) }
    }).collect())
}

#[cfg(target_os = "linux")]
pub fn volumes() -> Result<Vec<Volume>, String> {
    let raw = run(Command::new("lsblk").args(["-pnP", "-o", "NAME,LABEL,SIZE,FSTYPE,MOUNTPOINT"]).env("LC_ALL", "C"))?;
    Ok(raw.lines().filter_map(|line| {
        let field = |key: &str| {
            let value = line.split_once(&format!("{key}=\""))?.1.split_once('"')?.0;
            let mut bytes = Vec::new();
            let mut input = value.bytes();
            while let Some(ch) = input.next() {
                if ch == b'\\' && input.next() == Some(b'x') {
                    let hi = (input.next()? as char).to_digit(16)?;
                    let lo = (input.next()? as char).to_digit(16)?;
                    bytes.push((hi * 16 + lo) as u8);
                } else { bytes.push(ch); }
            }
            String::from_utf8(bytes).ok()
        };
        let device = field("NAME")?;
        let fs = field("FSTYPE")?;
        if matches!(fs.as_str(), "" | "swap" | "crypto_LUKS" | "LVM2_member") { return None; }
        let name = field("LABEL")?;
        let label = format!("{} · {} · {fs}", if name.is_empty() { &device } else { &name }, field("SIZE")?);
        let mount = field("MOUNTPOINT").map(PathBuf::from).filter(|p| p.is_absolute());
        Some(Volume { device, label, mount })
    }).collect())
}

#[cfg(windows)]
pub fn device(_: &str, _: &str) -> Result<Option<PathBuf>, String> {
    Err("请在 Windows 文件资源管理器中管理驱动器".into())
}

#[cfg(target_os = "macos")]
pub fn device(action: &str, device: &str) -> Result<Option<PathBuf>, String> {
    if action != "unmount" { return Err("请在磁盘工具中挂载设备".into()); }
    run(Command::new("/usr/sbin/diskutil").args(["unmount", device]))?;
    Ok(None)
}

#[cfg(target_os = "linux")]
pub fn device(action: &str, device: &str) -> Result<Option<PathBuf>, String> {
    run(Command::new("udisksctl").args([action, "-b", device]))?;
    if action == "mount" {
        let path = volumes()?.into_iter().find(|v| v.device == device).and_then(|v| v.mount);
        Ok(path)
    } else { Ok(None) }
}

#[cfg(windows)]
pub fn connect(location: &str) -> Result<Option<PathBuf>, String> {
    if location.starts_with(r"\\") { return Ok(Some(location.into())); }
    let (_, share) = location.split_once("://").filter(|(scheme, _)| scheme.eq_ignore_ascii_case("smb"))
        .ok_or("请输入 SMB 地址或 UNC 路径")?;
    let uri = url::Url::parse(&format!("file://{share}")).map_err(|e| e.to_string())?;
    // A UNC root includes both a server and a share, unlike a URL with just a host.
    uri.path_segments().and_then(|mut parts| parts.next())
        .filter(|name| uri.has_host() && !name.is_empty())
        .and_then(|_| uri.to_file_path().ok()).map(Some).ok_or_else(|| "请输入共享目录路径".into())
}

#[cfg(unix)]
pub fn connect(location: &str) -> Result<Option<PathBuf>, String> {
    let uri = url::Url::parse(location).map_err(|e| e.to_string())?;
    if !matches!(uri.scheme(), "sftp" | "smb" | "dav" | "davs" | "ftp") { return Err("请输入网络文件地址".into()); }
    connect_uri(uri.as_str())
}

#[cfg(target_os = "macos")]
fn connect_uri(network: &str) -> Result<Option<PathBuf>, String> {
    run(Command::new("/usr/bin/open").arg(network))?;
    Ok(None)
}

#[cfg(target_os = "linux")]
fn connect_uri(network: &str) -> Result<Option<PathBuf>, String> {
    let mount = run(Command::new("gio").args(["mount", network]));
    let info = run(Command::new("gio").args(["info", "-a", "standard::name", network]).env("LC_ALL", "C"));
    if let Ok(info) = &info && let Some(local) = info.lines().find_map(|s| s.strip_prefix("local path: ")) {
        return Ok(Some(local.into()));
    }
    mount?;
    Err("已连接。系统未提供本机路径，请检查 GVfs FUSE 挂载。".into())
}
