use super::*;

impl CreationPanel {
    pub(super) fn recording_controls(&mut self, seq: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let key = format!("recording:{}", json!([self.video.project, id(seq)]));
        let marked = self.form[&key] == true;
        let mut bar = style::actions().items_center();
        for (use_marks, title) in [(false, "从播放头录制"), (true, "入点至出点")] {
            let owner = key.clone();
            bar = bar.child(self.action(format!("{key}/{use_marks}"), title, window, cx,
                move |this, _| this.form[&owner] = json!(use_marks)).selected(use_marks == marked));
        }
        let panel = pane(self.palette, cx).child(format!("默认麦克风 · WAV {} Hz · 到时自动停止并新建音频轨", seq["sampleRate"]));
        let (first, length) = if marked {
            let marks = self.monitor_marks();
            if !marks["in"].is_i64() && !marks["out"].is_i64() {
                return panel.child(bar.child("请先在监视器标记录制区间"));
            }
            let range = monitor::Interval::read(marks, extent(seq));
            (range.first, range.last - range.first + 1)
        } else {
            let field = format!("{key}/duration");
            let initial = seconds_to_frames(seq, 5.).max(1).to_string();
            bar = bar.child(self.live_field(&field, "录制帧数", &initial, window, cx).w(px(120.)));
            let Ok(frames) = self.value(&field, cx).trim().parse::<std::num::NonZeroU32>() else {
                return panel.child(bar.child("请填写正整数帧数"));
            };
            (self.video.cursor, i64::from(frames.get()))
        };
        let range = format!("第 {first}–{} 帧 · 共 {length} 帧（{:.3} 秒）", first + length - 1, length as f64 / fps(seq));
        let args = json!({"sequenceId":id(seq), "start":first, "duration":length});
        panel.child(bar.child(range).child(self.action(format!("{key}/start"), "开始录音", window, cx, move |this, cx| {
            this.video.stop();
            this.send("recording.take", args.clone(), cx);
        })))
    }
}
