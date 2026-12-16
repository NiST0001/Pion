//! Project-wide confirmation uses the frozen jobs, never the current editor or track values.
use super::*;

pub(super) fn origin(job: &Value) -> &str {
    match label(&job["origin"]) {
        "window" => "本人",
        "" => "未记录",
        actor => actor,
    }
}

pub(super) fn original_details(asset: &Value) -> String {
    let mut details = vec![media_title(label(&asset["kind"])).to_owned(), label(&asset["name"]).to_owned()];
    if let (Some(w), Some(h)) = (asset["width"].as_u64(), asset["height"].as_u64()) {
        details.push(format!("{w} × {h}"));
    }
    if let Some(seconds) = asset["duration"].as_f64() { details.push(format!("{seconds} 秒")); }
    if asset["kind"] == "video" && asset["audioStreams"].as_u64().is_some_and(|n| n > 0) {
        details.push("含音轨".into());
    }
    details.push(label(&asset["path"]).to_owned());
    details.join(" · ")
}

pub(super) fn cost(job: &Value) -> Option<String> {
    match stage(job) {
        "submit" => Some("费用未知 · Codex 可能消耗图片额度".into()),
        providers::JIMENG => Some("费用未知 · 按即梦短剧账号扣除积分".into()),
        providers::EVO => Some("费用未知 · 按 EvoLink API 计费".into()),
        _ => job["quote"].as_str().map(|s| format!("历史报价：{s}")),
    }
}

pub(super) fn selection<'a>(group: &[&'a Value], picks: &[Value]) -> Vec<&'a Value> {
    group.iter().copied().filter(|job| picks.contains(&job["id"])).collect()
}

pub(super) fn image_count(input: &Value) -> usize {
    let options = &input["options"];
    match label(&input["model"]) {
        "mj-v8.1" | "mj-v8.2" if options["speed"] == "draft" => 24,
        "mj-v7" | "mj-v8.1" | "mj-v8.2" => 4,
        _ => label(&options["n"]).parse().unwrap_or(1),
    }
}

pub(super) fn summary(step: &str, jobs: &[&Value]) -> String {
    let mut parts = vec![format!("合计 {} 项", jobs.len())];
    if matches!(step, "submit" | providers::JIMENG | providers::EVO) {
        let files: usize = jobs.iter().map(|job| rows(&job["input"]["assetIds"]).len()).sum();
        parts.push(format!("本步上传 {files} 份原件"));
        if step == providers::EVO {
            let count: usize = jobs.iter().map(|j| &j["input"]).filter(|i| i["kind"] == "image").map(image_count).sum();
            if count > 1 { parts.push(format!("预计图片共 {count} 张，部分模型按张计费")); }
        }
        let mut seconds = 0.;
        let mut unspecified = 0;
        for job in jobs {
            let input = &job["input"];
            if input["kind"] != "video" { continue; }
            if let Some(n) = input["duration"].as_f64() { seconds += n; } else { unspecified += 1; }
        }
        if seconds > 0. { parts.push(format!("请求时长共 {seconds} 秒")); }
        if unspecified > 0 { parts.push(format!("{unspecified} 项时长由服务决定")); }
        parts.push("合计费用未知".into());
    }
    parts.join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batch_counts_only_selected_originals_and_requested_video_seconds() {
        let film = json!({"id":"v", "status":"draft", "input":{"provider":"evolink","kind":"video","assetIds":["a","b"],
            "duration":15,"generateAudio":false}});
        let picture = json!({"id":"p","status":"draft","input":{"provider":"evolink","kind":"image","assetIds":["c"]}});
        let jobs = selection(&[&film, &picture], &[json!("v"), json!("gone")]);
        assert_eq!(jobs, [&film]);
        assert!(requested(&film).contains("静音"));
        assert_eq!(summary("evolink", &jobs), "合计 1 项 · 本步上传 2 份原件 · 请求时长共 15 秒 · 合计费用未知");
        assert_eq!(summary("retrieve", &jobs), "合计 1 项");
        let draft = json!({"input":{"kind":"image","model":"mj-v8.2","options":{"speed":"draft"}}});
        let batch = json!({"input":{"kind":"image","model":"gpt-image-2","options":{"n":"3"}}});
        assert!(summary("evolink", &[&film, &draft, &batch]).contains("图片共 27 张"));
    }
}
