use super::*;

impl CreationPanel {
    pub(super) fn exchange_controls(&mut self, seq: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let scope = format!("exchange:{}", json!([self.video.project, id(seq)]));
        let file = format!("{scope}/file");
        let mut bar = style::actions().items_end()
            .child(self.field(&file, "剪辑交换路径 · .otio", "", window, cx).min_w(px(200.)).flex_1());
        for (op, title) in [("exchange.import", "导入为新视频"), ("exchange.export", "导出 OTIO")] {
            let file = file.clone();
            let sequence = id(seq).to_owned();
            bar = bar.child(self.action(format!("{scope}/{op}"), title, window, cx, move |this, cx| {
                this.send(op, json!({"sequenceId":sequence, "file":this.value(&file, cx)}), cx);
            }));
        }
        let mut hint = String::from("素材只写本机路径，原件需另附。其他软件可能忽略 Oneiron 扩展。");
        if !rows(&seq["compositions"]).is_empty() { hint.push_str("嵌套视频按当前机位展平。"); }
        if rows(&seq["tracks"]).iter().any(|t| !rows(&t["generations"]).is_empty()) { hint.push_str("生成片段只交接当前选用的成片。"); }
        if !rows(&seq["captions"]).is_empty() { hint.push_str("字幕可另存 SRT / VTT。"); }
        div().flex().flex_col().gap_1().child(bar).child(style::settings_hint(&hint, self.palette))
    }
}
