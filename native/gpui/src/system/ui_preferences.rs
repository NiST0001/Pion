//! Local, sparse appearance and layout preferences. All I/O belongs to the window's store owner.
use std::{collections::BTreeSet, fs::{self, File, OpenOptions}, io::{self, Read, Write}, os::unix::{fs::{MetadataExt,OpenOptionsExt}, io::{IntoRawFd, RawFd}}, path::{Path, PathBuf}};
use pion_raytrace_lab::{appearance::{persistent_controls, supported, SettingsSnapshot, UI_TARGETS}, panel::{Control, PanelEdit}};
use pion_ui::{RampInterpolation, RampStop, ScalarRamp};
use serde_json::{Map, Value, json};
use crate::{topbar::CommittedOrder, workspace_dock::DockLayout};

const MAX_PREFERENCES_BYTES: usize = 1024 * 1024;
const TOPBAR_ORDER_KEY: &str = "topbar_tab_order";
const DOCK_LAYOUT_KEY: &str = "workspace_dock_layout";
const PROFILE_DOCK_LAYOUT_KEY: &str = "profile_workspace_dock_layout";
const DOT_BACKGROUND_KEY: &str = "dot_matrix_background";

// Exact v1 transport keys owned by this store. Other extensions remain opaque.
const RETIRED_TRANSPORT_KEYS: &[&str] = &[
    "aa_samples", "glass_samples", "sample_footprint", "trace_grid", "firefly_suppression",
    "denoise", "roulette", "roulette_start", "roulette_variance",
    "adaptive", "adaptive_threshold", "adaptive_absolute", "adaptive_min_samples",
    "realtime", "realtime_paths", "live_budget", "target_samples", "resample",
    "hybrid_reflection",
];

