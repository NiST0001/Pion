//! A take owns only picture cuts. The running monitor keeps its saved recipe and audio.
use super::*;

#[derive(Clone, PartialEq)]
pub(super) struct Take {
    slot: String,
    revision: Value,
}

pub(super) enum Change<'a> { Pick(&'a str), Remove, Save, Discard }

impl Take {
    pub(super) fn new(prefix: &str, project: &Value) -> Self {
        Self { slot: format!("{prefix}/take"), revision: project["revision"].clone() }
    }

    pub(super) fn draft<'a>(&self, form: &'a Value) -> Option<&'a Value> {
        form.get(&self.slot).filter(|d| d["revision"] == self.revision)
    }

    // Only a paused, single edit without a take or an explicit Save reaches the writer.
    fn change(&self, panel: &mut CreationPanel, change: Change<'_>) -> Option<(String, Value)> {
        let project = &panel.data["project"];
        let seq = panel.sequence()?;
        let scope = composition_scope(id(project), seq);
        let part = selected_part(seq, &panel.form[&scope])?;
        if Self::new(&format!("{scope}/{}", id(part)), project) != *self { return None; }
        let rolling = panel.camera_rolling();
        let draft = self.draft(&panel.form);
        let key = id(part).to_owned();
        let camera = match change {
            Change::Pick(camera) if contains(part, panel.video.cursor) => Some(camera),
            Change::Remove if !rolling => None,
            Change::Save if !rolling => return Some((key, draft?["cuts"].clone())),
            Change::Discard if !rolling => { panel.form[&self.slot] = Value::Null; return None; }
            _ => return None,
        };
        // Read the presented parent frame on click, never the frame that built the button.
        let at = panel.video.cursor - start(part);
        let pending = draft.is_some();
        let mut sheet = if pending { panel.form[&self.slot].take() }
            else { json!({"revision":self.revision, "cuts":part["cuts"]}) };
        if let Some(camera) = camera { cut(&mut sheet, at, camera); }
        else { list(&mut sheet, "cuts").retain(|c| frame(&c["at"]) != at); }
        if rolling || pending {
            panel.form[&self.slot] = sheet;
            None
        } else { Some((key, sheet["cuts"].take())) }
    }

    pub(super) fn apply(&self, panel: &mut CreationPanel, change: Change<'_>, cx: &mut Context<CreationPanel>) {
        if let Some((key, cuts)) = self.change(panel, change) {
            // Keep the take for retry until the saved project advances its revision.
            panel.edit_composition(&key, cx, |part| part["cuts"] = cuts);
        }
    }
}

#[cfg(test)]
#[test]
fn running_camera_choices_share_one_local_take_and_only_save_on_its_paused_revision() {
    let mut panel = CreationPanel::new(Default::default());
    panel.data["project"] = json!({"id":"p", "revision":7, "sequences":[{"id":"s", "compositions":[
        {"id":"other"}, {"id":"part", "start":120, "duration":30, "audioId":"a",
         "angles":[{"id":"a"},{"id":"b"},{"id":"c"}], "cuts":[{"at":1,"angleId":"b"}]}
    ]}]});
    panel.sync_video_position();
    let original = panel.data.clone();
    let scope = composition_scope("p", panel.sequence().unwrap());
    let take = Take::new(&format!("{scope}/part"), &panel.data["project"]);
    panel.video.switcher = "part".into();
    panel.video.playback.start(120, None);
    for (at, camera) in [(120, "c"), (149, "b"), (149, "a"), (150, "b")] {
        panel.video.cursor = at;
        assert!(take.change(&mut panel, Change::Pick(camera)).is_none());
        assert!(panel.video.playback.playing());
        if at < 150 {
            assert_eq!(panel.program_angle(panel.sequence().unwrap()), match camera { "a" => 0, "b" => 1, _ => 2 });
        }
    }
    assert!(take.change(&mut panel, Change::Save).is_none());
    panel.video.playback.pause();
    panel.video.cursor = 120;
    assert!(take.change(&mut panel, Change::Pick("b")).is_none());
    let (_, cuts) = take.change(&mut panel, Change::Save).unwrap();
    assert_eq!(cuts, json!([{"at":0,"angleId":"b"},{"at":1,"angleId":"b"},{"at":29,"angleId":"a"}]));
    assert_eq!(panel.data, original);
    panel.form[&scope] = json!("other");
    assert!(take.change(&mut panel, Change::Save).is_none());
    panel.form[&scope] = json!("part");
    panel.data["project"]["revision"] = json!(8);
    assert!(take.change(&mut panel, Change::Save).is_none());
    let next = Take::new(&format!("{scope}/part"), &panel.data["project"]);
    assert!(next.draft(&panel.form).is_none());
    panel.video.playing = Some((Instant::now(), 120));
    assert!(next.change(&mut panel, Change::Pick("c")).is_none());
    assert!(panel.video.playing.is_some());
    panel.video.playing = None;
    assert!(next.change(&mut panel, Change::Remove).is_none());
    assert_eq!(next.draft(&panel.form).unwrap()["cuts"], json!([{"at":1,"angleId":"b"}]));
    assert!(next.change(&mut panel, Change::Discard).is_none());
    assert!(next.draft(&panel.form).is_none());
}
