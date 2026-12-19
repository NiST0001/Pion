//! On-demand local previews. Formatting is independent of the window toolkit.
use std::{path::{Path, PathBuf}, fs};
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use chrono::{DateTime, Local};

pub fn archive(path: &Path) -> bool {
    matches!(extension(path).as_str(), "zip" | "7z" | "rar" | "tar" | "tgz" | "gz" | "bz2" | "xz" | "zst")
}
pub fn extension(path: &Path) -> String {
    path.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase()
}

pub fn properties(paths: &[PathBuf]) -> String {
    paths.iter().map(|p| {
        let m = match p.symlink_metadata() { Ok(m) => m, Err(e) => return format!("{} · {e}", p.display()) };
        let kind = if m.is_dir() { "文件夹".to_owned() } else if m.is_symlink() {
            format!("链接 → {}", fs::read_link(p).unwrap_or_default().display())
        } else { extension(p) };
        let size = if m.is_dir() {
            match fs::read_dir(p) {
                Ok(dir) => format!("{} 个直属项目", dir.count()),
                Err(e) => e.to_string(),
            }
        } else { format!("{} 字节", m.len()) };
        let time = |v| DateTime::<Local>::from(v).format("%Y-%m-%d %H:%M:%S").to_string();
        let modified = m.modified().map(time).unwrap_or_default();
        let created = m.created().map(|t| format!("创建 {}　", time(t))).unwrap_or_default();
        #[cfg(unix)]
        let permissions = format!("权限 {:04o}　用户 {}　组 {}", m.mode() & 0o7777, m.uid(), m.gid());
        #[cfg(windows)]
        let permissions = if m.permissions().readonly() { "只读属性：是" } else { "只读属性：否" };
        format!("{}\n{kind}　{size}\n{created}修改 {modified}\n{permissions}", p.display())
    }).collect::<Vec<_>>().join("\n\n")
}

use std::{io::{Read, Seek}, process::{Command, Stdio}};

fn output(cmd: &mut Command) -> Result<Vec<u8>, String> {
    let result = cmd.stdin(Stdio::null()).output().map_err(|e| format!("{} · {e}", cmd.get_program().to_string_lossy()))?;
    if result.status.success() { Ok(result.stdout) } else { Err(String::from_utf8_lossy(&result.stderr).trim().to_owned()) }
}

#[derive(PartialEq, Eq, Clone, Copy, Debug)]
pub enum Kind { Text, Markdown, Pdf, Video, Audio, Model, Directory, Archive, Document, Binary }

pub struct Document { pub kind: Kind, pub text: String, pub image: Option<Vec<u8>> }

impl Document {
    fn text(kind: Kind, text: String) -> Self { Self { kind, text, image: None } }
    fn picture(kind: Kind, text: String, image: Vec<u8>) -> Self { Self { kind, text, image: Some(image) } }
}

