//! Linux desktop integration. Hosts invoke launch and mount only from explicit commands.
use std::{fs, path::{Path, PathBuf}, process::{Command, Stdio}};

pub fn open(app: &str, path: &Path) -> Result<(), String> {
    let mut child = Command::new(app).arg(path).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
        .spawn().map_err(|e| format!("{app} · {e}"))?;
    // A desktop application may live well beyond the browser that started it.
    std::thread::spawn(move || { let _ = child.wait(); });
    Ok(())
}

pub fn common(home: &Path) -> Vec<(String, PathBuf)> {
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".config"));
    let dirs = fs::read_to_string(config.join("user-dirs.dirs")).unwrap_or_default();
    [("DESKTOP", "桌面", "Desktop"), ("DOWNLOAD", "下载", "Downloads"), ("DOCUMENTS", "文档", "Documents"),
     ("PICTURES", "图片", "Pictures"), ("MUSIC", "音乐", "Music"), ("VIDEOS", "视频", "Videos")]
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

fn run(cmd: &mut Command) -> Result<String, String> {
    let output = cmd.stdin(Stdio::null()).output().map_err(|e| format!("{} · {e}", cmd.get_program().to_string_lossy()))?;
    if !output.status.success() { return Err(String::from_utf8_lossy(&output.stderr).trim().to_string()); }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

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

pub fn device(action: &str, device: &str) -> Result<Option<PathBuf>, String> {
    run(Command::new("udisksctl").args([action, "-b", device]))?;
    if action == "mount" {
        let path = volumes()?.into_iter().find(|v| v.device == device).and_then(|v| v.mount);
        Ok(path)
    } else { Ok(None) }
}

pub fn connect(location: &str) -> Result<Option<PathBuf>, String> {
    let uri = url::Url::parse(location).map_err(|e| e.to_string())?;
    if !matches!(uri.scheme(), "sftp" | "smb" | "dav" | "davs" | "ftp") { return Err("请输入网络文件地址".into()); }
    let network = uri.as_str();
    let mount = run(Command::new("gio").args(["mount", network]));
    let info = run(Command::new("gio").args(["info", "-a", "standard::name", network]).env("LC_ALL", "C"));
    if let Ok(info) = &info && let Some(local) = info.lines().find_map(|s| s.strip_prefix("local path: ")) {
        return Ok(Some(local.into()));
    }
    mount?;
    Err("已连接。系统未提供本机路径，请检查 GVfs FUSE 挂载。".into())
}
