//! One local audio preview per creation pane, independent of media selection.
use super::*;

#[derive(Default)]
pub(super) struct Audition {
    pub(super) id: Option<String>,
    player: video::ResultPlayer,
    pub(super) error: Option<String>,
}

impl Audition {
    pub(super) fn stop(&mut self) {
        self.player.stop();
        self.id = None;
        self.error = None;
    }

    fn toggle(&mut self, id: &str) {
        let same = self.id.as_deref() == Some(id);
        self.stop();
        if !same {
            self.id = Some(id.to_owned());
            self.player.toggle_result();
        }
    }
}

impl CreationPanel {
    pub(super) fn audition_frame(&mut self, window: &mut Window, cx: &mut App) {
        let Some(id) = self.audition.id.as_deref() else { return };
        let Some((asset, path)) = studio::find(&self.data["project"]["assets"], id)
            .filter(|a| a["kind"] == "audio").and_then(|a| Some((a, self.original_path(a)?))) else {
                self.audition.stop();
                self.audition.error = Some("找不到音频原件".into());
                return;
            };
        let audio = &mut self.audition;
        audio.player.result_frame(asset, &path, &mut audio.error, window, cx);
        if !audio.player.playing() { audio.id = None; }
    }

    pub(super) fn audition_button(&self, asset: &Value, slot: &str, window: &mut Window,
        cx: &mut Context<Self>) -> style::Projected<Button> {
        let id = studio::id(asset).to_owned();
        let playing = self.audition.id.as_ref() == Some(&id);
        let title = if playing { "停止" } else { "试听" };
        let button = self.action(format!("audition-{slot}-{id}"), title, window, cx, move |this, _| {
            this.audition.toggle(&id);
        }).h(px(32.)).px_3().text_size(type_px(16.)).accessibility_label(format!("{title} {}", assets::file_name(asset)));
        studio::active(button, playing, self.palette, window, cx)
    }
}

#[cfg(test)]
#[test]
fn preview_switch_and_stop_leave_entity_references_untouched() {
    let mut panel = CreationPanel::new(Default::default());
    let form = json!({"entity":{"assetIds":["a"],"values":{"声音样本":"b"}}});
    panel.form = form.clone();
    panel.audition.toggle("a");
    assert!(panel.audition.player.playing());
    panel.audition.toggle("b");
    assert_eq!(panel.audition.id.as_deref(), Some("b"));
    panel.audition.toggle("b");
    assert!(!panel.audition.player.playing());
    assert_eq!(panel.form, form);
    panel.audition.toggle("a");
    panel.clear_form();
    assert!(!panel.audition.player.playing());
}