pub fn inspect(path: &Path, page: usize, hidden: bool) -> Result<Document, String> {
    use Kind::{Archive, Audio, Binary, Directory, Markdown, Pdf, Text, Video};
    let ext = extension(path);
    if path.is_dir() {
        let list = crate::directory::scan(path.to_owned(), crate::directory::Mode::Files).map_err(|e| e.to_string())?;
        let entries = list.entries.iter().filter(|e| hidden || !e.hidden)
            .map(|e| format!("{}　{}", if e.folder { "▸" } else { "·" }, e.path.file_name().unwrap().to_string_lossy())).collect::<Vec<_>>();
        return Ok(Document::text(Directory, format!("{} 项\n{}", entries.len(), entries.join("\n"))));
    }
    if archive(path) {
        let data = output(Command::new(crate::BSDTAR).arg("-tf").arg(path))?;
        return Ok(Document::text(Archive, String::from_utf8_lossy(&data).into_owned()));
    }
    let read = || fs::read(path).map_err(|e| e.to_string());
    match ext.as_str() {
        "pdf" => {
            let data = output(Command::new("pdftoppm").args(["-singlefile","-png","-scale-to","1440","-f",&(page+1).to_string()]).arg(path))?;
            Ok(Document::picture(Pdf, format!("第 {} 页",page+1), data))
        }
        "docx" | "pptx" | "xlsx" | "odt" | "ods" | "odp" => {
            let inner = match ext.as_str() {
                "docx" => "word/document.xml", "pptx" => "ppt/slides/slide*.xml",
                "xlsx" => "xl/sharedStrings.xml", _ => "content.xml",
            };
            let data = output(Command::new(crate::BSDTAR).arg("-xOf").arg(path).arg(inner))?;
            let xml = String::from_utf8_lossy(&data);
            let mut text = vec![];
            for part in xml.split("<?xml").filter(|s| !s.trim().is_empty()) {
                let part = part.split_once("?>").map_or(part, |(_, body)| body);
                let doc = roxmltree::Document::parse(part).map_err(|e| e.to_string())?;
                for p in doc.descendants().filter(|n| n.is_element() && matches!(n.tag_name().name(), "p" | "si" | "h")) {
                    text.push(p.descendants().filter(|n| n.is_text()).filter_map(|t| t.text()).collect::<String>());
                }
            }
            Ok(Document::text(Kind::Document, text.join("\n")))
        }
        "mp4" | "mov" | "mkv" | "webm" | "avi" | "m4v" | "mpg" | "flv" | "mpeg" | "m2ts" =>
            media(path, Video, page),
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "opus" | "aac" | "aiff" => media(path, Audio, page),
        "obj" | "stl" => model(&read()?, &ext, page),
        "gltf" | "glb" => {
            let bytes = read()?;
            let json = if ext == "glb" {
                let len = bytes.get(12..16).map(|n| u32::from_le_bytes(n.try_into().unwrap()) as usize).ok_or("GLB 头无效")?;
                bytes.get(20..20+len).ok_or("GLB 内容无效")?
            } else { &bytes };
            let value: serde_json::Value = serde_json::from_slice(json).map_err(|e| e.to_string())?;
            let mut lines = vec![format!("glTF · {}", value["asset"]["version"])];
            for key in ["scenes", "nodes", "meshes", "materials", "textures", "animations"] {
                if let Some(items) = value[key].as_array() {
                    lines.push(format!("{key} · {}", items.len()));
                    lines.extend(items.iter().filter_map(|v| v["name"].as_str().map(|s| format!("    {s}"))));
                }
            }
            Ok(Document::text(Kind::Document, lines.join("\n")))
        }
        _ => {
            let mut file = fs::File::open(path).map_err(|e| e.to_string())?;
            let mut data = vec![];
            let start = page as u64 * TEXT_PAGE;
            file.seek(std::io::SeekFrom::Start(start)).map_err(|e| e.to_string())?;
            // A codepoint crossing a boundary belongs to the page containing its first byte.
            file.take(TEXT_PAGE + 3).read_to_end(&mut data).map_err(|e| e.to_string())?;
            let boundary = |mut i: usize| {
                while data.get(i).is_some_and(|b| b & 0xc0 == 0x80) { i += 1; }
                i.min(data.len())
            };
            let data = &data[boundary(0)..boundary(TEXT_PAGE as usize)];
            if data.contains(&0) {
                if ext == "ts" { return media(path, Video, page); }
                return Ok(Document::text(Binary, properties(&[path.to_owned()])));
            }
            let text = String::from_utf8_lossy(data).into_owned();
            Ok(Document::text(if matches!(ext.as_str(), "md" | "mdx" | "markdown") { Markdown } else { Text }, text))
        }
    }
}

pub const TEXT_PAGE: u64 = 64 * 1024;

