//! Compare saved pictures at one parent playhead, keeping the original edit buttons.
use super::*;
use gpui::{ObjectFit, StyledImage, img, retain_all};
use std::path::Path;

pub(super) enum Target { Versions, Angles(String) }

impl Target {
    fn args(&self, video: &VideoState) -> Value {
        let mut args = json!({"sequenceId":video.sequence, "frame":video.cursor});
        match self {
            Self::Versions => args["trackId"] = json!(video.track),
            Self::Angles(key) => args["compositionId"] = json!(key),
        }
        args
    }

    fn items<'a>(&self, video: &VideoState, data: &'a Value) -> Option<&'a Value> {
        let project = &data["project"];
        let result = &data["comparison"];
        let owner = match self {
            Self::Versions => (Some(video.track.as_str()), None),
            Self::Angles(key) => (None, Some(key.as_str())),
        };
        if id(project) != video.project || result["projectId"] != video.project
            || result["revision"].as_u64()? != project["revision"].as_u64()?
            || result["sequenceId"] != video.sequence || result["frame"] != video.cursor
            || (result["trackId"].as_str(), result["compositionId"].as_str()) != owner { return None; }
        result.get("items")
    }
}

impl CreationPanel {
    pub(super) fn compare_controls<'a>(&'a self, bar: Div, target: Target, rate: f64,
        window: &mut Window, cx: &mut Context<Self>) -> (Div, &'a Value) {
        let (key, title) = match &target {
            Target::Versions => (format!("video-compare-track-{}", self.video.track), "版本同帧对照"),
            Target::Angles(id) => (format!("video-compare-part-{id}"), "机位同帧对照"),
        };
        let items = target.items(&self.video, &self.data);
        let mut bar = bar.child(self.action(key, title, window, cx, move |this, cx| {
            this.video.stop();
            this.data["comparison"] = Value::Null;
            this.send("compare", target.args(&this.video), cx);
        }).px_2());
        let Some(items) = items else { return (bar, &Value::Null) };
        let at = self.video.cursor;
        bar = bar.child(self.action("video-compare-close", "收起对照", window, cx,
            |this, _| this.data["comparison"] = Value::Null).px_2())
            .child(div().w_full().child(format!("时间线第 {at} 帧 · {:.3} 秒", at as f64 / rate))).items_start();
        (bar, items)
    }
}

pub(super) fn camera(bar: Div, frame: std::sync::Arc<gpui::RenderImage>, button: style::Projected<Button>) -> Div {
    bar.child(tile().child(div().relative().w_full().aspect_ratio(16. / 9.).bg(rgb(0))
        .child(img(frame).absolute().inset_0().size_full().object_fit(ObjectFit::Contain)))
        .child(button.px_1().text_size(type_px(15.)).h(px(32.))))
}

fn tile() -> Div {
    div().flex().flex_col().gap_1().min_w_0().w(gpui::relative(0.47)).flex_grow(1.)
}

pub(super) fn choice(bar: Div, item: Option<&Value>, button: style::Projected<Button>) -> Div {
    choice_content(bar, item, button.px_1().text_size(type_px(15.)).h(px(32.)))
}

pub(super) fn readonly(bar: Div, item: Option<&Value>, title: String) -> Div {
    choice_content(bar, item, div().text_size(type_px(15.)).child(title))
}

fn choice_content(bar: Div, item: Option<&Value>, content: impl IntoElement) -> Div {
    let Some(item) = item else { return bar.child(content) };
    let picture = item["file"].as_str().map(|file| {
        div().relative().w_full().aspect_ratio(16. / 9.).min_h(px(88.)).max_h(px(340.))
            .flex_none().overflow_hidden().bg(rgb(0)).image_cache(retain_all(format!("video-comparison-{file}")))
            .child(img(Path::new(file)).absolute().inset_0().size_full().object_fit(ObjectFit::Contain)
                .with_fallback(|| div().child("对照图读取失败").into_any_element()))
    });
    bar.child(tile().children(picture)
        .child(content)
        .child(label(&item["name"]).to_owned())
        .children(item["error"].as_str().map(str::to_owned)))
}

#[cfg(test)]
#[test]
fn comparison_uses_one_parent_frame_and_the_exact_saved_owner() {
    let video = VideoState { project: "p".into(), sequence: "s".into(), cursor: 93, track: "a".into(), ..Default::default() };
    let versions = Target::Versions;
    let angles = Target::Angles("part".into());
    assert_eq!(versions.args(&video), json!({"sequenceId":"s", "frame":93, "trackId":"a"}));
    assert_eq!(angles.args(&video), json!({"sequenceId":"s", "frame":93, "compositionId":"part"}));
    let mut data = json!({"project":{"id":"p", "revision":5}, "comparison":{
        "projectId":"p", "revision":5, "sequenceId":"s", "frame":93, "trackId":"a",
        "items":[{"id":"b", "name":"B", "error":"缺少素材"}, {"id":"a", "name":"A", "file":"a.png"}]}});
    assert_eq!(find(versions.items(&video, &data).unwrap(), "a").unwrap()["file"], "a.png");
    assert!(angles.items(&video, &data).is_none());
    for (key, value) in [("projectId", json!("q")), ("revision", json!(4)), ("sequenceId", json!("t")),
        ("frame", json!(92)), ("trackId", json!("b")), ("compositionId", json!("part"))] {
        let mut stale = data.clone();
        stale["comparison"][key] = value;
        assert!(versions.items(&video, &stale).is_none());
    }
    data["comparison"].as_object_mut().unwrap().remove("trackId");
    data["comparison"]["compositionId"] = json!("part");
    assert!(angles.items(&video, &data).is_some());
    assert!(Target::Angles("other".into()).items(&video, &data).is_none());
    assert!(versions.items(&video, &data).is_none());
}
