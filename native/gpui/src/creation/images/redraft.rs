//! A new draft has its own identity. Only the original card can use its quote or submission.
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
    let basis = if input["mode"] == "tts" { "建稿时的本地编排" } else { "请求时长" };
    let direction = if delta < 0. { "少" } else { "多" };
    Some(format!("本地文件比{basis}{direction} {seconds} 秒。"))
}

impl CreationPanel {
    pub(super) fn prepare_draft(&mut self, input: Value, cx: &mut Context<Self>) {
        self.send("generate.prepare", json!({"inputs":[input]}), cx);
    }

    pub(super) fn redraft_row(&self, job: &Value, track: Option<&Value>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let input = &job["input"];
        let (title, hint) = if input["trackId"].is_string() {
            let Some(track) = track.filter(|t| matches!((label(&input["kind"]), label(&t["kind"])),
                ("audio", "aiAudio") | ("video", "aiVideo"))) else {
                return style::settings_hint("原 AI 轨道已移除，请在视频页选择其他轨道建稿。", self.palette);
            };
            if track["locked"] == true {
                return style::settings_hint("解锁原 AI 轨道后可按该轨道新建草案。", self.palette);
            }
            let hint = if track["mode"] == "animatic" { "请先保存属性。新草案会在本机重新渲染分镜预演。" }
                else { "如有未保存的改动，请先在该轨道点击「保存属性」。" };
            ("按已保存轨道新建草案", hint)
        } else {
            ("按本卡参数新建草案", "复用本卡描述，按当前工程重新关联素材和实体。")
        };
        let id = label(&job["id"]).to_owned();
        style::actions().child(self.action(format!("creation-redraft-{id}"), title, window, cx, move |this, cx| {
            let Some(job) = focused_job(&this.data["project"], &id) else { return };
            this.prepare_draft(redraft_input(job), cx);
        })).child(style::settings_hint(hint, self.palette))
    }

    pub(super) fn audio_review(&self, job: &Value, asset: &Value, track: Option<&Value>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let version = track.and_then(|t| rows(&t["versions"]).iter().position(|id| id == &asset["id"]));
        let Some(version) = version else {
            return style::settings_hint("在视频页将此素材插入音频轨，播放短片即可试听混音。", self.palette);
        };
        let sequence = label(&job["input"]["sequenceId"]).to_owned();
        let hint = format!("在该音轨选用版本 {}，检查静音和独奏，再点「播放」试听混音。", version + 1);
        style::actions().child(self.action(format!("creation-review-{}", label(&job["id"])), "定位到短片", window, cx,
            move |this, cx| {
                this.show_jobs(false);
                if this.page != CreationPage::Video { this.show(CreationPage::Video, cx); }
                this.selected = sequence.clone();
                this.scroll.set_offset(Default::default());
            })).child(style::settings_hint(&hint, self.palette))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redraft_recompiles_the_original_lane_and_keeps_the_quote_on_the_old_card() {
        for kind in ["video", "audio"] {
            let job = json!({"id":"old", "status":"quoted", "quote":"10 积分", "remote":{"submitId":"s"},
                "input":{"kind":kind,"provider":"dreamina","sequenceId":"film","trackId":"lane",
                    "prompt":"旧内容","duration":10,"assetIds":["old-take"],"voice":"旧音色"}});
            assert_eq!(redraft_input(&job), json!({"kind":kind,"provider":"dreamina","sequenceId":"film",
                "trackId":"lane","prompt":"","assetIds":[]}));
            assert_eq!(stage(&job), "pay");
        }
        let image = json!({"id":"old", "outputId":"file", "input":{"kind":"image", "provider":"codex",
            "prompt":"海", "size":"auto", "assetIds":["b", "a"]}});
        assert_eq!(redraft_input(&image), image["input"]);
        let mut changed = image;
        changed["draft"] = json!({"prompt":"@小满看海", "assetIds":[]});
        assert_eq!(redraft_input(&changed), json!({"kind":"image", "provider":"codex",
            "prompt":"@小满看海", "size":"auto", "assetIds":[]}));
    }

    #[test]
    fn local_speech_timing_is_distinct_from_requested_duration() {
        let speech = json!({"mode":"tts", "duration":10});
        let music = json!({"mode":"music", "duration":9});
        assert_eq!(duration_difference(&speech, &json!({"duration":9})).unwrap(), "本地文件比建稿时的本地编排少 1 秒。");
        assert_eq!(duration_difference(&music, &json!({"duration":9.125})).unwrap(), "本地文件比请求时长多 0.125 秒。");
        assert!(duration_difference(&music, &json!({"duration":9})).is_none());
        assert!(duration_difference(&speech, &json!({})).is_none());
    }
}