fn media(path: &Path, kind: Kind, page: usize) -> Result<Document,String> {
    let offset = page * 5;
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-v","error","-nostdin","-protocol_whitelist","file,pipe","-ss",&offset.to_string()]).arg("-i").arg(path);
    if kind == Kind::Audio {
        cmd.args(["-t","5","-filter_complex","atrim=duration=5,showwavespic=s=1024x260:colors=orange"]);
    } else { cmd.args(["-vf","scale=1280:720:force_original_aspect_ratio=decrease"]); }
    let data = output(cmd.args(["-frames:v","1","-f","image2pipe","-vcodec","png","-"]))?;
    if data.is_empty() { return Err("已到媒体末尾".into()); }
    let meta = output(Command::new("ffprobe").args(["-v","error","-protocol_whitelist","file,pipe","-show_entries",
        "stream=codec_name,width,height,sample_rate:format=duration","-of","csv=p=0"]).arg(path)).unwrap_or_default();
    let info = String::from_utf8_lossy(&meta).lines().collect::<Vec<_>>().join(" · ");
    Ok(Document::picture(kind, format!("{offset} 秒　{info}"), data))
}

fn model(data: &[u8], ext: &str, page: usize) -> Result<Document,String> {
    let mut vertices = vec![];
    let mut faces = vec![];
    let binary = data.get(80..84).map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize);
    if ext == "stl" && binary.is_some_and(|n| 84 + n * 50 == data.len()) {
        for tri in data[84..].chunks_exact(50) {
            let i = vertices.len();
            for v in tri[12..48].chunks_exact(12) {
                let f = |i:usize| f32::from_le_bytes(v[i..i+4].try_into().unwrap());
                vertices.push([f(0), f(4), f(8)]);
            }
            faces.push(vec![i, i+1, i+2]);
        }
    } else {
        for line in String::from_utf8_lossy(data).lines() {
            let mut words = line.split_whitespace();
            match words.next() {
                Some("v" | "vertex") => {
                    let mut next = || words.next().and_then(|s| s.parse::<f32>().ok()).ok_or("模型顶点无效");
                    vertices.push([next()?, next()?, next()?]);
                    let n = vertices.len();
                    if ext == "stl" && n % 3 == 0 { faces.push(vec![n-3, n-2, n-1]); }
                }
                Some("f") => {
                    let face = words.filter_map(|s| s.split('/').next()?.parse::<isize>().ok())
                        .map(|n| if n < 0 { vertices.len().wrapping_add_signed(n) } else { (n as usize).wrapping_sub(1) }).collect();
                    faces.push(face);
                }
                _ => {}
            }
        }
    }
    if faces.is_empty() { return Err("模型缺少网格面".into()); }
    let angle = (page as f32 * 30. + 30.).to_radians();
    let mut min = [f32::INFINITY; 2];
    let mut max = [f32::NEG_INFINITY; 2];
    let projected = vertices.iter().map(|[x,y,z]| {
        let pos = [angle.cos()*x-angle.sin()*z, -y*0.88 + 0.48*(angle.sin()*x+angle.cos()*z)];
        for i in 0..2 { min[i] = min[i].min(pos[i]); max[i] = max[i].max(pos[i]); }
        pos
    }).collect::<Vec<_>>();
    let scale = 950. / (max[0]-min[0]).max(max[1]-min[1]).max(f32::EPSILON);
    let mut svg = String::from(r##"<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024"><path stroke="#ffa965" stroke-width="1.3" fill="none" d=""##);
    for face in &faces {
        for (i,n) in face.iter().enumerate() {
            let point = projected.get(*n).ok_or("模型面索引无效")?;
            let xy = |i:usize| 512. + (point[i] - (min[i]+max[i])*0.5)*scale;
            svg.push_str(&format!("{}{:.1} {:.1}", if i == 0 { 'M' } else { 'L' }, xy(0), xy(1)));
        }
        svg.push('Z');
    }
    svg.push_str("\"/></svg>");
    Ok(Document::picture(Kind::Model, format!("{} 顶点 · {} 面", vertices.len(), faces.len()), svg.into_bytes()))
}
