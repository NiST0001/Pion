//! Local, sparse appearance and layout preferences. All I/O belongs to the window's store owner.
use std::{collections::BTreeSet, fs::{self, File, OpenOptions}, io::{self, Read, Write}, os::unix::{fs::{MetadataExt,OpenOptionsExt}, io::IntoRawFd}, path::{Path, PathBuf}};
use pion_raytrace_lab::{appearance::{persistent_controls, supported, SettingsSnapshot, UI_TARGETS}, panel::{Control, PanelEdit}};
use serde_json::{Map, Value, json};
use crate::dot_background::ui::{FontChoice, FontTarget};
use crate::{dot_background::{DEFAULT_DAWN_SEED, WallpaperSettings, WallpaperSource}, topbar::CommittedOrder, workspace_dock::DockLayout};

use crate::opening::{self, Config as Opening, Stage};

const OPENING_KEY: &str = "opening";
const TOPBAR_ORDER_KEY: &str = "topbar_tab_order";
const DOCK_LAYOUT_KEY: &str = "workspace_dock_layout";
const PROFILE_DOCK_LAYOUT_KEY: &str = "profile_workspace_dock_layout";
// Keep the v1 key on disk; its retired fields remain opaque.
const WALLPAPER_KEY: &str = "dot_matrix_background";

// Exact v1 transport keys owned by this store. Other extensions remain opaque.
const RETIRED_TRANSPORT_KEYS: &[&str] = &[
    "aa_samples", "glass_samples", "sample_footprint", "trace_grid", "firefly_suppression",
    "denoise", "roulette", "roulette_start", "roulette_variance",
    "adaptive", "adaptive_threshold", "adaptive_absolute", "adaptive_min_samples",
    "realtime", "realtime_paths", "live_budget", "target_samples", "resample",
    "hybrid_reflection",
];
// Removed glass recipes stay opaque across saves and Defaults.
const RETIRED_RECIPE_KEYS: &[&str] = &["frost_sampling", "reflection_quality", "screen_glass"];
// Old scene controls have no effect on the retained sources. Preserve their
// JSON verbatim, even across explicit F12 saves.
const RETIRED_SCENE_KEYS: &[&str] = &[
    "curve_brightness", "curve_width", "curve_saturation", "particle_brightness", "particle_size", "particle_saturation",
    "curve_brightness_ramp", "curve_width_ramp", "curve_saturation_ramp",
    "particle_brightness_ramp", "particle_size_ramp", "particle_saturation_ramp",
];

