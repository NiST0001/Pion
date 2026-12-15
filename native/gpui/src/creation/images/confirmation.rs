//! Project-wide confirmation uses the frozen jobs, never the current editor or track values.
use super::*;

pub(super) fn origin(job: &Value) -> &str {
    match label(&job["origin"]) {
        "window" => "本人",
        "" => "未记录",
        actor => actor,
    }
}

pub(super) fn saved_draft(job: &Value) -> bool {
    !label(&job["remote"]["draftVersion"]).is_empty()
}

pub(super) fn upload_count(job: &Value) -> usize {
    match stage(job) {
        "submit" => rows(&job["input"]["assetIds"]).len(),
        "upload" if !saved_draft(job) => rows(&job["input"]["assetIds"]).len(),
        _ => 0,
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

// A draft can still carry a previous ceiling after a request to re-quote.
fn ceiling(job: &Value) -> Option<u64> {
    if job["status"] != "quoted" || label(&job["quote"]).is_empty() { return None; }
    job["remote"]["ceiling"].as_str()?.parse().ok()
}

pub(super) fn cost(job: &Value) -> Option<String> {
    match stage(job) {
        "submit" => Some("费用未知 · Codex 无预报价，可能消耗图片额度".into()),
        "upload" => Some("费用未知 · 询价后另行确认".into()),
        "pay" if ceiling(job).is_none() => Some("积分上限未知 · 需重新核价".into()),
        _ => job["quote"].as_str().filter(|s| !s.is_empty()).map(|s| format!("报价：{s}")),
    }
}

pub(super) fn selection<'a>(group: &[&'a Value], picks: &[Value]) -> Vec<&'a Value> {
    group.iter().copied().filter(|job| picks.contains(&job["id"])).collect()
}

pub(super) fn summary(step: &str, jobs: &[&Value]) -> String {
    let mut parts = vec![format!("合计 {} 项", jobs.len())];
    if matches!(step, "upload" | "submit" | "pay") {
        let files: usize = jobs.iter().map(|job| upload_count(job)).sum();
        parts.push(format!("本步上传 {files} 份原件"));
        let mut seconds = 0.;
        let mut timed = 0;
        let mut unspecified = 0;
        let mut unknown = 0;
        let mut total = 0u128;
        for job in jobs {
            if let Some(n) = ceiling(job) { total += u128::from(n); } else { unknown += 1; }
            let input = &job["input"];
            if input["kind"] == "image" { continue; }
            if input["mode"] != "tts" && let Some(n) = input["duration"].as_f64() {
                seconds += n;
                timed += 1;
            } else { unspecified += 1; }
        }
        if timed > 0 {
            let time = format!("{seconds:.6}");
            parts.push(format!("{timed} 项请求时长共 {} 秒", time.trim_end_matches('0').trim_end_matches('.')));
        }
        if unspecified > 0 { parts.push(format!("{unspecified} 项时长由服务决定")); }
        if unknown == 0 { parts.push(format!("合计上限 {total} 积分")); }
        else {
            if unknown < jobs.len() { parts.push(format!("已知上限小计 {total} 积分")); }
            parts.push(format!("{unknown} 项费用未知，合计费用未知"));
        }
    }
    parts.join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merged_selection_counts_actual_uploads_and_distinguishes_speech_from_request_duration() {
        let video = json!({"id":"v", "origin":"智能体 · 导演", "status":"draft", "input":{
            "provider":"dreamina", "kind":"video", "trackId":"a", "mode":"animatic", "duration":15, "assetIds":["movie"]}});
        let speech = json!({"id":"s", "origin":"window", "status":"draft", "input":{
            "provider":"dreamina", "kind":"audio", "trackId":"b", "mode":"tts", "duration":12}});
        let skipped = json!({"id":"skip"});
        let jobs = selection(&[&speech, &skipped, &video], &[json!("v"), json!("s"), json!("gone")]);
        assert_eq!(jobs, [&speech, &video]);
        assert_eq!(origin(jobs[0]), "本人");
        assert_eq!(origin(jobs[1]), "智能体 · 导演");
        let text = summary("upload", &jobs);
        assert!(text.contains("上传 1 份原件") && text.contains("15 秒") && text.contains("1 项时长由服务决定"));
        assert!(text.contains("2 项费用未知"));
    }

    #[test]
    fn stale_and_partial_quotes_never_read_as_a_zero_credit_total() {
        let mut job = json!({"status":"draft", "remote":{"draftVersion":"1", "ceiling":"70"},
            "input":{"provider":"dreamina", "kind":"image", "assetIds":["one"]}});
        assert_eq!(upload_count(&job), 0);
        assert!(cost(&job).unwrap().contains("未知"));
        job["status"] = json!("quoted");
        let missing = job.clone();
        job["quote"] = json!("上限 70 积分");
        let partial = summary("pay", &[&job, &missing]);
        assert!(partial.contains("已知上限小计 70 积分") && partial.contains("合计费用未知"));
        assert!(summary("pay", &[&job, &job]).contains("合计上限 140 积分"));
        job["remote"]["ceiling"] = json!("0");
        job["quote"] = json!("上限 0 积分");
        assert!(summary("pay", &[&job]).contains("合计上限 0 积分"));
    }
}
