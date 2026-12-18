//! Local, sparse appearance and layout preferences. All I/O belongs to the window's store owner.
use std::{collections::BTreeSet, fs::{self, File, OpenOptions}, io::{self, Read, Write}, os::unix::{fs::{MetadataExt,OpenOptionsExt}, io::IntoRawFd}, path::{Path, PathBuf}};
use pion_raytrace_lab::{appearance::{persistent_controls, supported, SettingsSnapshot, UI_TARGETS}, panel::{Control, PanelEdit}};
use serde_json::{Map, Value, json};
use crate::composer_view::RunStyle;
use crate::dot_background::ui::{FontChoice, FontTarget};
use crate::{dot_background::{DEFAULT_DAWN_SEED, Landscape, WallpaperSettings, WallpaperSource}, topbar::CommittedOrder, workspace_dock::DockLayout};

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
    pub(crate) fn run_style(&self) -> RunStyle {
        match self.document["run_indicator"].as_str() {
            Some("pixels") => RunStyle::Pixels,
            _ => RunStyle::Text,
        }
    }
    pub(crate) fn save_run_style(&mut self, style: RunStyle) -> Result<(), String> {
        let value = match style { RunStyle::Text => "text", RunStyle::Pixels => "pixels" };
        self.save_editor_setting("run_indicator", json!(value))
    }
    pub(crate) fn shortcuts(&self) -> pion_native_dev::shortcuts::Bindings {
        serde_json::from_value(self.document["shortcuts"].clone()).unwrap_or_default()
    }
    pub(crate) fn save_shortcuts(&mut self, keys: &pion_native_dev::shortcuts::Bindings) -> Result<(), String> {
        self.save_editor_setting("shortcuts", json!(keys))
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
            WallpaperSource::Landscape(scene) => scene.key(),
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

    pub(crate) fn file_places(&self) -> Result<super::file_picker::Places, String> {
        self.document.get("file_sidebar").map(|value| serde_json::from_value(value.clone()))
            .transpose().map(Option::unwrap_or_default).map_err(|e| e.to_string())
    }

    pub(crate) fn edit_file_places(&mut self, edit: super::file_picker::PlaceEdit) -> Result<super::file_picker::Places, String> {
        self.require_writable()?;
        let mut places = self.file_places()?;
        places.apply(edit);
        let mut doc = self.document.clone();
        doc["file_sidebar"] = serde_json::to_value(&places).map_err(|e| e.to_string())?;
        self.save_document(doc)?;
        Ok(places)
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
            key => WallpaperSource::Landscape(Landscape::ALL.into_iter().find(|scene| scene.key() == key)
                .ok_or("unknown wallpaper mode")?),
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
mod tests;
