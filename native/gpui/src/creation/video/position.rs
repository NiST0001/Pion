//! A saved playhead seeds a first visit. The window keeps newer local edits, never playback or gestures.
use super::*;
use std::mem::{swap, take};

#[derive(Default)]
pub(super) struct Project {
    revision: Option<u64>,
    last: String,
    sequences: BTreeMap<String, Position>,
}

#[derive(Default)]
struct Position {
    track: String,
    asset: String,
    cursor: i64,
    zoom: i32,
    scale: bool,
    snap: bool,
    desk: layout::Desk,
    timeline: ScrollHandle,
    page: ScrollHandle,
    clips: Value,
    range: Value,
}

impl VideoState {
    pub(super) fn stored_cursor(&self, data: &Value, sequence: &str) -> i64 {
        let project = id(&data["project"]);
        if self.project == project && self.sequence == sequence { return self.cursor; }
        self.positions.get(project).and_then(|p| p.sequences.get(sequence)).map(|p| p.cursor)
            .or_else(|| (data["videoPosition"]["projectId"] == project)
                .then(|| frame(&data["videoPosition"]["sequences"][sequence]["frame"]))).unwrap_or_default()
    }

    fn visit(&mut self, project: &str, sequence: &str, form: &mut Value, scroll: &mut ScrollHandle) -> bool {
        if self.project == project && self.sequence == sequence { return false; }
        let previous = self.switch(sequence);
        let parked = self.positions.get_mut(project).and_then(|p| p.sequences.remove(sequence));
        let first_visit = parked.is_none();
        let mut slot = parked.unwrap_or_else(|| Position { snap: true, ..Default::default() });
        swap(&mut slot.track, &mut self.track);
        swap(&mut slot.asset, &mut self.asset);
        swap(&mut slot.cursor, &mut self.cursor);
        swap(&mut slot.zoom, &mut self.zoom);
        swap(&mut slot.scale, &mut self.scale);
        swap(&mut slot.snap, &mut self.snap);
        swap(&mut slot.desk, &mut self.desk);
        swap(&mut slot.timeline, &mut self.timeline);
        swap(&mut slot.page, scroll);
        // Keep explicit empty selections and the source revision for clip_actions' normal rebind.
        swap(&mut slot.clips, &mut form["videoClips"]);
        swap(&mut slot.range, &mut form["videoRange"]);
        if self.project != project { self.originals.clear(); }
        if !previous.is_empty() {
            let owner = self.positions.entry(take(&mut self.project)).or_default();
            owner.last = previous;
            owner.sequences.insert(owner.last.clone(), slot);
        }
        self.project = project.to_owned();
        first_visit
    }
}

impl CreationPanel {
    // Detach the page handle before the shared page resets its scroll and form.
    pub(in crate::creation) fn park_video(&mut self) {
        self.video.visit("", "", &mut self.form, &mut self.scroll);
    }

    pub(in crate::creation) fn video_position(&self) -> Option<Value> {
        let project = self.data["project"]["id"].as_str()?;
        // New sequences already have a window ID, before their first saved revision arrives.
        if self.page == CreationPage::Video && !self.selected.is_empty() {
            return Some(json!({"sequenceId":self.selected, "frame":0, "trackId":"", "zoom":0}));
        }
        let (sequence, cursor, track, zoom) = if self.video.project == project {
            (&self.video.sequence, self.video.cursor, &self.video.track, self.video.zoom)
        } else {
            let owner = self.video.positions.get(project)?;
            let parked = owner.sequences.get(&owner.last)?;
            (&owner.last, parked.cursor, &parked.track, parked.zoom)
        };
        find(&self.data["project"]["sequences"], sequence)?;
        Some(json!({"sequenceId":sequence, "frame":cursor, "trackId":track, "zoom":zoom}))
    }

    // Jobs keep the generation ID, even when a different lane now owns it.
    pub(in crate::creation) fn locate_generation(&mut self, sequence: &str, key: &str) {
        let Some((_, block)) = find(&self.data["project"]["sequences"], sequence)
            .and_then(|seq| generation(seq, key)) else { return };
        let at = start(block);
        self.selected = sequence.to_owned();
        self.sync_video_position();
        self.video.format = false;
        self.video.track = key.to_owned();
        self.video.desk.active_row = None;
        self.clear_clip_selection();
        self.timeline_seek(at);
        self.scroll.set_offset(Default::default());
    }

