//! A new draft has its own identity. Only the original card can query its submission.
use super::*;

fn redraft_input(job: &Value) -> Value {
    let input = &job["input"];
    if !input["trackId"].is_string() {
        let mut next = input.clone();
        if let Some(draft) = job["draft"].as_object() {
            next["prompt"] = draft["prompt"].clone();
            next["assetIds"] = draft["assetIds"].clone();
        }
        return next;
    }
    // Let generate.prepare compile the saved track, including its current cues or animatic.
    json!({"kind":input["kind"], "provider":input["provider"], "sequenceId":input["sequenceId"],
        "trackId":input["trackId"], "prompt":"", "assetIds":[]})
}

pub(super) fn duration_difference(input: &Value, asset: &Value) -> Option<String> {
    let delta = asset["duration"].as_f64()? - input["duration"].as_f64()?;
    let seconds = (delta.abs() * 1000.).round() / 1000.;
    if seconds == 0. { return None; }
    let basis = if input["kind"] == "audio" { "建稿时的本地编排" } else { "请求时长" };
    let direction = if delta < 0. { "少" } else { "多" };
    Some(format!("本地文件比{basis}{direction} {seconds} 秒。"))
}

impl CreationPanel {
    pub(super) fn prepare_draft(&mut self, input: Value, cx: &mut Context<Self>) {
        self.send("generate.prepare", json!({"inputs":[input]}), cx);
    }

    pub(super) fn redraft_row(&self, job: &Value, track: Option<&Value>, locked: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let input = &job["input"];
        let (title, hint) = if input["trackId"].is_string() {
            let Some(track) = track.filter(|t| matches!((label(&input["kind"]), label(&t["kind"])),
                ("audio", "aiAudio") | ("video", "aiVideo"))) else {
                return style::settings_hint("原生成片段已移除，请在视频页选择其他片段。", self.palette);
            };
            if locked {
                return style::settings_hint("请先解锁片段所在轨道。", self.palette);
            }
            if track["kind"] == "aiVideo" {
                let sequence = label(&input["sequenceId"]).to_owned();
                let key = label(&input["trackId"]).to_owned();
                let button = style::action(format!("creation-repreview-{}", label(&job["id"])), "按当前片段预览",
                    self.ready(), self.wire.scope().epoch, self.palette, window, cx)
                    .on_click(cx.listener(move |this, event, window, cx| {
                        if !this.ready() || !crate::controls::primary_activation(event) { return; }
                        this.show_jobs(false);
                        if this.page != CreationPage::Video { this.show(CreationPage::Video, cx); }
                        this.locate_generation(&sequence, &key);
                        this.open_review(window, cx);
                        cx.stop_propagation();
                    }));
                return style::actions().child(button);
            }
            ("按当前片段新建本地编排", "沿用片段当前的台词和时间。")
        } else {
            ("按本卡参数新建草案", "复用本卡描述，按当前工程重新关联素材和实体。")
        };
        let id = label(&job["id"]).to_owned();
        let service = track.map(providers::clip);
        style::actions().child(self.action(format!("creation-redraft-{id}"), title, window, cx, move |this, cx| {
            let Some(job) = focused_job(&this.data["project"], &id) else { return };
            let mut input = redraft_input(job);
            if let Some(provider) = service { input["provider"] = json!(provider); }
            this.prepare_draft(input, cx);
        })).child(style::settings_hint(hint, self.palette))
    }

    pub(super) fn generation_review(&self, job: &Value, asset: &Value, track: Option<&Value>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let version = track.and_then(|t| rows(&t["versions"]).iter().position(|id| id == &asset["id"]));
        let Some(version) = version else {
            return style::settings_hint("可在视频页从素材栏插入这份结果。", self.palette);
        };
        let sequence = label(&job["input"]["sequenceId"]).to_owned();
        let key = label(&job["input"]["trackId"]).to_owned();
        let hint = format!("版本 {}", version + 1);
        style::actions().child(self.action(format!("creation-review-{}", label(&job["id"])), "定位到片段", window, cx,
            move |this, cx| {
                this.show_jobs(false);
                if this.page != CreationPage::Video { this.show(CreationPage::Video, cx); }
                this.locate_generation(&sequence, &key);
            })).child(style::settings_hint(&hint, self.palette))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redraft_recompiles_the_original_clip_and_keeps_its_receipt_on_the_old_card() {
        for (kind, provider) in [("video", providers::JIMENG), ("audio", "local")] {
            let job = json!({"id":"old", "status":"done", "outputId":"take", "remote":{"taskId":"s"},
                "input":{"kind":kind,"provider":provider,"sequenceId":"film","trackId":"clip",
                    "prompt":"旧内容","duration":10,"assetIds":["old-take"],"voice":"旧音色"}});
            assert_eq!(redraft_input(&job), json!({"kind":kind,"provider":provider,"sequenceId":"film",
                "trackId":"clip","prompt":"","assetIds":[]}));
            assert_eq!(stage(&job), "history");
        }
        assert_eq!(stage(&json!({"status":"quoted","input":{"provider":"dreamina"}})), "legacy");
        let image = json!({"id":"old", "outputId":"file", "input":{"kind":"image", "provider":"codex",
            "prompt":"海", "size":"auto", "assetIds":["b", "a"]}});
        assert_eq!(redraft_input(&image), image["input"]);
        let mut changed = image;
        changed["draft"] = json!({"prompt":"@小满看海", "assetIds":[]});
        assert_eq!(redraft_input(&changed), json!({"kind":"image", "provider":"codex",
            "prompt":"@小满看海", "size":"auto", "assetIds":[]}));
    }

    #[test]
    fn local_audio_timing_is_distinct_from_requested_video_duration() {
        let speech = json!({"kind":"audio","mode":"tts","duration":10});
        let music = json!({"kind":"audio","mode":"music","duration":9});
        let video = json!({"kind":"video","duration":9});
        assert_eq!(duration_difference(&speech, &json!({"duration":9})).unwrap(), "本地文件比建稿时的本地编排少 1 秒。");
        assert_eq!(duration_difference(&music, &json!({"duration":9.125})).unwrap(), "本地文件比建稿时的本地编排多 0.125 秒。");
        assert_eq!(duration_difference(&video, &json!({"duration":9.125})).unwrap(), "本地文件比请求时长多 0.125 秒。");
        assert!(duration_difference(&music, &json!({"duration":9})).is_none());
        assert!(duration_difference(&speech, &json!({})).is_none());
    }
}