#[derive(Clone, Debug, PartialEq, Eq)]
struct Stamp { dev: u64, ino: u64, len: u64, mtime: i64, mtime_ns: i64, ctime: i64, ctime_ns: i64 }
impl Stamp {
    fn of(m: &fs::Metadata) -> Self { Self { dev: m.dev(), ino: m.ino(), len: m.len(), mtime: m.mtime(), mtime_ns: m.mtime_nsec(), ctime: m.ctime(), ctime_ns: m.ctime_nsec() } }
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct Source { bytes: Vec<u8>, stamp: Stamp }

// The descriptor number is only evidence of an attempted close; the OS may have reused it.
struct CloseAttempt { _fd: RawFd, _error: String, _owner: &'static str }

pub struct Store {
    path: Option<PathBuf>, source: Option<Source>, document: Value,
    snapshot: Option<SettingsSnapshot>, error: Option<String>, blocked: bool,
    unknown: Vec<CloseAttempt>,
    held_locks: Vec<File>,
}
impl Store {
    pub fn open(path: Option<PathBuf>) -> Self {
        let mut store = Self { path, source: None, document: json!({"version":1,"globals":{},"instances":{}}), snapshot: None, error: None, blocked: false, unknown: Vec::new(), held_locks: Vec::new() };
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
    pub(crate) fn dot_background(&self) -> Result<crate::dot_background::DotSettings, String> {
        if self.blocked { return Err(self.error.clone().unwrap_or_else(|| "UI preferences store is blocked".into())); }
        let Some(value) = self.document.get(DOT_BACKGROUND_KEY) else {
            return Ok(crate::dot_background::DotSettings::default());
        };
        parse_dot_background(value)
    }
    pub(crate) fn save_dot_background(&mut self, settings: &crate::dot_background::DotSettings) -> Result<(), String> {
        settings.validate()?;
        if self.disabled() { return Ok(()); }
        self.require_writable()?;
        let previous = self.document.get(DOT_BACKGROUND_KEY);
        if let Some(value) = previous {
            let saved = parse_dot_background(value)?;
            if saved == *settings { return Ok(()); }
        }
        let mut value = previous.and_then(Value::as_object).cloned().unwrap_or_default();
        value.insert("version".into(), json!(1));
        value.insert("text".into(), json!(settings.text));
        value.insert("svg_path".into(), json!(settings.svg_path.as_ref().and_then(|p| p.to_str())));
        value.insert("animation".into(), json!(settings.animation));
        value.insert("brightness".into(), json!(settings.brightness));
        value.insert("bloom".into(), json!(settings.bloom));
        value.insert("gradient_direction".into(), json!(settings.gradient_direction));
        value.insert("gradient_animated".into(), json!(settings.gradient_animated));
        let mut document = self.document.clone();
        document[DOT_BACKGROUND_KEY] = Value::Object(value);
        self.save_document(document)
    }
    pub fn finish(&mut self) -> Result<(), String> { if self.unknown.is_empty() { Ok(()) } else { Err("UI preferences close outcome unknown".into()) } }
    fn close(&mut self, file: File, owner: &'static str) -> Result<(), String> {
        let fd = file.into_raw_fd();
        if unsafe { libc::close(fd) } == 0 { Ok(()) } else { let e = io::Error::last_os_error().to_string(); self.unknown.push(CloseAttempt { _fd: fd, _error: e.clone(), _owner: owner }); Err(format!("close outcome unknown: {e}")) }
    }
    fn read_source(&mut self, path: &Path) -> Result<Option<Source>, String> {
        let mut f = match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW|libc::O_NONBLOCK).open(path) { Ok(f) => f, Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None), Err(e) => return Err(e.to_string()) };
        let result = (|| -> Result<Source,String> {
            let metadata=f.metadata().map_err(|e|e.to_string())?;
            if !metadata.is_file() { return Err("preferences source is not a regular file".into()); }
            let before = Stamp::of(&metadata);
            if before.len > MAX_PREFERENCES_BYTES as u64 { return Err("preferences file too large".into()); }
            let mut bytes = Vec::new(); Read::by_ref(&mut f).take(MAX_PREFERENCES_BYTES as u64 + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
            if bytes.len() > MAX_PREFERENCES_BYTES { return Err("preferences file too large".into()); }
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
        // Decode the appearance candidate, including preserved known fields, before publishing.
        parse_document(&doc)?;
        self.save_document(doc)?;
        self.snapshot = Some(snapshot.clone());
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
    fn require_writable(&self) -> Result<(), String> {
        if self.blocked || !self.unknown.is_empty() { return Err("UI preferences store is blocked".into()); }
        if self.disabled() { return Err("UI preferences persistence is disabled".into()); }
        Ok(())
    }
    fn save_document(&mut self, doc: Value) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(&doc).map_err(|e| e.to_string())?;
        if bytes.len() > MAX_PREFERENCES_BYTES { return Err("serialized preferences file too large".into()); }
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
        if !self.unknown.is_empty() { self.held_locks.push(lock); return result.and(Err("close outcome unknown".into())); }
        let lock_close = self.close(lock, "transaction lock");
        if lock_close.is_ok() {
            if fs::symlink_metadata(&lock_path).ok().map(|m| Stamp::of(&m)) == Some(lock_stamp) { let _ = fs::remove_file(&lock_path); }
        }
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
        if closed.is_err() { return closed; }
        let identity = temp_identity?;
        let result = (|| {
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
        if self.unknown.is_empty() && fs::symlink_metadata(temp).ok().map(|m| (m.dev(),m.ino())) == Some(identity) { let _ = fs::remove_file(temp); }
        result
    }
}
fn parse_dot_background(value: &Value) -> Result<crate::dot_background::DotSettings, String> {
    let object = value.as_object().ok_or("invalid dot background preferences")?;
    if object.get("version").and_then(Value::as_u64) != Some(1) {
        return Err("unsupported dot background preferences version".into());
    }
    let text = object.get("text").and_then(Value::as_str).ok_or("invalid dot background text")?.to_owned();
    let svg_path = match object.get("svg_path") {
        None | Some(Value::Null) => None,
        Some(Value::String(path)) => Some(PathBuf::from(path)),
        _ => return Err("invalid dot background SVG path".into()),
    };
    let animation = object.get("animation").and_then(Value::as_str).ok_or("invalid dot background animation")?.to_owned();
    let defaults = crate::dot_background::DotSettings::default();
    let percent_or_angle = |key: &str, default: u16| -> Result<u16, String> {
        match object.get(key) {
            None => Ok(default),
            Some(value) => value.as_u64().and_then(|n| u16::try_from(n).ok())
                .ok_or_else(|| format!("invalid dot background {key}")),
        }
    };
    let settings = crate::dot_background::DotSettings {
        text, svg_path, animation,
        brightness: percent_or_angle("brightness", defaults.brightness)?,
        bloom: percent_or_angle("bloom", defaults.bloom)?,
        gradient_direction: percent_or_angle("gradient_direction", defaults.gradient_direction)?,
        gradient_animated: match object.get("gradient_animated") {
            None => defaults.gradient_animated,
            Some(value) => value.as_bool().ok_or("invalid dot background gradient animation")?,
        },
    };
    settings.validate()?;
    Ok(settings)
}
fn publish_new(temp: &Path, path: &Path) -> Result<(), String> {
    fs::hard_link(temp, path).map_err(|e| format!("preferences initial publish: {e}"))
}
fn number(v: &Value) -> Result<f32,String> { let n = v.as_f64().ok_or("expected number")?; let x = n as f32; if !x.is_finite() { return Err("invalid number".into()); } Ok(x) }
fn uint(v: &Value) -> Result<u32,String> { v.as_u64().and_then(|n| u32::try_from(n).ok()).ok_or_else(|| "expected u32".into()) }
fn scalar_valid(c: Control, x: f32) -> bool {
    use Control::*;
    if !x.is_finite() { return false; }
    let (lo,hi,integer) = match c {
        Paused | AntiAlias | Glass => (0.,1.,true),
        CurveBrightness | UiBrightness | GlassBrightness | ReflectionStrength => (0.,4.,false),
        CurveWidth | ParticleSize => (0.25,4.,false), CurveSaturation | ParticleSaturation => (0.,2.,false),
        ParticleBrightness => (0.,6.,false), MotionSpeed => (0.,3.,false),
        AaStrength | GlassRed | GlassGreen | GlassBlue | UiRed | UiGreen | UiBlue | Opacity | BackgroundBlur => (0.,1.,false),
        AaThreshold => (0.01,0.25,false), AaRadius => (0.5,2.,false), EdgeWidth => (0.004,0.070,false),
        Sharpen => (0.,10.,false), ReflectionRoughness => (0.,0.35,false), Exposure => (-6.,6.,false),
        _ => return false,
    }; (lo..=hi).contains(&x) && (!integer || x.fract() == 0.)
}
fn object(v: &Value) -> Result<&Map<String,Value>,String> { v.as_object().ok_or_else(|| "expected object".into()) }
fn ramp(v: &Value) -> Result<ScalarRamp,String> {
    let o = object(v)?;
    let interpolation = match o.get("interpolation").and_then(Value::as_str) { Some("linear") => RampInterpolation::Linear, Some("smooth") => RampInterpolation::Smooth, Some("constant") => RampInterpolation::Constant, _ => return Err("invalid ramp interpolation".into()) };
    let next = uint(o.get("next_id").ok_or("missing ramp cursor")?)?;
    let stops = o.get("stops").and_then(Value::as_array).ok_or("missing ramp stops")?.iter().map(|v| { let s = object(v)?; Ok(RampStop { id: uint(s.get("id").ok_or("missing stop id")?)?, position: number(s.get("position").ok_or("missing stop position")?)?, value: number(s.get("value").ok_or("missing stop value")?)? }) }).collect::<Result<Vec<_>,String>>()?;
    ScalarRamp::from_parts(&stops,next,interpolation).ok_or_else(|| "invalid ramp".into())
}
fn parse_edits(v: &Value, id: u64) -> Result<Vec<PanelEdit>,String> {
    let mut edits = Vec::new();
    for (key, value) in object(v)? {
        if RETIRED_TRANSPORT_KEYS.contains(&key.as_str()) { continue; }
        let Some(c) = Control::from_key(key) else { continue; };
        if !persistent_controls().contains(&c) || !supported(id,c) { return Err(format!("unsupported preference {key}")); }
        if c.ramp_target().is_some() { edits.push(PanelEdit::ramp(c,ramp(value)?)); }
        else {
            let x = number(value)?;
            if !scalar_valid(c,x) { return Err(format!("invalid preference {key}")); }
            edits.push(PanelEdit::scalar(c,x));
        }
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
    let globals = parse_edits(o.get("globals").ok_or("missing globals")?,0)?;
    let mut instances = Vec::new();
    for (key, value) in object(o.get("instances").ok_or("missing instances")?)? {
        let Some(id) = known_instance_key(key) else { continue; };
        let edits = parse_edits(value,id)?;
        if !edits.is_empty() { instances.push((id,edits)); }
    }
    Ok(SettingsSnapshot { globals, instances })
}
fn ramp_json(r: ScalarRamp, previous: Option<&Value>) -> Value {
    let mut o = previous.and_then(Value::as_object).cloned().unwrap_or_default();
    let old = o.get("stops").and_then(Value::as_array);
    let stops: Vec<Value> = r.stops().iter().map(|s| {
        let mut v = old.and_then(|a| a.iter().find(|v| v.get("id").and_then(Value::as_u64) == Some(s.id as u64))).and_then(Value::as_object).cloned().unwrap_or_default();
        v.insert("id".into(),json!(s.id)); v.insert("position".into(),json!(s.position)); v.insert("value".into(),json!(s.value)); Value::Object(v)
    }).collect();
    o.insert("stops".into(),Value::Array(stops)); o.insert("next_id".into(),json!(r.next_id()));
    o.insert("interpolation".into(),json!(match r.interpolation() { RampInterpolation::Linear => "linear", RampInterpolation::Smooth => "smooth", RampInterpolation::Constant => "constant" })); Value::Object(o)
}
fn write_edits(o: &mut Map<String,Value>, edits: &[PanelEdit], id: u64) -> Result<(),String> {
    let mut seen = BTreeSet::new();
    for e in edits {
        if e.inherit || !supported(id,e.control) || !persistent_controls().contains(&e.control) || !seen.insert(e.control.key()) { return Err("invalid or duplicate preference edit".into()); }
        let value = if e.control.ramp_target().is_some() { ramp_json(e.ramp.ok_or("missing ramp")?,o.get(e.control.key())) } else { if e.ramp.is_some() || !scalar_valid(e.control,e.value) { return Err("invalid scalar edit".into()); } json!(e.value) };
        o.insert(e.control.key().into(),value);
    }
    o.retain(|k,_| !RETIRED_TRANSPORT_KEYS.contains(&k.as_str()) && Control::from_key(k).map_or(true, |c| !persistent_controls().contains(&c) || seen.contains(k.as_str())));
    Ok(())
}
fn update_document(v: &mut Value, snapshot: &SettingsSnapshot) -> Result<(),String> {
    let o = v.as_object_mut().ok_or("invalid preferences document")?;
    write_edits(o.get_mut("globals").and_then(Value::as_object_mut).ok_or("invalid globals")?, &snapshot.globals,0)?;
    let instances = o.get_mut("instances").and_then(Value::as_object_mut).ok_or("invalid instances")?;
    let mut seen = BTreeSet::new();
    for (id,edits) in &snapshot.instances {
        if *id == 0 || !UI_TARGETS.iter().any(|(n,_)| n == id) || !seen.insert(*id) { return Err("invalid instance".into()); }
        let entry = instances.entry(id.to_string()).or_insert_with(|| json!({}));
        write_edits(entry.as_object_mut().ok_or("invalid instance object")?,edits,*id)?;
    }
    for (key,value) in instances.iter_mut() {
        if let Some(id) = known_instance_key(key) {
            if !seen.contains(&id) { write_edits(value.as_object_mut().ok_or("invalid instance object")?, &[], id)?; }
        }
    }
    instances.retain(|key,value| known_instance_key(key).is_none() || value.as_object().map_or(true, |o| !o.is_empty()));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn path() -> PathBuf {
        static NEXT:std::sync::atomic::AtomicU64=std::sync::atomic::AtomicU64::new(0);
        let p=std::env::temp_dir().join(format!("pion-ui-preferences-{}-{}",std::process::id(),NEXT.fetch_add(1,std::sync::atomic::Ordering::Relaxed)));
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(&p).unwrap(); p.join("settings.json")
    }
    #[test]
    fn roundtrip_preserves_ramp_identity_sparse_overrides_and_unknown_fields() {
        let p=path();fs::write(&p,br#"{"version":1,"globals":{},"instances":{},"future":{"keep":7}}"#).unwrap();
        let mut r=ScalarRamp::linear();let removed=r.insert(0.2,0.3).unwrap();r.remove(removed);r.insert(0.7,0.8).unwrap();
        let snapshot=SettingsSnapshot {globals:vec![PanelEdit::scalar(Control::AaStrength,0.5),PanelEdit::ramp(Control::CurveBrightnessRamp,r),PanelEdit::scalar(Control::Sharpen,3.0),PanelEdit::scalar(Control::UiBrightness,1.5)],instances:vec![(3002,vec![PanelEdit::scalar(Control::Opacity,0.7)])]};
        let mut s=Store::open(Some(p.clone()));s.save(&snapshot).unwrap();s.finish().unwrap();
        let loaded=Store::open(Some(p.clone())).load().unwrap();assert_eq!(loaded,snapshot);
        let doc:Value=serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();assert_eq!(doc["future"]["keep"],7);
        assert!(doc["instances"]["3002"].get("reflection_strength").is_none());
        let cleared=SettingsSnapshot {globals:snapshot.globals,instances:vec![]};s.save(&cleared).unwrap();
        assert!(Store::open(Some(p.clone())).load().unwrap().instances.is_empty());
        fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }
    #[test]
    fn old_dot_preferences_default_new_fields_without_startup_writes() {
        let p = path();
        let original = json!({"version":1,"globals":{},"instances":{},"future":{"keep":7},
            "dot_matrix_background":{"version":1,"text":"旧文字 Ω","svg_path":"/local/shape.svg",
                "animation":"ripple","future":{"keep":[1,2]}}});
        let bytes = serde_json::to_vec(&original).unwrap();
        fs::write(&p, &bytes).unwrap();
        let mut store = Store::open(Some(p.clone()));
        let mut settings = store.dot_background().unwrap();
        assert_eq!(settings.text, "旧文字 Ω");
        assert_eq!(settings.svg_path, Some(PathBuf::from("/local/shape.svg")));
        assert_eq!(settings.animation, "ripple");
        assert_eq!((settings.brightness, settings.bloom, settings.gradient_direction, settings.gradient_animated), (220,100,0,true));
        assert_eq!(fs::read(&p).unwrap(), bytes);
        store.save_dot_background(&settings).unwrap();
        assert_eq!(fs::read(&p).unwrap(), bytes);
        settings.gradient_direction = 315;
        settings.gradient_animated = false;
        settings.brightness = 400;
        settings.bloom = 300;
        store.save_dot_background(&settings).unwrap();
        store.finish().unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
        assert_eq!(saved["dot_matrix_background"]["future"], original["dot_matrix_background"]["future"]);
        assert_eq!(saved["future"], original["future"]);
        assert_eq!(Store::open(Some(p.clone())).dot_background().unwrap(), settings);
        fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }
    #[test]
    fn dot_preferences_report_invalid_saved_values_without_replacing_document() {
        let mut store = Store::open(None);
        let saved = json!({"version":1,"globals":{},"instances":{},
            "dot_matrix_background":{"version":1,"text":"Keep","animation":"wave","brightness":401}});
        store.document = saved.clone();
        assert!(store.dot_background().is_err());
        assert_eq!(store.document, saved);
        store.blocked = true;
        store.error = Some("source read failed".into());
        assert_eq!(store.dot_background().unwrap_err(), "source read failed");
        assert_eq!(store.document, saved);
    }
    #[test]
    fn dot_preferences_validate_present_fields_and_default_each_missing_field() {
        let old = json!({"version":1,"text":"Preserve","svg_path":null,"animation":"wave"});
        for (key, valid, invalid) in [
            ("brightness", json!(0), json!(401)),
            ("bloom", json!(300), json!(301)),
            ("gradient_direction", json!(359), json!(360)),
            ("gradient_animated", json!(false), json!(0)),
        ] {
            let mut value = old.clone(); value[key] = valid;
            assert!(parse_dot_background(&value).is_ok());
            value[key] = invalid;
            assert!(parse_dot_background(&value).is_err());
            value[key] = Value::Null;
            assert!(parse_dot_background(&value).is_err());
        }
    }
    #[test]
    fn active_display_preferences_still_validate() {
        for invalid in [json!(0.5), json!(true), json!(null)] {
            assert!(parse_document(&json!({"version":1,"globals":{"anti_alias":invalid},"instances":{}})).is_err());
        }
        let wrong_target = json!({"version":1,"globals":{},"instances":{"3001":{"aa_strength":0.5}}});
        assert!(parse_document(&wrong_target).is_err());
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
    fn retired_experiment_keys_remain_unknown_on_read_and_save() {
        let p=path();
        let original=json!({"version":1,"globals":{"curve_brightness_ramp":ramp_json(ScalarRamp::flat(0.5),None),"diffuse_range_ramp":{"legacy":true},"source_diffuse_ramp":{"invalid":"preserve"},"source_diffuse_range":"preserve"},"instances":{"100":{"source_diffuse_range":{"preserve":true}}}});
        let bytes=serde_json::to_vec(&original).unwrap(); fs::write(&p,&bytes).unwrap();
        let mut store=Store::open(Some(p.clone())); let snapshot=store.load().unwrap();
        assert_eq!(fs::read(&p).unwrap(),bytes);
        store.save(&snapshot).unwrap(); store.finish().unwrap();
        let saved:Value=serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
        for key in ["diffuse_range_ramp", "source_diffuse_ramp", "source_diffuse_range"] {
            assert_eq!(saved["globals"][key],original["globals"][key]);
        }
        assert_eq!(saved["instances"]["100"]["source_diffuse_range"],original["instances"]["100"]["source_diffuse_range"]);
        assert_eq!(Store::open(Some(p.clone())).load().unwrap(),snapshot);
        fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }
    #[test]
    fn old_transport_is_pruned_only_on_confirmed_save_and_only_in_owned_maps() {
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
        invalid.globals.push(PanelEdit::scalar(Control::AaThreshold,0.0));
        assert!(store.save(&invalid).is_err());
        assert_eq!(fs::read(&p).unwrap(),bytes);
        assert_eq!(store.load().unwrap(),snapshot);

        store.save(&snapshot).unwrap(); store.finish().unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
        for &key in RETIRED_TRANSPORT_KEYS {
            assert!(saved["globals"].get(key).is_none());
            assert!(saved["instances"]["3002"].get(key).is_none());
        }
        assert!(saved["instances"].get("100").is_none());
        assert_eq!(saved["instances"]["101"],json!({"future_field":true}));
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
        assert!(s.save(&SettingsSnapshot::default()).is_err());assert_eq!(fs::read(&p).unwrap(),external);assert!(!lock.exists());s.finish().unwrap();
        fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }
    #[test]
    fn oversized_serialized_save_preserves_readable_source() {
        let p = path();
        let mut original = json!({"version":1,"globals":{},"instances":{},"future":""});
        let overhead = serde_json::to_vec_pretty(&original).unwrap().len();
        original["future"] = json!("x".repeat(MAX_PREFERENCES_BYTES - overhead));
        let bytes = serde_json::to_vec(&original).unwrap();
        fs::write(&p, &bytes).unwrap();

        let mut store = Store::open(Some(p.clone()));
        let loaded = store.load().unwrap();
        let mut candidate = loaded.clone();
        candidate.globals.push(PanelEdit::scalar(Control::UiBrightness, 1.0));
        assert_eq!(store.save(&candidate).unwrap_err(), "serialized preferences file too large");
        assert_eq!(store.load().unwrap(), loaded);
        assert_eq!(store.document, original);
        assert_eq!(fs::read(&p).unwrap(), bytes);
        let entries = fs::read_dir(p.parent().unwrap()).unwrap()
            .map(|entry| entry.unwrap().path()).collect::<Vec<_>>();
        assert_eq!(entries, vec![p.clone()]);
        assert_eq!(Store::open(Some(p.clone())).load().unwrap(), loaded);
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
        let newer = fs::read(&p).unwrap();
        assert!(store.save_topbar_order(order).unwrap_err().contains("source changed"));
        assert_eq!(store.topbar_order(), Some(old_order));
        assert_eq!(fs::read(&p).unwrap(), newer);
        assert_eq!(fs::read_dir(p.parent().unwrap()).unwrap().count(), 1);
        assert_eq!(Store::open(Some(p.clone())).topbar_order(), Some(competing_order));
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