    pub(super) fn sync_video_position(&mut self) {
        let source = &self.data["project"];
        let project = id(source);
        let sequences = &source["sequences"];
        let saved = &self.data["videoPosition"];
        let saved = (saved["projectId"] == project).then_some(saved);
        let requested = if self.selected.is_empty() { None } else { find(sequences, &self.selected) };
        let owner = self.video.positions.get(project);
        let current = if self.video.project == project && !self.video.sequence.is_empty() { Some(self.video.sequence.as_str()) }
            else { owner.map(|p| p.last.as_str()) };
        let next = requested.or_else(|| current.and_then(|key| find(sequences, key)))
            .or_else(|| saved.and_then(|s| find(sequences, label(&s["last"]))))
            .or_else(|| rows(sequences).first());
        if requested.is_some() { self.selected.clear(); }
        let key = next.map(id).unwrap_or_default();
        let revision = source["revision"].as_u64();
        // Let the user seek into empty space for an insertion between revisions.
        if self.video.project == project && self.video.sequence == key && owner.and_then(|p| p.revision) == revision { return; }
        self.video.menu = None;
        self.video.catalog = None;
        self.video.positions.entry(project.to_owned()).or_default().revision = revision;
        let first_visit = self.video.visit(project, key, &mut self.form, &mut self.scroll);
        if !self.video.asset.is_empty() && find(&source["assets"], &self.video.asset)
            .is_none_or(|asset| !assets::in_folder(asset, &self.video.asset_folder())) {
            self.video.asset.clear();
        }
        let Some(seq) = next else { return };
        if first_visit && let Some(slot) = saved.and_then(|s| s["sequences"].get(key)) {
            self.video.cursor = frame(&slot["frame"]);
            self.video.track = label(&slot["trackId"]).to_owned();
            self.video.zoom = frame(&slot["zoom"]) as i32;
        }
        self.video.cursor = self.video.cursor.clamp(0, (extent(seq) - 1).max(0));
        if super::owner(seq, &self.video.track).is_none() {
            self.video.track = rows(&seq["tracks"]).first().map(id).unwrap_or_default().to_owned();
        }
    }
}

#[cfg(test)]
#[test]
fn video_libraries_follow_the_current_id_and_retire_unlinked_selection() {
    let mut panel = CreationPanel::new(Default::default());
    panel.page = CreationPage::Video;
    panel.data["project"] = json!({"id":"p","revision":1,
        "sequences":[{"id":"a","name":"海"},{"id":"b","name":"海"}],
        "assets":[{"id":"intro","folderId":"video:a"},
            {"id":"shared","folderId":"image","links":["video:a","video:b"]},
            {"id":"unassigned","folder":""}]});
    panel.sync_video_position();
    assert_eq!(panel.asset_folder().as_deref(), Some("video:a"));
    assert_eq!(panel.page_assets().map(|(i, _)| i).collect::<Vec<_>>(), [0, 1]);
    panel.video.asset = "shared".into();
    panel.selected = "b".into();
    panel.sync_video_position();
    assert_eq!(panel.asset_folder().as_deref(), Some("video:b"));
    assert_eq!(panel.page_assets().map(|(i, _)| i).collect::<Vec<_>>(), [1]);
    panel.data["project"]["revision"] = json!(2);
    panel.data["project"]["assets"][1]["links"] = json!(["video:b"]);
    panel.selected = "a".into();
    panel.sync_video_position();
    assert!(panel.video.asset.is_empty());
    assert_eq!(panel.page_assets().map(|(i, _)| i).collect::<Vec<_>>(), [0]);
}

#[cfg(test)]
#[test]
fn projects_restore_their_last_sequence_and_explicit_selection_without_restarting_playback() {
    let mut panel = CreationPanel::new(Default::default());
    let sequence = json!({"id":"b", "tracks":[{"id":"track", "start":0, "duration":150}]});
    panel.data["project"] = json!({"id":"p", "sequences":[{"id":"a"}, sequence]});
    panel.selected = "b".into();
    panel.sync_video_position();
    assert!(panel.video.snap);
    panel.video.snap = false;
    panel.video.track = "track".into();
    panel.video.cursor = 124;
    panel.video.zoom = 3;
    panel.video.timeline.set_offset(gpui::point(px(-270.), px(0.)));
    panel.scroll.set_offset(gpui::point(px(0.), px(-310.)));
    panel.form["videoClips"] = json!({"project":"p", "sequence":"b", "revision":2, "ids":["one", "two"]});
    panel.video.playing = Some((Instant::now(), 124));
    panel.video.preview_revision = Some(2);
    panel.sync_video_position();
    assert!(panel.video.playing.is_some());
    panel.park_video();
    assert_eq!(panel.video.stored_cursor(&panel.data, "b"), 124);
    panel.clear_form();
    panel.scroll.set_offset(Default::default());
    panel.data["project"]["id"] = json!("q");
    panel.selected = "b".into();
    panel.sync_video_position();
    assert_eq!((panel.video.cursor, panel.video.zoom), (0, 0));
    assert!(panel.form["videoClips"].is_null());
    panel.video.cursor = 9;
    panel.data["project"]["id"] = json!("p");
    panel.sync_video_position();
    assert_eq!(panel.video.sequence, "b");
    assert_eq!(panel.video.track, "track");
    assert!(!panel.video.snap);
    assert_eq!((panel.video.cursor, panel.video.zoom), (124, 3));
    assert_eq!(panel.video.timeline.offset().x, px(-270.));
    assert_eq!(panel.scroll.offset().y, px(-310.));
    assert_eq!(panel.form["videoClips"]["ids"], json!(["one", "two"]));
    assert!(panel.video.playing.is_none() && panel.video.preview_revision.is_none());
    panel.selected = "a".into();
    panel.sync_video_position();
    assert!(panel.video.track.is_empty());
    panel.data["project"]["sequences"] = json!([sequence]);
    panel.sync_video_position();
    assert_eq!(panel.video.cursor, 124);
}