#[derive(Clone, Debug, PartialEq, Eq)]
struct Stamp { dev: u64, ino: u64, len: u64, mtime: i64, mtime_ns: i64, ctime: i64, ctime_ns: i64 }
impl Stamp {
    fn of(m: &fs::Metadata) -> Self { Self { dev: m.dev(), ino: m.ino(), len: m.len(), mtime: m.mtime(), mtime_ns: m.mtime_nsec(), ctime: m.ctime(), ctime_ns: m.ctime_nsec() } }
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct Source { bytes: Vec<u8>, stamp: Stamp }

pub struct Store {
    path: Option<PathBuf>, source: Option<Source>, document: Value,
    snapshot: Option<SettingsSnapshot>, error: Option<String>, blocked: bool,
}
impl Store {
    pub fn open(path: Option<PathBuf>) -> Self {
        let mut store = Self { path, source: None, document: json!({"version":1,"globals":{},"instances":{}}), snapshot: None, error: None, blocked: false };
        if store.path.is_none() { store.snapshot = Some(SettingsSnapshot::default()); return store; }
        if store.path.as_ref().map_or(true, |p| !p.is_absolute() || p.file_name().is_none() || p.parent().is_none()) {
            store.fail_read("invalid preferences path".into()); return store;
        }
        let path = store.path.clone().unwrap();
        match store.read_source(&path) {
            Ok(None) => { store.snapshot = Some(SettingsSnapshot::default()); }
            Ok(Some(source)) => match serde_json::from_slice::<Value>(&source.bytes).map_err(|e| e.to_string()).and_then(|v| parse_document(&v).map(|s| (v,s))) {
                Ok((v,s)) => { store.document = v; store.snapshot = Some(s); store.source = Some(source); }
                Err(e) => store.fail_read(e),
            },
            Err(e) => store.fail_read(e),
        }
        store
    }
    fn fail_read(&mut self, e: String) { eprintln!("UI preferences: {e}"); self.error = Some(e); self.blocked = true; }
    pub fn error(&self) -> Option<&str> { self.error.as_deref() }
    pub fn disabled(&self) -> bool { self.path.is_none() }
    pub fn load(&self) -> Option<SettingsSnapshot> { self.snapshot.clone() }
    pub(crate) fn font(&self, target: FontTarget) -> FontChoice {
        target.choice(self.document.get(target.key()).and_then(Value::as_str).unwrap_or_default())
    }
    pub(crate) fn composer_rows(&self) -> usize {
        self.document.get("composer_rows").and_then(Value::as_u64)
            .filter(|rows| *rows > 0).unwrap_or(20) as usize
    }
    pub(crate) fn save_composer_rows(&mut self, rows: usize) -> Result<(), String> {
        self.save_editor_setting("composer_rows", json!(rows))
    }
    pub(crate) fn save_font(&mut self, choice: &FontChoice) -> Result<(), String> {
        self.save_editor_setting(choice.1.key(), json!(choice.0))
    }
    fn save_editor_setting(&mut self, key: &str, value: Value) -> Result<(), String> {
        if self.disabled() { return Ok(()); }
        self.require_writable()?;
        let mut doc = self.document.clone();
        doc[key] = value;
        self.save_document(doc)
    }
    pub(crate) fn topbar_order(&self) -> Option<CommittedOrder> {
        let layout = self.document.get(TOPBAR_ORDER_KEY)?;
        if layout.get("version")?.as_u64() != Some(1) { return None; }
        let [first, second, third] = layout.get("ids")?.as_array()?.as_slice() else { return None; };
        CommittedOrder::parse(&[first.as_str()?, second.as_str()?, third.as_str()?])
    }
    pub(crate) fn dock_layout(&self) -> Option<DockLayout> {
        DockLayout::from_json(self.document.get(DOCK_LAYOUT_KEY)?).filter(|layout| !layout.profile_tabs())
    }
    /// Read the grouped business override, if explicitly saved before. With no
    /// override the window can adopt the shared profile's existing geometry.
    pub(crate) fn profile_dock_layout(&self) -> Option<DockLayout> {
        DockLayout::from_json(self.document.get(PROFILE_DOCK_LAYOUT_KEY)?).filter(DockLayout::profile_tabs)
    }
    /// Startup only decodes configuration; SVG contents are read by the explicit
    /// wallpaper owner, never by the preferences reader.
    pub(crate) fn wallpaper(&self) -> Result<WallpaperSettings, String> {
        if self.blocked { return Err(self.error.clone().unwrap_or_else(|| "UI preferences store is blocked".into())); }
        let Some(value) = self.document.get(WALLPAPER_KEY) else { return Ok(WallpaperSettings::default()); };
        parse_wallpaper(value)
    }
    pub(crate) fn save_wallpaper(&mut self, settings: &WallpaperSettings) -> Result<(), String> {
        settings.validate()?;
        if self.disabled() { return Ok(()); }
        self.require_writable()?;
        let previous = self.document.get(WALLPAPER_KEY);
        if let Some(value) = previous {
            if parse_wallpaper(value)? == *settings { return Ok(()); }
        }
        let mut value = previous.and_then(Value::as_object).cloned().unwrap_or_default();
        value.insert("version".into(), json!(1));
        let mode = match &settings.source {
            WallpaperSource::DawnProcedural => "dawn-procedural",
            WallpaperSource::Svg(path) => {
                value.insert("svg_path".into(), json!(path.to_str()));
                "svg"
            }
        };
        value.insert("animation".into(), json!(mode));
        // Omission represents the default; avoid adding this field to legacy profiles.
        if settings.dawn_seed != DEFAULT_DAWN_SEED || value.contains_key("dawn_seed") {
            value.insert("dawn_seed".into(), json!(settings.dawn_seed));
        }
        let mut document = self.document.clone();
        document[WALLPAPER_KEY] = Value::Object(value);
        self.save_document(document)
    }
    pub fn finish(&mut self) -> Result<(), String> { Ok(()) }
    fn close(&mut self, file: File, owner: &'static str) -> Result<(), String> {
        let fd = file.into_raw_fd();
        // Linux releases the descriptor even when close reports an I/O error.
        if unsafe { libc::close(fd) } == 0 { Ok(()) } else { Err(format!("{owner} close: {}", io::Error::last_os_error())) }
    }
    /// Explicit retry adopts a repaired source; a failed retry leaves the source intact.
    pub fn reload(&mut self) -> Result<(), String> {
        let fresh = Self::open(self.path.clone());
        if let Some(error) = fresh.error.clone() { return Err(error); }
        *self = fresh;
        Ok(())
    }
    fn read_source(&mut self, path: &Path) -> Result<Option<Source>, String> {
        let mut f = match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW|libc::O_NONBLOCK).open(path) { Ok(f) => f, Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None), Err(e) => return Err(e.to_string()) };
        let result = (|| -> Result<Source,String> {
            let metadata=f.metadata().map_err(|e|e.to_string())?;
            if !metadata.is_file() { return Err("preferences source is not a regular file".into()); }
            let before = Stamp::of(&metadata);
            let mut bytes = Vec::new(); f.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
            let after = Stamp::of(&f.metadata().map_err(|e| e.to_string())?);
            let path_stamp = Stamp::of(&fs::metadata(path).map_err(|e| e.to_string())?);
            if before != after || after != path_stamp || bytes.len() as u64 != after.len { return Err("preferences changed during read".into()); }
            Ok(Source { bytes, stamp: after })
        })();
        self.close(f, "source read")?; result.map(Some)
    }
    pub fn save(&mut self, snapshot: &SettingsSnapshot) -> Result<(), String> {
        self.require_writable()?;
        let mut doc = self.document.clone(); update_document(&mut doc, snapshot)?;
        // Publish the same appearance snapshot that reopening the saved document will decode.
        let decoded = parse_document(&doc)?;
        self.save_document(doc)?;
        self.snapshot = Some(decoded);
        Ok(())
    }
    pub(crate) fn save_topbar_order(&mut self, order: CommittedOrder) -> Result<(), String> {
        if self.disabled() { return Ok(()); } // The Entity retains the committed order.
        self.require_writable()?;
        // A future or malformed order stays opaque, including during a drop.
        if self.document.get(TOPBAR_ORDER_KEY).is_some() {
            let saved = self.topbar_order().ok_or("invalid or unsupported topbar order; save refused")?;
            if saved == order { return Ok(()); }
        }
        // Start from the last verified document, never from the live F12 state.
        let mut doc = self.document.clone();
        let mut layout = doc.get(TOPBAR_ORDER_KEY).and_then(Value::as_object).cloned().unwrap_or_default();
        layout.insert("version".into(), json!(1));
        layout.insert("ids".into(), json!(order.keys()));
        doc[TOPBAR_ORDER_KEY] = Value::Object(layout);
        self.save_document(doc)
    }
    pub(crate) fn opening(&self) -> Opening {
        let value = &self.document[OPENING_KEY];
        let mut config = Opening::default();
        config.enabled = value["enabled"].as_bool().unwrap_or(config.enabled);
        for stage in Stage::ALL {
            let source = &value[stage.key()];
            let clip = &mut config.clips[stage as usize];
            if let Ok(direction) = serde_json::from_value(source["direction"].clone()) {
                clip.direction = direction;
            }
            if let Some(seconds) = source["seconds"].as_f64() {
                clip.seconds = seconds.clamp(f64::from(opening::LENGTH.min), f64::from(opening::LENGTH.max));
            }
            if let Some(speed) = source["speed"].as_f64() {
                clip.speed = (speed as f32).clamp(opening::MIN_SPEED, opening::MAX_SPEED);
            }
        }
        config
    }

    pub(crate) fn save_opening(&mut self, config: Opening) -> Result<(), String> {
        if self.disabled() { return Ok(()); }
        self.require_writable()?;
        if config == self.opening() { return Ok(()); }
        let mut doc = self.document.clone();
        let mut value = doc[OPENING_KEY].as_object().cloned().unwrap_or_default();
        value.insert("enabled".into(), json!(config.enabled));
        for stage in Stage::ALL {
            let clip = config.clips[stage as usize];
            let mut fields = value.get(stage.key()).and_then(Value::as_object).cloned().unwrap_or_default();
            fields.insert("direction".into(), json!(clip.direction));
            fields.insert("speed".into(), json!(clip.speed));
            fields.insert("seconds".into(), json!(clip.seconds));
            value.insert(stage.key().into(), Value::Object(fields));
        }
        doc[OPENING_KEY] = Value::Object(value);
        self.save_document(doc)
    }

    pub(crate) fn sidebar_layout(&self) -> crate::sidebar::SidebarLayout {
        serde_json::from_value(self.document["sidebar_tree"].clone()).unwrap_or_default()
    }

    pub(crate) fn save_sidebar_layout(&mut self, layout: &crate::sidebar::SidebarLayout) -> Result<(), String> {
        // Compare against the accepted in-memory snapshot before reload touches disk.
        if self.disabled() || (!self.blocked && self.sidebar_layout() == *layout) { return Ok(()); }
        self.require_writable()?;
        let mut doc = self.document.clone();
        doc["sidebar_tree"] = json!(layout);
        self.save_document(doc)
    }

    pub(crate) fn save_dock_layout(&mut self, layout: &DockLayout) -> Result<(), String> {
        if self.disabled() { return Ok(()); } // Same in-memory policy as topbar order.
        self.require_writable()?;
        let profile = layout.profile_tabs();
        let key = if profile { PROFILE_DOCK_LAYOUT_KEY } else { DOCK_LAYOUT_KEY };
        let previous = self.document.get(key);
        if let Some(value) = previous {
            let saved = DockLayout::from_json(value).filter(|saved| saved.profile_tabs() == profile)
                .ok_or("invalid or unsupported workspace dock layout; save refused")?;
            if saved == *layout { return Ok(()); }
        } else if *layout == DockLayout::default() {
            return Ok(());
        }
        let candidate = layout.to_json(previous);
        if DockLayout::from_json(&candidate).as_ref() != Some(layout) {
            return Err("invalid workspace dock layout".into());
        }
        let mut doc = self.document.clone();
        doc[key] = candidate;
        self.save_document(doc)
    }
    fn require_writable(&mut self) -> Result<(), String> {
        if self.disabled() { return Err("UI preferences persistence is disabled".into()); }
        self.reload()
    }
    fn save_document(&mut self, doc: Value) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(&doc).map_err(|e| e.to_string())?;
        let path = self.path.clone().ok_or("invalid preferences path")?;
        let parent = path.parent().ok_or("invalid preferences parent")?;
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let name = path.file_name().ok_or("invalid preferences filename")?.to_string_lossy();
        let lock_path = parent.join(format!(".{name}.lock"));
        let temp_path = parent.join(format!(".{name}.{}.tmp", std::process::id()));
        let lock = OpenOptions::new().write(true).create_new(true).open(&lock_path).map_err(|e| format!("preferences lock: {e}"))?;
        let lock_stamp = match lock.metadata() {
            Ok(m) => Stamp::of(&m),
            Err(e) => { self.close(lock, "transaction lock")?; return Err(e.to_string()); }
        };
        let result = self.publish(&path, &temp_path, &bytes);
        let lock_close = self.close(lock, "transaction lock");
        if fs::symlink_metadata(&lock_path).ok().map(|m| Stamp::of(&m)) == Some(lock_stamp) { let _ = fs::remove_file(&lock_path); }
        result.and(lock_close)?;
        self.document = doc;
        Ok(())
    }
    fn publish(&mut self, path: &Path, temp: &Path, bytes: &[u8]) -> Result<(), String> {
        if self.read_source(path)? != self.source { return Err("preferences source changed; save refused".into()); }
        let mut file = OpenOptions::new().write(true).create_new(true).open(temp).map_err(|e| format!("preferences temporary file: {e}"))?;
        let temp_identity = file.metadata().map(|m| (m.dev(),m.ino())).map_err(|e| e.to_string());
        let written = file.write_all(bytes).and_then(|_| file.sync_all()).map_err(|e| e.to_string());
        let closed = self.close(file, "temporary write");
        let identity = temp_identity?;
        let result = (|| {
            closed?;
            written?;
            if self.read_source(path)? != self.source { return Err("preferences source changed; save refused".into()); }
            let m = fs::symlink_metadata(temp).map_err(|e| e.to_string())?;
            if (m.dev(),m.ino()) != identity { return Err("temporary file changed".into()); }
            // Existing sources are serialized with cooperating writers; initial creation
            // uses an atomic no-replace link even against an uncooperative creator.
            if self.source.is_none() {
                publish_new(temp, path)?;
                let m = fs::symlink_metadata(temp).map_err(|e| e.to_string())?;
                if (m.dev(),m.ino()) != identity { return Err("temporary file changed after publish".into()); }
                fs::remove_file(temp).map_err(|e| e.to_string())?;
            } else { fs::rename(temp, path).map_err(|e| e.to_string())?; }
            let source = self.read_source(path)?.ok_or("published preferences missing")?;
            if source.bytes != bytes { return Err("published preferences changed".into()); }
            self.source = Some(source); Ok(())
        })();
        if fs::symlink_metadata(temp).ok().map(|m| (m.dev(),m.ino())) == Some(identity) { let _ = fs::remove_file(temp); }
        result
    }
}
fn parse_wallpaper(value: &Value) -> Result<WallpaperSettings, String> {
    let object = value.as_object().ok_or("invalid wallpaper preferences")?;
    if object.get("version").and_then(Value::as_u64) != Some(1) {
        return Err("unsupported wallpaper preferences version".into());
    }
    // Only the explicit color mode authorizes an SVG load. In particular, a
    // legacy SVG outline path is never treated as a color wallpaper.
    let source = match object.get("animation") {
        None => WallpaperSource::DawnProcedural,
        Some(Value::String(mode)) => match mode.as_str() {
            "svg" => WallpaperSource::Svg(object.get("svg_path").and_then(Value::as_str)
                .ok_or("invalid wallpaper SVG path")?.into()),
            "dawn-procedural" | "dawn-raster" | "dawn" | "horizon" | "scene"
            | "cycle" | "wave" | "scan" | "ripple" | "orbit" | "static" => WallpaperSource::DawnProcedural,
            _ => return Err("unknown wallpaper mode".into()),
        },
        _ => return Err("invalid wallpaper mode".into()),
    };
    let dawn_seed = match object.get("dawn_seed") {
        None => DEFAULT_DAWN_SEED,
        Some(value) => uint(value).map_err(|_| "invalid wallpaper dawn_seed")?,
    };
    let settings = WallpaperSettings { source, dawn_seed };
    settings.validate()?;
    Ok(settings)
}
fn publish_new(temp: &Path, path: &Path) -> Result<(), String> {
    fs::hard_link(temp, path).map_err(|e| format!("preferences initial publish: {e}"))
}
fn uint(v: &Value) -> Result<u32,String> { v.as_u64().and_then(|n| u32::try_from(n).ok()).ok_or_else(|| "expected u32".into()) }
fn scalar_valid(c: Control, x: f32) -> bool {
    use Control::*;
    if !x.is_finite() { return false; }
    match c {
        Paused | AntiAlias | Glass | UiLights | GlassReflections => x == 0.0 || x == 1.0,
        BlurQuality => (1.0..=3.0).contains(&x) && x.fract() == 0.0,
        Exposure | LightExposure | LightAttenuation | ReflectionExposure | ReflectionAttenuation => true,
        EdgeWidth | AaThreshold | AaRadius => x > 0.0,
        _ => persistent_controls().contains(&c) && x >= 0.0,
    }
}
fn json_scalar_valid(c: Control, n: f64) -> bool {
    let discrete = match c {
        Control::Paused | Control::AntiAlias | Control::Glass | Control::UiLights | Control::GlassReflections => n == 0.0 || n == 1.0,
        Control::BlurQuality => (1.0..=3.0).contains(&n) && n.fract() == 0.0,
        _ => true,
    };
    discrete && scalar_valid(c, n as f32)
}
fn object(v: &Value) -> Result<&Map<String,Value>,String> { v.as_object().ok_or_else(|| "expected object".into()) }
fn parse_edits(v: &Value, id: u64) -> Result<Vec<PanelEdit>,String> {
    let mut edits = Vec::new();
    let Some(fields) = v.as_object() else { return Ok(edits); };
    for (key, value) in fields {
        if RETIRED_TRANSPORT_KEYS.contains(&key.as_str()) || RETIRED_RECIPE_KEYS.contains(&key.as_str())
            || RETIRED_SCENE_KEYS.contains(&key.as_str()) { continue; }
        let Some(c) = Control::from_key(key) else { continue; };
        if !persistent_controls().contains(&c) || !supported(id,c) { continue; }
        let Some(n) = value.as_f64() else { continue; };
        if !json_scalar_valid(c, n) { continue; }
        edits.push(PanelEdit::scalar(c, n as f32));
    }
    Ok(edits)
}
fn known_instance_key(key: &str) -> Option<u64> {
    let id = key.parse::<u64>().ok()?;
    (id != 0 && id.to_string() == key && UI_TARGETS.iter().any(|(n,_)| *n == id)).then_some(id)
}
fn parse_document(v: &Value) -> Result<SettingsSnapshot,String> {
    let o = object(v)?;
    if o.get("version").and_then(Value::as_u64) != Some(1) { return Err("unsupported preferences version".into()); }
    let globals = o.get("globals").map(|value| parse_edits(value, 0)).transpose()?.unwrap_or_default();
    let mut instances = Vec::new();
    for (key, value) in o.get("instances").and_then(Value::as_object).into_iter().flatten() {
        let Some(id) = known_instance_key(key) else { continue; };
        let edits = parse_edits(value,id)?;
        if !edits.is_empty() { instances.push((id,edits)); }
    }
    Ok(SettingsSnapshot { globals, instances })
}
fn write_edits(o: &mut Map<String,Value>, edits: &[PanelEdit], id: u64) -> Result<(),String> {
    let mut seen = BTreeSet::new();
    for e in edits {
        let key = e.control.key();
        if RETIRED_SCENE_KEYS.contains(&key) { continue; }
        if e.inherit || !supported(id,e.control) || !persistent_controls().contains(&e.control) || !seen.insert(key) { return Err("invalid or duplicate preference edit".into()); }
        if !scalar_valid(e.control,e.value) { return Err("invalid scalar edit".into()); }
        o.insert(key.into(),json!(e.value));
    }
    o.retain(|k,v| RETIRED_RECIPE_KEYS.contains(&k.as_str())
        || RETIRED_SCENE_KEYS.contains(&k.as_str())
        || Control::from_key(k).map_or(true, |c| !supported(id, c) || !persistent_controls().contains(&c)
            || seen.contains(k.as_str()) || !v.as_f64().is_some_and(|x| json_scalar_valid(c, x))));
    Ok(())
}
fn update_document(v: &mut Value, snapshot: &SettingsSnapshot) -> Result<(),String> {
    let o = v.as_object_mut().ok_or("invalid preferences document")?;
    let globals = o.entry("globals").or_insert_with(|| json!({}));
    if let Some(globals) = globals.as_object_mut() {
        write_edits(globals, &snapshot.globals, 0)?;
    } else if !snapshot.globals.is_empty() {
        let mut fields = Map::new();
        write_edits(&mut fields, &snapshot.globals, 0)?;
        *globals = Value::Object(fields);
    }
    let instances = o.entry("instances").or_insert_with(|| json!({}));
    if !instances.is_object() && !snapshot.instances.is_empty() { *instances = json!({}); }
    let Some(instances) = instances.as_object_mut() else { return Ok(()); };
    let mut seen = BTreeSet::new();
    for (id,edits) in &snapshot.instances {
        if *id == 0 || !UI_TARGETS.iter().any(|(n,_)| n == id) || !seen.insert(*id) { return Err("invalid instance".into()); }
        let entry = instances.entry(id.to_string()).or_insert_with(|| json!({}));
        if !entry.is_object() { *entry = json!({}); }
        write_edits(entry.as_object_mut().unwrap(),edits,*id)?;
    }
    for (key,value) in instances.iter_mut() {
        if let Some(id) = known_instance_key(key) {
            if !seen.contains(&id) && let Some(fields) = value.as_object_mut() { write_edits(fields, &[], id)?; }
        }
    }
    instances.retain(|key,value| known_instance_key(key).is_none() || value.as_object().map_or(true, |o| !o.is_empty()));
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn blur_quality_is_strict_sparse_global_and_preserves_retired_recipe() {
        use super::*;
        let mut doc = json!({"version":1,"globals":{"frost_sampling":{"opaque":true}},"instances":{}});
        assert!(parse_document(&doc).unwrap().globals.is_empty());
        for quality in [1.0, 2.0, 3.0] {
            let snapshot = SettingsSnapshot { globals: vec![PanelEdit::scalar(Control::BlurQuality, quality)], instances: vec![] };
            update_document(&mut doc, &snapshot).unwrap();
            assert_eq!(parse_document(&doc).unwrap(), snapshot);
            assert_eq!(doc["globals"]["frost_sampling"], json!({"opaque":true}));
        }
        update_document(&mut doc, &SettingsSnapshot::default()).unwrap();
        assert!(doc["globals"].get("blur_quality").is_none());
        for invalid in [json!(0), json!(4), json!(1.5), json!(2.00000000001), json!("2"), Value::Null] {
            let mut bad = doc.clone(); bad["globals"]["blur_quality"] = invalid;
            assert_eq!(parse_document(&bad).unwrap(), SettingsSnapshot::default());
        }
        for &(id, _) in UI_TARGETS.iter().skip(1) {
            let mut bad = doc.clone(); bad["instances"][id.to_string()] = json!({"blur_quality":2});
            assert_eq!(parse_document(&bad).unwrap(), SettingsSnapshot::default());
        }
    }

    use super::*;

    #[test]
    fn light_parameters_roundtrip_signed_values_zero_and_source_scope() {
        let mut doc = json!({"version":1,"globals":{"light_exposure":-12.0,"light_attenuation":8.0,"future":7},
            "instances":{"100":{"light_exposure":0.0,"light_attenuation":0.0},
                "3001":{"light_exposure":-1.5,"light_attenuation":6.0},
                "3000":{"light_exposure":-3.0,"light_attenuation":2.0}}});
        let snapshot = parse_document(&doc).unwrap();
        assert_eq!(snapshot.globals.len(), 2);
        assert!(snapshot.globals.contains(&PanelEdit::scalar(Control::LightExposure, -12.0)));
        assert!(snapshot.globals.contains(&PanelEdit::scalar(Control::LightAttenuation, 8.0)));
        assert_eq!(snapshot.instances.len(), 2);
        assert!(snapshot.instances.iter().any(|(id, edits)| *id == 100
            && edits.contains(&PanelEdit::scalar(Control::LightExposure, 0.0))
            && edits.contains(&PanelEdit::scalar(Control::LightAttenuation, 0.0))));
        update_document(&mut doc, &snapshot).unwrap();
        assert_eq!(parse_document(&doc).unwrap(), snapshot);
        assert_eq!(doc["globals"]["future"], json!(7));
        update_document(&mut doc, &SettingsSnapshot::default()).unwrap();
        assert!(doc["globals"].get("light_exposure").is_none());
        assert!(doc["globals"].get("light_attenuation").is_none());
        assert!(doc["instances"].get("100").is_none());
        assert!(doc["instances"].get("3001").is_none());
        assert_eq!(doc["instances"]["3000"]["light_exposure"], json!(-3.0));
        for control in [Control::LightExposure, Control::LightAttenuation] {
            for value in [-75.0, -50.0, -0.1, 0.0, 50.0, 75.0] {
                assert!(scalar_valid(control, value));
            }
            for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
                assert!(!scalar_valid(control, invalid));
            }
        }
        for value in [-50.0, -0.1, 0.0, 50.0] {
            let mut doc = json!({"version":1,
                "globals":{"light_exposure":value,"light_attenuation":value},
                "instances":{"100":{"light_exposure":value,"light_attenuation":value},
                    "3001":{"light_exposure":value,"light_attenuation":value}}});
            let snapshot = parse_document(&doc).unwrap();
            let expected = vec![PanelEdit::scalar(Control::LightExposure, value),
                PanelEdit::scalar(Control::LightAttenuation, value)];
            assert_eq!(snapshot.globals.len(), expected.len());
            assert!(expected.iter().all(|edit| snapshot.globals.contains(edit)));
            assert_eq!(snapshot.instances.len(), 2);
            for id in [100, 3001] {
                let (_, edits) = snapshot.instances.iter().find(|(target, _)| *target == id).unwrap();
                assert_eq!(edits.len(), expected.len());
                assert!(expected.iter().all(|edit| edits.contains(edit)));
            }
            update_document(&mut doc, &snapshot).unwrap();
            assert_eq!(parse_document(&doc).unwrap(), snapshot);
        }
    }

    #[test]
    fn reflection_parameters_roundtrip_signed_values_and_preserve_other_fields() {
        let mut doc = json!({"version":1,"future":{"keep":true},
            "globals":{"light_exposure":-12.0,"light_attenuation":8.0,"future":[7]},
            "instances":{"100":{"light_exposure":0.0,"reflection_exposure":-3.0},
                "3001":{"light_attenuation":-4.0,"future":{"keep":1}}}});
        let original = parse_document(&doc).unwrap();
        for value in [-75.0, -50.0, -0.1, 0.0, 50.0, 75.0] {
            let edits = vec![PanelEdit::scalar(Control::ReflectionExposure, value),
                PanelEdit::scalar(Control::ReflectionAttenuation, value)];
            let mut snapshot = original.clone();
            snapshot.globals.extend(edits.iter().copied());
            for id in 3000..=3003 {
                if let Some((_, fields)) = snapshot.instances.iter_mut().find(|(target, _)| *target == id) {
                    fields.extend(edits.iter().copied());
                } else { snapshot.instances.push((id, edits.clone())); }
            }
            update_document(&mut doc, &snapshot).unwrap();
            let reopened = parse_document(&doc).unwrap();
            assert_eq!(reopened.globals.len(), snapshot.globals.len());
            assert!(snapshot.globals.iter().all(|edit| reopened.globals.contains(edit)));
            assert_eq!(reopened.instances.len(), snapshot.instances.len());
            for (id, fields) in &snapshot.instances {
                let (_, actual) = reopened.instances.iter().find(|(target, _)| target == id).unwrap();
                assert_eq!(actual.len(), fields.len());
                assert!(fields.iter().all(|edit| actual.contains(edit)));
            }
            assert_eq!(doc["future"], json!({"keep":true}));
            assert_eq!(doc["globals"]["future"], json!([7]));
            assert_eq!(doc["instances"]["100"]["reflection_exposure"], json!(-3.0));
            assert_eq!(doc["instances"]["3001"]["future"], json!({"keep":1}));
            // Global Defaults keeps all local overrides and the older source parameters.
            let mut defaults = reopened.clone();
            defaults.globals = original.globals.clone();
            update_document(&mut doc, &defaults).unwrap();
            assert_eq!(parse_document(&doc).unwrap(), defaults);
            assert!(doc["globals"].get("reflection_exposure").is_none());
            assert!(doc["globals"].get("reflection_attenuation").is_none());
            assert_eq!(doc["instances"]["3000"]["reflection_exposure"], json!(value));
        }
        update_document(&mut doc, &original).unwrap();
        assert_eq!(parse_document(&doc).unwrap(), original);
        assert_eq!(doc["globals"]["light_exposure"], json!(-12.0));
        assert_eq!(doc["globals"]["light_attenuation"], json!(8.0));
        assert_eq!(doc["instances"]["3001"]["light_attenuation"], json!(-4.0));
        for control in [Control::ReflectionExposure, Control::ReflectionAttenuation] {
            for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
                assert!(!scalar_valid(control, invalid));
            }
        }
    }

    #[test]
    fn mixed_fields_keep_valid_zero_and_finite_values_while_preserving_opaque_json() {
        let mut doc = json!({"version":1,"globals":{"ui_lights":0.0,"exposure":12.0,
            "anti_alias":"bad","blur_quality":2.00000000001,"aa_samples":{"legacy":true},"future":[1]},
            "instances":{"3000":{"opacity":0.0,"reflection_strength":6.0,"glass_red":null},"3001":"bad"}});
        let snapshot = parse_document(&doc).unwrap();
        assert!(snapshot.globals.contains(&PanelEdit::scalar(Control::UiLights, 0.0)));
        assert!(snapshot.globals.contains(&PanelEdit::scalar(Control::Exposure, 12.0)));
        assert_eq!(snapshot.instances[0].0, 3000);
        assert!(snapshot.instances[0].1.contains(&PanelEdit::scalar(Control::Opacity, 0.0)));
        assert!(snapshot.instances[0].1.contains(&PanelEdit::scalar(Control::ReflectionStrength, 6.0)));
        let before = doc.clone();
        update_document(&mut doc, &snapshot).unwrap();
        assert_eq!(doc, before);
        update_document(&mut doc, &SettingsSnapshot::default()).unwrap();
        assert!(doc["globals"].get("ui_lights").is_none());
        assert_eq!(doc["globals"]["anti_alias"], before["globals"]["anti_alias"]);
        assert_eq!(doc["globals"]["blur_quality"], before["globals"]["blur_quality"]);
        assert_eq!(doc["globals"]["aa_samples"], before["globals"]["aa_samples"]);
        assert_eq!(doc["instances"]["3000"]["glass_red"], Value::Null);
        assert_eq!(doc["instances"]["3001"], json!("bad"));
    }

    fn path() -> PathBuf {
        static NEXT:std::sync::atomic::AtomicU64=std::sync::atomic::AtomicU64::new(0);
        let p=std::env::temp_dir().join(format!("pion-ui-preferences-{}-{}",std::process::id(),NEXT.fetch_add(1,std::sync::atomic::Ordering::Relaxed)));
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(&p).unwrap(); p.join("settings.json")
    }
    #[test]
    fn opening_restores_independent_clips_and_keeps_other_preferences() {
        use opening::{Clip, Direction};
        let p = path();
        let bytes = br#"{"version":1,"globals":{},"instances":{},"opening":{"future":1,"hold":{"extra":42}},"ui_font":"Pixel"}"#;
        fs::write(&p, bytes).unwrap();
        let mut store = Store::open(Some(p.clone()));
        assert_eq!(store.opening(), Opening::default());
        assert_eq!(fs::read(&p).unwrap(), bytes);
        let config = Opening { enabled: false, clips: [
            Clip { direction: Direction::Up, seconds: 2.75, speed: 0.25 },
            Clip { direction: Direction::Radial, seconds: 2.75, speed: 1.65 },
            Clip { direction: Direction::Left, seconds: 2.75, speed: 4. },
        ] };
        store.save_opening(config).unwrap();
        let reopened = Store::open(Some(p.clone()));
        assert_eq!(reopened.opening(), config);
        assert_eq!(reopened.font(FontTarget::Ui).0, "Pixel");
        assert_eq!(reopened.document[OPENING_KEY]["future"], 1);
        assert_eq!(reopened.document[OPENING_KEY]["hold"]["extra"], 42);
        fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    #[test]
    fn bad_known_field_is_opaque_while_other_preferences_remain_writable() {
        let p = path();
        let bytes = br#"{"version":1,"globals":{"blur_quality":2.00000000001,"frost_sampling":3},"instances":{}}"#;
        fs::write(&p, bytes).unwrap();
        let mut store = Store::open(Some(p.clone()));
        assert_eq!(store.load(), Some(SettingsSnapshot::default()));
        assert!(store.error().is_none());
        let snapshot = SettingsSnapshot { globals: vec![PanelEdit::scalar(Control::Exposure, 12.0)], instances: vec![] };
        store.save(&snapshot).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
        assert_eq!(saved["globals"]["blur_quality"], json!(2.00000000001));
        assert_eq!(saved["globals"]["exposure"], json!(12.0));
        store.finish().unwrap();
        fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    #[test]
    fn explicit_save_recovers_after_a_bad_initial_read_is_repaired() {
        let p = path();
        fs::write(&p, b"broken").unwrap();
        let mut store = Store::open(Some(p.clone()));
        assert!(store.load().is_none());
        assert!(store.reload().is_err());
        assert_eq!(fs::read(&p).unwrap(), b"broken");
        fs::write(&p, br#"{"version":1,"globals":{},"instances":{},"future":7}"#).unwrap();
        store.save(&SettingsSnapshot::default()).unwrap();
        assert!(store.error().is_none());
        assert_eq!(store.document["future"], json!(7));
        store.finish().unwrap();
        fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    #[test]
    fn restored_composer_keeps_only_saved_global_sources_on_reopen() {
        // v1 included both explicit zeroes and ordinary defaults. Treat present
        // keys as authored; a later save of an unrelated edit must keep holes.
        let mut doc = json!({"version":1,"globals":{"opacity":0.0,"glass_red":1.0,"glass_brightness":2.0},
            "instances":{"3000":{"opacity":0.8,"glass_red":0.25,"future":7},"3002":{"glass_blue":0.5}}});
        let mut snapshot = parse_document(&doc).unwrap();
        snapshot.instances.retain(|(id,_)| *id != 3000); // renderer cleared this whole target
        snapshot.globals.push(PanelEdit::scalar(Control::Exposure, 1.0));
        update_document(&mut doc, &snapshot).unwrap();
        assert_eq!(doc["instances"]["3000"], json!({"future":7}));
        let reopened = parse_document(&doc).unwrap();
        assert!(reopened.instances.iter().all(|(id,_)| *id != 3000));
        assert_eq!(reopened.instances, snapshot.instances);
        for (control,value) in [(Control::Opacity,0.0),(Control::GlassRed,1.0),(Control::GlassBrightness,2.0)] {
            assert!(reopened.globals.contains(&PanelEdit::scalar(control,value)));
        }
        assert!(!reopened.globals.iter().any(|e| e.control == Control::ReflectionRoughness));
    }

    #[test]
    fn roundtrip_preserves_sparse_overrides_and_unknown_fields() {
        let p=path();fs::write(&p,br#"{"version":1,"globals":{},"instances":{},"future":{"keep":7}}"#).unwrap();
        let snapshot=SettingsSnapshot {globals:vec![PanelEdit::scalar(Control::AaStrength,0.5),PanelEdit::scalar(Control::Sharpen,3.0),PanelEdit::scalar(Control::UiBrightness,1.5)],instances:vec![(3002,vec![PanelEdit::scalar(Control::Opacity,0.7)])]};
        let mut s=Store::open(Some(p.clone()));s.save(&snapshot).unwrap();s.finish().unwrap();
        let loaded=Store::open(Some(p.clone())).load().unwrap();assert_eq!(loaded,snapshot);
        let doc:Value=serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();assert_eq!(doc["future"]["keep"],7);
        assert!(doc["instances"]["3002"].get("reflection_strength").is_none());
        let cleared=SettingsSnapshot {globals:snapshot.globals,instances:vec![]};s.save(&cleared).unwrap();
        assert!(Store::open(Some(p.clone())).load().unwrap().instances.is_empty());
        fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }
    #[test]
    fn no_saved_wallpaper_defaults_to_procedural_dawn_read_only() {
        let p = path();
        let check_default = |store: Store| assert_eq!(store.wallpaper().unwrap(), WallpaperSettings::default());
        check_default(Store::open(Some(p.clone())));
        assert!(!p.exists());
        let bytes = br#"{"version":1,"globals":{},"instances":{},"future":{"keep":7}}"#;
        fs::write(&p, bytes).unwrap();
        check_default(Store::open(Some(p.clone())));
        assert_eq!(fs::read(&p).unwrap().as_slice(), bytes);
        fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    #[test]
    fn retired_wallpaper_modes_and_keys_read_as_dawn() {
        let mut old = json!({"version":1,"text":"旧文字 Ω","svg_path":"/local/shape.svg",
            "brightness":401,"bloom":{"opaque":true},"gradient_direction":null,"gradient_animated":0});
        assert_eq!(parse_wallpaper(&old).unwrap(), WallpaperSettings::default());
        old["dawn_seed"] = json!(42);
        for mode in ["scene", "dawn-raster", "dawn", "horizon", "cycle", "wave", "scan", "ripple", "orbit", "static"] {
            old["animation"] = json!(mode);
            assert_eq!(parse_wallpaper(&old).unwrap(), WallpaperSettings { dawn_seed: 42, ..Default::default() });
        }
    }

    #[test]
    fn wallpaper_read_does_not_write_and_explicit_save_preserves_opaque_fields() {
        let p = path();
        let original = json!({"version":1,"globals":{},"instances":{},"media_future":{"keep":7},
            "dot_matrix_background":{"version":1,"text":"Keep","svg_path":"/local/old-outline.svg",
                "animation":"ripple","brightness":401,"bloom":100,"gradient_direction":315,
                "gradient_animated":false,"future":{"keep":true}}});
        let bytes = serde_json::to_vec(&original).unwrap();
        fs::write(&p, &bytes).unwrap();
        let mut store = Store::open(Some(p.clone()));
        let mut settings = store.wallpaper().unwrap();
        assert_eq!(settings, WallpaperSettings::default());
        assert_eq!(fs::read(&p).unwrap(), bytes);
        store.save_wallpaper(&settings).unwrap();
        assert_eq!(fs::read(&p).unwrap(), bytes);

        settings.dawn_seed = u32::MAX;
        store.save_wallpaper(&settings).unwrap();
        let mut expected = original.clone();
        expected[WALLPAPER_KEY]["dawn_seed"] = json!(u32::MAX);
        expected[WALLPAPER_KEY]["animation"] = json!("dawn-procedural");
        let saved: Value = serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
        assert_eq!(saved, expected);
        let mut reopened = Store::open(Some(p.clone()));
        assert_eq!(reopened.wallpaper().unwrap(), settings);
        assert_eq!(reopened.composer_rows(), 20);
        reopened.save_composer_rows(28).unwrap();
        expected["composer_rows"] = json!(28);
        assert_eq!(Store::open(Some(p.clone())).composer_rows(), 28);
        assert_eq!(reopened.font(FontTarget::Emoji).0, "Noto Color Emoji");
        for (target, value) in [(FontTarget::Ui, "Fixture Font"), (FontTarget::Code, "Maple Mono"),
            (FontTarget::Emoji, "/local/emoji.ttf")] {
            reopened.save_font(&target.choice(value)).unwrap();
            expected[target.key()] = json!(value);
            assert_eq!(Store::open(Some(p.clone())).font(target).0, value);
        }
        reopened.save_font(&FontTarget::Emoji.choice("  ")).unwrap();
        expected["emoji_font"] = json!("Noto Color Emoji");
        assert_eq!(Store::open(Some(p.clone())).font(FontTarget::Emoji).0, "Noto Color Emoji");

        settings.source = WallpaperSource::Svg("/local/color.svg".into());
        reopened.save_wallpaper(&settings).unwrap();
        assert_eq!(Store::open(Some(p.clone())).wallpaper().unwrap(), settings);
        expected[WALLPAPER_KEY]["animation"] = json!("svg");
        expected[WALLPAPER_KEY]["svg_path"] = json!("/local/color.svg");
        let saved: Value = serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
        assert_eq!(saved, expected);
        fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    #[test]
    fn wallpaper_preferences_report_invalid_active_values_without_replacing_document() {
        let mut store = Store::open(None);
        let saved = json!({"version":1,"globals":{},"instances":{},
            "dot_matrix_background":{"version":1,"animation":"svg","svg_path":"relative.svg"}});
        store.document = saved.clone();
        assert!(store.wallpaper().is_err());
        assert_eq!(store.document, saved);
        store.blocked = true;
        store.error = Some("source read failed".into());
        assert_eq!(store.wallpaper().unwrap_err(), "source read failed");
        assert_eq!(store.document, saved);
        for invalid in [json!({"version": 2, "animation": "svg"}), json!({"version": 1, "animation": "future"}),
            json!({"version": 1, "animation": "svg"}),
            json!({"version": 1, "animation": "dawn-procedural", "dawn_seed": u64::from(u32::MAX) + 1})] {
            assert!(parse_wallpaper(&invalid).is_err());
        }
    }
    #[test]
    fn missing_optics_toggles_stay_sparse_and_startup_is_read_only() {
        let p = path();
        assert_eq!(Store::open(Some(p.clone())).load(), Some(SettingsSnapshot::default()));
        assert!(!p.exists());

        let bytes = br#"{"version":1,"globals":{},"instances":{}}"#;
        fs::write(&p, bytes).unwrap();
        let mut store = Store::open(Some(p.clone()));
        let mut snapshot = store.load().unwrap();
        assert_eq!(snapshot, SettingsSnapshot::default());
        assert_eq!(fs::read(&p).unwrap().as_slice(), bytes);

        snapshot.globals.push(PanelEdit::scalar(Control::Exposure, 1.0));
        store.save(&snapshot).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
        assert_eq!(saved, json!({"version":1,"globals":{"exposure":1.0},"instances":{}}));
        fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    #[test]
    fn explicit_optics_toggles_roundtrip_independently_and_preserve_opaque_json() {
        let p = path();
        let bytes = br#"{"version":1,"globals":{"glass_reflections":0,"ui_lights":1,"future":[3]},
            "instances":{"3000":{"future":7},"99999":{"ui_lights":"opaque"}},"future":{"keep":true}}"#;
        fs::write(&p, bytes).unwrap();
        let toggles = |lights, reflections| SettingsSnapshot {
            globals: vec![PanelEdit::scalar(Control::GlassReflections, reflections), PanelEdit::scalar(Control::UiLights, lights)],
            instances: vec![],
        };
        let mut store = Store::open(Some(p.clone()));
        assert_eq!(store.load(), Some(toggles(1.0, 0.0)));
        assert_eq!(fs::read(&p).unwrap().as_slice(), bytes);

        let mut expected: Value = serde_json::from_slice(bytes).unwrap();
        for (lights, reflections) in [(0.0, 1.0), (1.0, 0.0)] {
            let snapshot = toggles(lights, reflections);
            store.save(&snapshot).unwrap();
            expected["globals"]["ui_lights"] = json!(lights);
            expected["globals"]["glass_reflections"] = json!(reflections);
            let saved: Value = serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
            assert_eq!(saved, expected);
            assert_eq!(Store::open(Some(p.clone())).load(), Some(snapshot));
        }
        fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    #[test]
    fn optics_options_reject_instance_preferences() {
        let p = path();
        let mut store = Store::open(Some(p.clone()));
        for (control, key, value) in [(Control::UiLights, "ui_lights", 1.0),
            (Control::GlassReflections, "glass_reflections", 1.0)] {
            let mut doc = json!({"version":1,"globals":{},"instances":{"3001":{}}});
            doc["instances"]["3001"][key] = json!(value);
            assert_eq!(parse_document(&doc).unwrap(), SettingsSnapshot::default());
            let snapshot = SettingsSnapshot {
                globals: vec![],
                instances: vec![(3001, vec![PanelEdit::scalar(control, value)])],
            };
            assert!(store.save(&snapshot).is_err());
        }
        assert!(!p.exists());
        fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    #[test]
    fn retired_post_selector_stays_opaque_and_cannot_select_an_allocation_recipe() {
        use pion_raytrace_lab::renderer::RenderOptions;
        let p = path();
        let original = json!({"version":1,"globals":{"frost_sampling":4,"reflection_quality":"Full","screen_glass":false,"future":[3]},
            "instances":{"3001":{"frost_sampling":0,"future":7},"99999":{"frost_sampling":"opaque"}}});
        fs::write(&p, serde_json::to_vec(&original).unwrap()).unwrap();
        let mut store = Store::open(Some(p.clone()));
        let legacy = store.load().unwrap();
        assert_eq!(legacy, SettingsSnapshot::default());
        let launch = RenderOptions { render_scale: 0.75, ui_lights: false, glass_reflections: true };
        assert_eq!(launch.with_saved_render_options(&legacy).unwrap(), launch);
        let explicit_zero = SettingsSnapshot { globals: vec![PanelEdit::scalar(Control::GlassReflections, 0.0)], instances: vec![] };
        store.save(&explicit_zero).unwrap();
        assert!(!launch.with_saved_render_options(&store.load().unwrap()).unwrap().glass_reflections);
        let mut expected = original.clone();
        expected["globals"]["glass_reflections"] = json!(0.0);
        assert_eq!(serde_json::from_slice::<Value>(&fs::read(&p).unwrap()).unwrap(), expected);
        assert_eq!(Store::open(Some(p.clone())).load(), Some(explicit_zero));
        // A global Defaults snapshot removes authored switches while retaining opaque data.
        store.save(&SettingsSnapshot::default()).unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&fs::read(&p).unwrap()).unwrap(), original);
        assert_eq!(Store::open(Some(p.clone())).load(), Some(legacy));
        fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    #[test]
    fn retired_frost_sampling_values_remain_opaque() {
        let p = path();
        for raw in ["0", "4", "4.00000001", "3.99999999", "3.00000001", "2.00000001", "1e-50", "-1e-50", "5", "true", "null", r#""4""#, r#"{"future":[0,4]}"#, "[0,4]"] {
            let content = format!(r#"{{"version":1,"globals":{{"frost_sampling":{raw}}},"instances":{{}}}}"#);
            fs::write(&p, &content).unwrap();
            let mut store = Store::open(Some(p.clone()));
            assert!(store.error().is_none(), "{raw}");
            assert_eq!(store.load(), Some(SettingsSnapshot::default()));
            store.save(&SettingsSnapshot::default()).unwrap();
            assert_eq!(serde_json::from_slice::<Value>(&fs::read(&p).unwrap()).unwrap(), serde_json::from_str::<Value>(&content).unwrap());
        }
        fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    #[test]
    fn active_display_preferences_still_validate() {
        let nan = json!(f64::NAN);
        assert_eq!(nan, Value::Null); // NaN has no JSON number representation.
        for key in ["anti_alias", "ui_lights", "glass_reflections"] {
            for invalid in [json!(0.5), json!(true), nan.clone()] {
                let mut doc = json!({"version":1,"globals":{},"instances":{}});
                doc["globals"][key] = invalid;
                assert_eq!(parse_document(&doc).unwrap(), SettingsSnapshot::default());
            }
        }
        for (key, control) in [("ui_lights", Control::UiLights), ("glass_reflections", Control::GlassReflections)] {
            let mut doc = json!({"version":1,"globals":{},"instances":{}});
            for raw in ["1.00000001", "1e-50", "-1e-50"] {
                doc["globals"][key] = serde_json::from_str(raw).unwrap();
                assert_eq!(parse_document(&doc).unwrap(), SettingsSnapshot::default(), "{raw}");
            }
            for (valid, expected) in [(json!(0), 0.0), (json!(1.0), 1.0)] {
                doc["globals"][key] = valid;
                assert_eq!(parse_document(&doc).unwrap().globals, vec![PanelEdit::scalar(control, expected)]);
            }
        }
        let wrong_target = json!({"version":1,"globals":{},"instances":{"3001":{"aa_strength":0.5}}});
        assert_eq!(parse_document(&wrong_target).unwrap(), SettingsSnapshot::default());
    }
    #[test]
    fn removed_lamp_ids_stay_opaque_when_the_single_marker_is_edited() {
        let p = path();
        let mut doc = json!({"version":1,"globals":{},"instances":{"100":{"ui_brightness":1.25}}});
        for id in ["300","301","302","303","9001"] {
            doc["instances"][id] = json!({"ui_brightness":"opaque", "trace_grid":8, "extra":[1,2]});
        }
        let bytes = serde_json::to_vec(&doc).unwrap(); fs::write(&p, &bytes).unwrap();
        let mut store = Store::open(Some(p.clone())); let mut snap = store.load().unwrap();
        assert_eq!(snap.instances, vec![(100,vec![PanelEdit::scalar(Control::UiBrightness,1.25)])]);
        assert_eq!(fs::read(&p).unwrap(), bytes);
        snap.instances[0].1[0] = PanelEdit::scalar(Control::UiBrightness,1.5);
        store.save(&snap).unwrap(); store.finish().unwrap();
        let saved:Value = serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
        for id in ["300","301","302","303","9001"] { assert_eq!(saved["instances"][id], doc["instances"][id]); }
        assert_eq!(Store::open(Some(p.clone())).load().unwrap(), snap);
        fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }
    #[test]
    fn retired_scene_and_experiment_keys_remain_opaque_on_f12_save() {
        let p=path();
        let mut original=json!({"version":1,"globals":{"diffuse_range_ramp":{"legacy":true},"source_diffuse_ramp":{"invalid":"preserve"},"source_diffuse_range":"preserve"},"instances":{"100":{"source_diffuse_range":{"preserve":true}}}});
        for &key in RETIRED_SCENE_KEYS { original["globals"][key] = json!({"raw":"preserve"}); }
        let bytes=serde_json::to_vec(&original).unwrap(); fs::write(&p,&bytes).unwrap();
        let mut store=Store::open(Some(p.clone()));
        let mut snapshot=store.load().unwrap();
        assert!(snapshot.globals.is_empty() && snapshot.instances.is_empty());
        assert_eq!(fs::read(&p).unwrap(),bytes);
        let exposure = PanelEdit::scalar(Control::Exposure, 1.);
        snapshot.globals.push(exposure);
        // A stale typed edit can still arrive while the renderer recognizes its key.
        if let Some(control) = Control::from_key("curve_brightness") {
            snapshot.globals.push(PanelEdit::scalar(control, 2.));
        }
        snapshot.instances.push((3000, Vec::new())); // A cleared override has no persisted entry.
        store.save(&snapshot).unwrap(); store.finish().unwrap();
        let saved:Value=serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
        original["globals"]["exposure"] = json!(1.);
        assert_eq!(saved, original);
        let reopened = Store::open(Some(p.clone())).load().unwrap();
        assert_eq!(reopened, SettingsSnapshot { globals: vec![exposure], instances: vec![] });
        assert_eq!(store.load(), Some(reopened));
        fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }
    #[test]
    fn retired_transport_stays_opaque_across_confirmed_save() {
        let p = path();
        let mut original = json!({"version":1,"globals":{
            "anti_alias":0,"aa_radius":1.5,"sharpen":3.0,"reflection_strength":0.8,"future_global":{"denoise":7}},
            "instances":{
                "3002":{"reflection_roughness":0.2,"future_instance":{"aa_samples":8}},
                "100":{"aa_samples":16},"101":{"denoise":false,"future_field":true},
                "99999":{"aa_samples":16,"anti_alias":"opaque"},"03002":{},"future":["opaque"]},
            "aa_samples":8,"future_root":{"denoise":true}});
        for (i, &key) in RETIRED_TRANSPORT_KEYS.iter().enumerate() {
            assert_eq!(Control::from_key(key), None);
            original["globals"][key] = if i % 2 == 0 { json!({"malformed":true}) } else { json!(null) };
            original["instances"]["3002"][key] = json!(["malformed"]);
        }
        let bytes = serde_json::to_vec(&original).unwrap(); fs::write(&p,&bytes).unwrap();
        let mut store = Store::open(Some(p.clone()));
        let snapshot = store.load().unwrap();
        assert_eq!(snapshot.globals.len(), 4);
        assert!(snapshot.globals.contains(&PanelEdit::scalar(Control::AntiAlias,0.0)));
        assert!(snapshot.globals.contains(&PanelEdit::scalar(Control::AaRadius,1.5)));
        assert!(snapshot.globals.contains(&PanelEdit::scalar(Control::Sharpen,3.0)));
        assert!(snapshot.globals.contains(&PanelEdit::scalar(Control::ReflectionStrength,0.8)));
        assert_eq!(snapshot.instances, vec![(3002,vec![PanelEdit::scalar(Control::ReflectionRoughness,0.2)])]);
        assert_eq!(fs::read(&p).unwrap(),bytes);
        let mut invalid = snapshot.clone();
        invalid.globals.push(PanelEdit::scalar(Control::AaThreshold,f32::NAN));
        assert!(store.save(&invalid).is_err());
        assert_eq!(fs::read(&p).unwrap(),bytes);
        assert_eq!(store.load().unwrap(),snapshot);

        store.save(&snapshot).unwrap(); store.finish().unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
        for &key in RETIRED_TRANSPORT_KEYS {
            assert_eq!(saved["globals"][key], original["globals"][key]);
            assert_eq!(saved["instances"]["3002"][key], original["instances"]["3002"][key]);
        }
        assert_eq!(saved["instances"]["100"], original["instances"]["100"]);
        assert_eq!(saved["instances"]["101"], original["instances"]["101"]);
        for key in ["99999","03002","future"] { assert_eq!(saved["instances"][key],original["instances"][key]); }
        for key in ["aa_samples","future_root"] { assert_eq!(saved[key],original[key]); }
        assert_eq!(saved["globals"]["future_global"],original["globals"]["future_global"]);
        assert_eq!(saved["instances"]["3002"]["future_instance"],original["instances"]["3002"]["future_instance"]);
        assert_eq!(Store::open(Some(p.clone())).load().unwrap(),snapshot);
        fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }
    #[test]
    fn bad_reads_conflicts_and_existing_locks_preserve_source() {
        let p=path();fs::write(&p,b"{broken").unwrap();let mut bad=Store::open(Some(p.clone()));
        assert!(bad.load().is_none());assert!(bad.error().is_some());assert!(bad.save(&SettingsSnapshot::default()).is_err());assert_eq!(fs::read(&p).unwrap(),b"{broken");
        fs::write(&p,br#"{"version":1,"globals":{},"instances":{}}"#).unwrap();let mut s=Store::open(Some(p.clone()));
        let lock=p.parent().unwrap().join(".settings.json.lock");fs::write(&lock,b"other-owner").unwrap();
        assert!(s.save(&SettingsSnapshot::default()).is_err());assert_eq!(fs::read(&lock).unwrap(),b"other-owner");fs::remove_file(&lock).unwrap();
        fs::write(&p,br#"{"version":1,"globals":{"ui_brightness":2},"instances":{}}"#).unwrap();let external=fs::read(&p).unwrap();
        s.save(&SettingsSnapshot::default()).unwrap();assert_ne!(fs::read(&p).unwrap(),external);assert!(!lock.exists());s.finish().unwrap();
        fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }
    #[test]
    fn large_opaque_json_survives_explicit_preference_save() {
        let p = path();
        let mut original = json!({"version":1,"globals":{},"instances":{},"future":""});
        original["future"] = json!("x".repeat(1024 * 1024 + 1));
        let bytes = serde_json::to_vec(&original).unwrap();
        fs::write(&p, &bytes).unwrap();

        let mut store = Store::open(Some(p.clone()));
        let loaded = store.load().unwrap();
        let mut candidate = loaded.clone();
        candidate.globals.push(PanelEdit::scalar(Control::UiBrightness, 1.0));
        store.save(&candidate).unwrap();
        assert_eq!(store.load().unwrap(), candidate);
        assert_eq!(store.document["future"], original["future"]);
        let entries = fs::read_dir(p.parent().unwrap()).unwrap()
            .map(|entry| entry.unwrap().path()).collect::<Vec<_>>();
        assert_eq!(entries, vec![p.clone()]);
        assert_eq!(Store::open(Some(p.clone())).load().unwrap(), candidate);
        fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }
    #[test]
    fn sidebar_layout_unchanged_skips_reload_and_publication() {
        let p = path();
        let mut store = Store::open(Some(p.clone()));
        store.save_sidebar_layout(&Default::default()).unwrap();
        assert!(!p.exists());
        let layout = serde_json::from_value(json!({"closed_projects":["/project"]})).unwrap();
        store.save_sidebar_layout(&layout).unwrap();
        let source = store.source.clone();
        // A reload would see this invalid file, and a publication would replace it.
        fs::write(&p, b"broken").unwrap();
        store.save_sidebar_layout(&layout).unwrap();
        assert_eq!(store.source, source);
        assert_eq!(fs::read(&p).unwrap(), b"broken");
        assert!(store.save_sidebar_layout(&Default::default()).is_err());
        fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    #[test]
    fn sidebar_layout_roundtrips_alongside_existing_topbar_preferences() {
        let p = path();
        let mut store = Store::open(Some(p.clone()));
        let layout = json!({"projects":{"/b":0,"/a":1},"branches":{"/a":{"/linked":0,"/a":1}},
            "closed_projects":["/b"],"closed_branches":["/a"],"tools_closed":true,"favorites_closed":true});
        store.save_sidebar_layout(&serde_json::from_value(layout.clone()).unwrap()).unwrap();
        let order = CommittedOrder::parse(&["memory", "status", "chat"]).unwrap();
        store.save_topbar_order(order).unwrap();
        let reopened = Store::open(Some(p.clone()));
        assert_eq!(json!(reopened.sidebar_layout()), layout);
        assert_eq!(reopened.topbar_order(), Some(order));
        fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    #[test]
    fn topbar_drop_is_sparse_and_restore_is_read_only() {
        let p = path();
        let mut store = Store::open(Some(p.clone()));
        assert_eq!(store.topbar_order(), None);
        assert!(!p.exists());
        let order = CommittedOrder::parse(&["memory", "status", "chat"]).unwrap();
        store.save_topbar_order(order).unwrap();
        let bytes = fs::read(&p).unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), json!({
            "version":1,"globals":{},"instances":{},
            "topbar_tab_order":{"version":1,"ids":["memory","status","chat"]}
        }));
        let reopened = Store::open(Some(p.clone()));
        assert_eq!(reopened.topbar_order(), Some(order));
        assert_eq!(reopened.load(), Some(SettingsSnapshot::default()));
        assert_eq!(fs::read(&p).unwrap(), bytes);
        assert_eq!(fs::read_dir(p.parent().unwrap()).unwrap().count(), 1);
        fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    #[test]
    fn topbar_drop_uses_verified_appearance_and_preserves_opaque_values() {
        let p = path();
        let mut expected = json!({"version":1,
            "globals":{"ui_brightness":1.25,"aa_samples":{"retired":true},"future_global":[3]},
            "instances":{"3002":{"opacity":0.5,"trace_grid":"retired"},"9001":{"future":null}},
            "topbar_tab_order":{"version":1,"ids":["chat","memory","status"],"future":{"keep":42}},
            "future_root":[1,2]});
        fs::write(&p, serde_json::to_vec(&expected).unwrap()).unwrap();
        let mut store = Store::open(Some(p.clone()));
        let verified = store.load().unwrap();
        let mut live = verified.clone();
        live.globals[0] = PanelEdit::scalar(Control::UiBrightness, 2.0);
        let order = CommittedOrder::parse(&["status", "chat", "memory"]).unwrap();
        store.save_topbar_order(order).unwrap();
        expected[TOPBAR_ORDER_KEY]["ids"] = json!(order.keys());
        assert_eq!(serde_json::from_slice::<Value>(&fs::read(&p).unwrap()).unwrap(), expected);
        assert_eq!(Store::open(Some(p.clone())).load(), Some(verified));

        // A later confirmed F12 save uses its own snapshot and keeps the order intact.
        store.save(&live).unwrap();
        let reopened = Store::open(Some(p.clone()));
        assert_eq!(reopened.load(), Some(live));
        assert_eq!(reopened.document[TOPBAR_ORDER_KEY], expected[TOPBAR_ORDER_KEY]);
        fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    #[test]
    fn malformed_optional_topbar_order_stays_opaque_to_appearance_saves() {
        let p = path();
        for layout in [
            json!(null), json!(["chat", "memory", "status"]),
            json!({"version":2,"ids":["chat","memory","status"]}),
            json!({"version":1,"ids":["chat","chat","status"]}),
            json!({"version":1,"ids":["chat","memory"]}),
            json!({"version":1,"ids":["chat","memory",3]}),
            json!({"version":1,"ids":["chat","memory","状态"]}),
        ] {
            let original = json!({"version":1,"globals":{"ui_brightness":1.25},"instances":{},"topbar_tab_order":layout});
            let bytes = serde_json::to_vec(&original).unwrap();
            fs::write(&p, &bytes).unwrap();
            let mut store = Store::open(Some(p.clone()));
            assert_eq!(store.topbar_order(), None);
            assert!(store.error().is_none());
            let order = CommittedOrder::parse(&["status", "memory", "chat"]).unwrap();
            assert!(store.save_topbar_order(order).is_err());
            let mut appearance = store.load().unwrap();
            assert_eq!(appearance.globals, vec![PanelEdit::scalar(Control::UiBrightness, 1.25)]);
            assert_eq!(fs::read(&p).unwrap(), bytes);
            appearance.globals[0].value = 2.0;
            store.save(&appearance).unwrap();
            let saved: Value = serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
            assert_eq!(saved[TOPBAR_ORDER_KEY], layout);
        }
        fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    #[test]
    fn failed_topbar_drop_leaves_other_writers_and_later_appearance_saves_alone() {
        let p = path();
        let mut store = Store::open(Some(p.clone()));
        let order = CommittedOrder::parse(&["status", "memory", "chat"]).unwrap();
        let old_order = CommittedOrder::parse(&["chat", "status", "memory"]).unwrap();
        store.save_topbar_order(old_order).unwrap();
        let original = fs::read(&p).unwrap();
        let lock = p.parent().unwrap().join(".settings.json.lock");
        fs::write(&lock, b"other-owner").unwrap();
        assert!(store.save_topbar_order(order).unwrap_err().contains("lock"));
        assert_eq!(fs::read(&lock).unwrap(), b"other-owner");
        assert_eq!(fs::read(&p).unwrap(), original);
        assert_eq!(store.topbar_order(), Some(old_order));
        fs::remove_file(&lock).unwrap();
        let mut appearance = store.load().unwrap();
        appearance.globals.push(PanelEdit::scalar(Control::UiBrightness, 2.0));
        store.save(&appearance).unwrap();
        assert_eq!(Store::open(Some(p.clone())).topbar_order(), Some(old_order));

        let mut competing = Store::open(Some(p.clone()));
        let competing_order = CommittedOrder::parse(&["memory", "chat", "status"]).unwrap();
        competing.save_topbar_order(competing_order).unwrap();
        store.save_topbar_order(order).unwrap();
        assert_eq!(store.topbar_order(), Some(order));
        assert_eq!(fs::read_dir(p.parent().unwrap()).unwrap().count(), 1);
        assert_eq!(Store::open(Some(p.clone())).topbar_order(), Some(order));
        fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    #[test]
    fn dock_save_is_sparse_confirmed_and_preserves_extensions() {
        use crate::{topbar::TabId::{Chat, Memory}, workspace_dock::Edge};
        let p = path();
        let mut store = Store::open(Some(p.clone()));
        let default = store.dock_layout().unwrap_or_default();
        assert!(store.dock_layout().is_none());
        store.save_dock_layout(&default).unwrap();
        assert!(!p.exists());

        let area = [1000., 640.];
        let split = default.preview(Memory, Chat, Edge::Right, area).unwrap();
        store.save_dock_layout(&split).unwrap();
        assert_eq!(Store::open(Some(p.clone())).dock_layout(), Some(split.clone()));
        let mut doc = store.document.clone();
        doc["future"] = json!([1, 2]);
        doc["globals"]["ui_brightness"] = json!(1.25);
        doc[TOPBAR_ORDER_KEY] = json!({"version":1,"ids":["status","memory","chat"]});
        doc[DOCK_LAYOUT_KEY]["future_layout"] = json!({"tag":3});
        doc[DOCK_LAYOUT_KEY]["root"]["first"]["future_node"] = json!("keep");
        let bytes = serde_json::to_vec(&doc).unwrap();
        fs::write(&p, &bytes).unwrap();
        let mut store = Store::open(Some(p.clone()));
        store.save_dock_layout(&split).unwrap();
        assert_eq!(fs::read(&p).unwrap(), bytes);

        let next = split.resized(split.dividers()[0].path, 0.6, area).unwrap();
        let lock = p.parent().unwrap().join(".settings.json.lock");
        fs::write(&lock, b"another writer").unwrap();
        assert!(store.save_dock_layout(&next).is_err());
        assert_eq!(store.dock_layout(), Some(split));
        assert_eq!(fs::read(&p).unwrap(), bytes);
        fs::remove_file(lock).unwrap();
        store.save_dock_layout(&next).unwrap();
        let reopened = Store::open(Some(p.clone()));
        assert_eq!(reopened.dock_layout(), Some(next));
        doc[DOCK_LAYOUT_KEY]["root"]["ratio"] = json!(0.6_f32);
        assert_eq!(reopened.document, doc);
        fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    #[test]
    fn malformed_or_unsupported_dock_stays_opaque() {
        let p = path();
        let group = |ids: &[&str], active| json!({"type":"group","tabs":ids,"active":active});
        let split = |ratio: Value, first: Value, second: Value| {
            json!({"type":"split","axis":"x","ratio":ratio,"first":first,"second":second})
        };
        let chat = group(&["chat"], "chat");
        let others = group(&["memory", "status"], "memory");
        let mut too_deep = others.clone();
        for _ in 0..20 { too_deep = split(json!(0.5), too_deep, chat.clone()); }
        let wrong_version = json!({"version":2,"root":DockLayout::default().to_json(None)["root"]});
        let invalid = [
            json!(null), wrong_version,
            json!({"version":1,"root":group(&["chat", "memory", "unknown"], "chat")}),
            json!({"version":1,"root":group(&["chat", "memory"], "chat")}),
            json!({"version":1,"root":group(&["chat", "memory", "status", "status"], "chat")}),
            json!({"version":1,"root":split(json!(0.5), chat.clone(), group(&["chat", "status"], "status"))}),
            json!({"version":1,"root":split(json!(0.5), group(&["chat"], "memory"), others.clone())}),
            json!({"version":1,"root":split(json!(1.0), chat.clone(), others.clone())}),
            json!({"version":1,"root":split(json!("0.5"), chat, others)}),
            json!({"version":1,"root":too_deep}),
        ];
        for layout in invalid {
            let mut doc = json!({"version":1,"globals":{},"instances":{}});
            doc[DOCK_LAYOUT_KEY] = layout.clone();
            let bytes = serde_json::to_vec(&doc).unwrap();
            fs::write(&p, &bytes).unwrap();
            let mut store = Store::open(Some(p.clone()));
            assert!(store.error().is_none());
            assert!(store.dock_layout().is_none());
            assert!(store.save_dock_layout(&DockLayout::default()).is_err());
            assert_eq!(fs::read(&p).unwrap(), bytes);
            store.save(&SettingsSnapshot::default()).unwrap();
            assert_eq!(store.document[DOCK_LAYOUT_KEY], layout);
        }
        fs::write(&p, b"{broken").unwrap();
        let mut store = Store::open(Some(p.clone()));
        assert!(store.dock_layout().is_none());
        assert!(store.save_dock_layout(&DockLayout::default()).is_err());
        assert_eq!(fs::read(&p).unwrap(), b"{broken");
        fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    #[test]
    fn initial_publish_preserves_existing_destination() {
        let p=path(); let temp=p.with_extension("tmp");
        fs::write(&temp,b"new").unwrap(); fs::write(&p,b"other").unwrap();
        assert!(publish_new(&temp,&p).is_err()); assert_eq!(fs::read(&p).unwrap(),b"other");
        assert_eq!(fs::read(&temp).unwrap(),b"new");
        fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }
    #[test]
    fn absent_configuration_does_not_choose_a_user_profile() {
        let mut s=Store::open(None);assert!(s.path.is_none());assert!(s.save(&SettingsSnapshot::default()).is_err());
        s.save_topbar_order(CommittedOrder::parse(&["status", "chat", "memory"]).unwrap()).unwrap();
        assert_eq!(s.topbar_order(), None);
        s.finish().unwrap();
    }
}
