use super::*;

const OUTPUT: [(&str, &str); 4] = [("width", "宽度"), ("height", "高度"), ("fps", "帧率分子"), ("fpsDen", "帧率分母")];

impl CreationPanel {
    pub(super) fn export_controls(&mut self, seq: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let key = format!("export:{}:{}:", self.video.project, id(seq));
        let section = key.clone();
        let open = self.form[&key]["open"] == true;
        let mut body = div().flex().flex_col().gap_2().child(style::actions().child(
            self.action("video-export-open", if open { "▾ 导出成片" } else { "▸ 导出成片" }, window, cx,
                move |this, _| this.form[&section]["open"] = json!(!open)).selected(open)));
        if !open { return body; }
        let portion = self.form[&key]["portion"] == true;
        let range = monitor::Interval::read(self.monitor_marks(), extent(seq));
        let selected = format!("入点至出点 · {}–{} 帧", range.first, range.last);
        let mut span = style::actions();
        for (only, title) in [(false, "整条短片"), (true, selected.as_str())] {
            let owner = key.clone();
            span = span.child(self.action(format!("video-range-{only}"), title, window, cx,
                move |this, _| this.form[&owner]["portion"] = json!(only)).selected(only == portion));
        }
        let mut codecs = style::actions();
        let codec = self.form[&key]["codec"].as_str().unwrap_or("libx264");
        for (value, title) in [("libx264", "H.264"), ("libx265", "H.265"), ("mpeg4", "MPEG-4"), ("prores_ks", "ProRes · MOV")] {
            let owner = key.clone();
            codecs = codecs.child(self.action(format!("video-encode-{value}"), title, window, cx,
                move |this, _| this.form[&owner]["codec"] = json!(value)).selected(codec == value));
        }
        let mut colors = style::actions();
        let bt709 = self.form[&key]["colorSpace"] == "bt709";
        for (value, label) in [("default", "默认色彩"), ("bt709", "SDR · BT.709")] {
            let owner = key.clone();
            colors = colors.child(self.action(format!("video-output-{value}"), label, window, cx,
                move |this, _| this.form[&owner]["colorSpace"] = json!(value)).selected(bt709 == (value == "bt709")));
        }
        let mut format = style::actions().items_end();
        for (field, title) in OUTPUT {
            format = format.child(self.field(&format!("{key}{field}"), title, &seq[field].to_string(), window, cx).w(px(120.)));
        }
        let path = self.field(&format!("{key}file"), "新文件的完整路径", "", window, cx).flex_1().min_w(px(200.));
        body = body.child(span).child(codecs).child(colors).child(format);
        body = body.child(style::actions().items_end().child(path).child(self.action("video-export", "导出", window, cx, move |this, cx| {
            let mut args = json!({"sequenceId":this.video.sequence, "file":this.value(&format!("{key}file"), cx),
                "codec":this.form[&key]["codec"].as_str().unwrap_or("libx264"),
                "colorSpace":this.form[&key]["colorSpace"].as_str().unwrap_or("default")});
            for (field, title) in OUTPUT {
                let Ok(n) = this.value(&format!("{key}{field}"), cx).trim().parse::<std::num::NonZeroU32>() else {
                    this.error = Some(format!("{title}请填写正整数"));
                    return;
                };
                args[field] = json!(n);
            }
            if portion {
                args["start"] = json!(range.first);
                args["end"] = json!(range.last + 1);
            }
            this.send("render", args, cx);
        })));
        let progress = &self.data["renderProgress"];
        if let (Some(frame), Some(total)) = (progress["frame"].as_u64(), progress["total"].as_u64().filter(|&n| n > 0)) {
            let label = format!("导出 {}% · {frame} / {total} 帧", frame * 100 / total);
            let meter = style::slider_track(self.palette, Some(frame as f32 / total as f32), rgb(self.palette.slider_colors().fill))
                .id("video-export-progress").flex_1().min_w_0().h(px(7.)).overflow_hidden().role(gpui::Role::ProgressIndicator)
                .aria_label(label.clone()).aria_min_numeric_value(0.).aria_max_numeric_value(total as f64).aria_numeric_value(frame as f64);
            body = body.child(div().w_full().flex().items_center().gap_2().child(label).child(meter));
        }
        body
    }
}