#[cfg(test)]
#[test]
fn result_navigation_follows_the_moved_generation_in_a_mixed_lane() {
    let mut panel = CreationPanel::new(Default::default());
    panel.page = CreationPage::Video;
    panel.data["project"] = json!({"id":"p","revision":1,"sequences":[{"id":"other"},{"id":"s","fps":24,"tracks":[
        {"id":"a","kind":"audio","clips":[]},
        {"id":"b","kind":"audio","clips":[{"id":"sound","start":0,"duration":12}],"generations":[
            {"id":"first","kind":"aiAudio","start":12,"duration":12},
            {"id":"voice","kind":"aiAudio","start":24,"duration":48,"selectedId":"take"}]}]}]});
    panel.sync_video_position();
    panel.locate_generation("s", "voice");
    assert_eq!(panel.video_position().unwrap(), json!({"sequenceId":"s","frame":24,"trackId":"voice","zoom":0}));
    panel.form["videoClips"]["ids"] = json!(["sound"]);
    let seq = &mut panel.data["project"]["sequences"][1];
    let mut voice = list(&mut seq["tracks"][1], "generations").pop().unwrap();
    voice["start"] = json!(60);
    seq["tracks"][0]["generations"] = json!([voice]);
    panel.locate_generation("s", "voice");
    assert_eq!(panel.video.cursor, 60);
    let seq = panel.sequence().unwrap();
    assert!(panel.form["videoClips"]["ids"].is_null());
    let (lane, take) = generation(seq, &panel.video.track).unwrap();
    assert_eq!(id(lane), "a");
    assert_eq!(take["selectedId"], "take");
}

#[cfg(test)]
#[test]
fn saved_positions_seed_each_sequence_once_and_follow_the_current_cut() {
    let mut panel = CreationPanel::new(Default::default());
    panel.page = CreationPage::Video;
    panel.data = json!({
        "project":{"id":"p", "revision":7, "sequences":[
            {"id":"a", "compositions":[{"start":10, "duration":20}]},
            {"id":"b", "tracks":[{"id":"first", "duration":10}, {"id":"t", "clips":[{"start":30, "duration":80}]}]}
        ]},
        "videoPosition":{"projectId":"p", "last":"b", "sequences":{
            "a":{"frame":42, "trackId":"gone", "zoom":-2}, "b":{"frame":90, "trackId":"t", "zoom":3}
        }}
    });
    panel.sync_video_position();
    assert_eq!(panel.video_position().unwrap(), json!({"sequenceId":"b", "frame":90, "trackId":"t", "zoom":3}));
    panel.video.cursor = 76;
    panel.video.zoom = 1;
    panel.sync_video_position();
    panel.park_video();
    assert_eq!(panel.video_position().unwrap()["frame"], 76);
    panel.selected = "a".into();
    panel.sync_video_position();
    assert_eq!(panel.video_position().unwrap(), json!({"sequenceId":"a", "frame":29, "trackId":"", "zoom":-2}));
    panel.selected = "b".into();
    panel.sync_video_position();
    panel.data["project"]["revision"] = json!(8);
    panel.sync_video_position();
    assert_eq!((panel.video.cursor, panel.video.zoom), (76, 1));
    panel.data["project"]["revision"] = json!(9);
    panel.data["project"]["sequences"][1]["tracks"].as_array_mut().unwrap().pop();
    panel.sync_video_position();
    assert_eq!(panel.video_position().unwrap(), json!({"sequenceId":"b", "frame":9, "trackId":"first", "zoom":1}));
    panel.data["project"]["id"] = json!("q");
    assert!(panel.video_position().is_none());
    panel.sync_video_position();
    assert_eq!(panel.video_position().unwrap(), json!({"sequenceId":"a", "frame":0, "trackId":"", "zoom":0}));
    panel.selected = "new".into();
    assert_eq!(panel.video_position().unwrap()["sequenceId"], "new");
    assert!(!panel.video.playback.needs_source());
}
