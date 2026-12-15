//! Sequence-wide stereo controls, independent of the selected track and clip.
use super::*;
use crate::controls::StatusHint;

fn set_bus(seq: &mut Value, gain: &str, limit: &str, normalize: bool) -> Result<(), String> {
    let mut bus = json!({});
    if normalize { bus["normalize"] = json!(true); }
    if !gain.trim().is_empty() {
        let volume = gain.trim().parse::<f64>().ok().filter(|n| n.is_finite() && *n >= 0.)
            .ok_or("总线增益请填写非负倍数")?;
        if volume != 1. { bus["volume"] = json!(volume); }
    }
    if !limit.trim().is_empty() {
        let peak = limit.trim().parse::<f64>().ok().filter(|n| (0.0625..=1.).contains(n))
            .ok_or("样本限幅范围 0.0625–1，留空关闭")?;
        bus["limit"] = json!(peak);
    }
    if bus.as_object().unwrap().is_empty() { seq.as_object_mut().unwrap().remove("bus"); }
    else { seq["bus"] = bus; }
    Ok(())
}

impl CreationPanel {
    pub(super) fn bus_controls(&mut self, seq: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let scope = format!("bus:{}", json!([self.video.project, id(seq)]));
        let gain = format!("{scope}/volume");
        let limit = format!("{scope}/limit");
        let saved = &seq["bus"];
        if self.form[&scope]["source"] != *saved {
            self.fields.remove(&gain);
            self.fields.remove(&limit);
            self.form[&scope] = json!({"source":saved, "normalize":saved["normalize"] == true});
        }
        let normalize = self.form[&scope]["normalize"] == true;
        let volume = saved["volume"].as_f64().unwrap_or(1.);
        let peak = saved["limit"].as_f64().map(|n| n.to_string()).unwrap_or_default();
        let bypass = saved["normalize"] != true && volume == 1. && peak.is_empty();
        let title = if bypass { "立体声总线 · 已旁路" } else { "立体声总线" };
        let forced = self.palette == NativePalette::Contrast;
        let mut bar = style::actions().items_end()
            .child(self.action(format!("{scope}/normalize"), if normalize { "✓ 归一至 -16 LUFS" } else { "归一至 -16 LUFS" }, window, cx,
                move |this, _| this.form[&scope]["normalize"] = json!(!normalize)).selected(normalize)
                .tooltip(move |_, cx| cx.new(|_| StatusHint(
                    "先将混音归一到目标响度，再应用总增益和样本限幅。限幅值按满幅比例填写，范围 0.0625–1。".into(), forced)).into()))
            .child(self.field(&gain, "总增益 ×", &volume.to_string(), window, cx).w(px(106.)))
            .child(self.field(&limit, "样本限幅 · 留空关闭", &peak, window, cx).w(px(176.)))
            .child(self.action("video-bus-save", "保存总线", window, cx, move |this, cx| {
                let gain = this.value(&gain, cx);
                let limit = this.value(&limit, cx);
                this.video_edit(cx, |seq| set_bus(seq, &gain, &limit, normalize));
            }));
        if !bypass {
            bar = bar.child(self.action("video-bus-bypass", "复位并旁路", window, cx,
                |this, cx| this.video_edit(cx, |seq| set_bus(seq, "", "", false)))
                .tooltip(move |_, cx| cx.new(|_| StatusHint(
                    "将总增益恢复为 1，关闭归一与限幅。各片段的音量、声像与效果保持。".into(), forced)).into()));
        }
        bar = bar.child(self.action("video-bus-analyze", "分析已保存混音", window, cx, |this, cx| {
            this.video.stop();
            this.data["analysis"] = Value::Null;
            this.send("mix.analyze", json!({"sequenceId":this.video.sequence}), cx);
        }).tooltip(move |_, cx| cx.new(|_| StatusHint(
            "离线测量已保存短片的整段播放文件。读数包含 AAC 编码的影响；静音或片段过短时，缺少的读数显示为 —。".into(), forced)).into()));
        let mut panel = pane(self.palette, cx).child(title).child(bar);
        let result = &self.data["analysis"];
        if result["projectId"] == self.video.project && result["sequenceId"] == id(seq)
            && result["revision"] == self.data["project"]["revision"] {
            let level = |key: &str| result[key].as_f64().map(|n| format!("{n:.2}")).unwrap_or_else(|| "—".into());
            panel = panel.child(format!("播放文件实测 · 综合响度 {} LUFS · 真峰值 {} dBTP · 响度范围 {} LU",
                level("integratedLufs"), level("truePeakDbtp"), level("rangeLu")));
        }
        panel
    }
}
