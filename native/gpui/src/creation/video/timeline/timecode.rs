//! Milliseconds follow elapsed time. Colon-separated frames use non-drop numbering.
use super::*;
use gpui_base::input::InputEvent;

const SEARCH: &str = "video-clip-search";
const FIELD: &str = "video-time";
const FORMAT: &str = "请输入帧号、HH:MM:SS.mmm 或非丢帧时间码 HH:MM:SS:FF";

pub(in crate::creation::video) struct Clock { num: i128, den: i128 }

impl Clock {
    pub(in crate::creation::video) fn new(seq: &Value) -> Self {
        Self { num: frame(&seq["fps"]) as i128, den: frame(&seq["fpsDen"]).max(1) as i128 }
    }

    fn nominal(&self) -> i128 { ((self.num + self.den / 2) / self.den).max(1) }

    fn hms(s: i128) -> String { format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) }

    pub(in crate::creation::video) fn non_drop(&self, at: i64) -> String {
        let nominal = self.nominal();
        let at = at as i128;
        let digits = if nominal > 100 { 3 } else { 2 };
        format!("{}:{:0digits$}", Self::hms(at / nominal), at % nominal)
    }

    fn display(&self, at: i64) -> (String, String) {
        let ms = (at as i128 * self.den * 1000 + self.num / 2) / self.num;
        (format!("{}.{:03}", Self::hms(ms / 1000), ms % 1000), self.non_drop(at))
    }

    fn parse(&self, raw: &str) -> Option<i64> {
        let raw = raw.trim();
        if !raw.contains(':') { return raw.parse().ok(); }
        let digits = |s: &str| {
            if !s.bytes().all(|b| b.is_ascii_digit()) { return None; }
            s.parse::<u64>().ok().map(i128::from)
        };
        let (h, rest) = raw.split_once(':')?;
        let (m, rest) = rest.split_once(':')?;
        let (s, sub) = rest.split_once(['.', ':'])?;
        if h.len() < 2 || m.len() != 2 || s.len() != 2 { return None; }
        let (minutes, seconds) = (digits(m)?, digits(s)?);
        if minutes >= 60 || seconds >= 60 { return None; }
        let total = (digits(h)? * 60 + minutes) * 60 + seconds;
        let part = digits(sub)?;
        let at = if rest.contains('.') {
            if sub.len() != 3 { return None; }
            let ticks = (total * 1000 + part).checked_mul(self.num)?;
            (ticks + self.den * 500) / (self.den * 1000)
        } else {
            if sub.len() < 2 || part >= self.nominal() { return None; }
            total.checked_mul(self.nominal())? + part
        };
        i64::try_from(at).ok()
    }
}

impl CreationPanel {
    fn seek_input(&mut self, cx: &mut Context<Self>) {
        let Some(seq) = self.sequence() else { return };
        match Clock::new(seq).parse(&self.value(FIELD, cx)) {
            Some(at) => {
                if self.error.as_deref() == Some(FORMAT) { self.error = None; }
                self.timeline_seek(at);
            }
            None => self.error = Some(FORMAT.into()),
        }
    }

    fn seek_clip(&mut self, cx: &mut Context<Self>) {
        let query = self.value(SEARCH, cx).trim().to_lowercase();
        if query.is_empty() { return; }
        let Some(seq) = self.sequence() else { return };
        let assets: BTreeMap<_, _> = rows(&self.data["project"]["assets"]).iter().map(|a| (id(a), a)).collect();
        let mut matches = Vec::new();
        for lane in rows(&seq["tracks"]) {
            for block in blocks(lane) {
                let asset = assets.get(label(&block["assetId"])).copied();
                if clip_name(block, asset, lane).to_lowercase().contains(&query) {
                    matches.push((start(block), id(if ai(block) { block } else { lane }), id(block)));
                }
            }
        }
        matches.sort_by_key(|m| m.0);
        if matches.is_empty() {
            self.notice = Some("当前时间线没有匹配的片段".into());
            return;
        }
        let picked = rows(&self.form[CLIPS]["ids"]).first().and_then(Value::as_str);
        let next = matches.iter().position(|&(at, track, key)| at == self.video.cursor && track == self.video.track && Some(key) == picked)
            .map_or_else(|| matches.partition_point(|m| m.0 < self.video.cursor), |i| i + 1);
        let (at, track, key) = matches[next % matches.len()];
        let (track, key) = (track.to_owned(), key.to_owned());
        self.video.track = track;
        self.video.desk.active_row = None;
        self.form[CLIPS]["ids"] = json!([key]);
        self.notice = None;
        self.timeline_seek(at);
    }

    fn seek_field(&mut self, key: &'static str, title: &str, initial: &str, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let new = !self.fields.contains_key(key);
        let field = self.field(key, title, initial, window, cx).w(px(168.));
        if new {
            cx.subscribe_in(&self.fields[key], window, move |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { shift: false, secondary: false })
                    && this.ready() && !this.settings_composing(window, cx) {
                    if key == SEARCH { this.seek_clip(cx); } else { this.seek_input(cx); }
                    cx.notify();
                }
            }).detach();
        }
        field
    }

    pub(super) fn timecode_controls(&mut self, seq: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let at = self.video.cursor;
        let (elapsed, ndf) = Clock::new(seq).display(at);
        let field = self.seek_field(FIELD, "帧号或时间码", "0", window, cx);
        let search = self.seek_field(SEARCH, "片段名称", "", window, cx);
        style::actions().min_w_0().max_w_full()
            .child(search).child(self.action("video-find-clip", "查找下一个", window, cx, Self::seek_clip))
            .child(div().flex().flex_col().text_size(type_px(15.)).line_height(px(21.))
                .child(format!("{elapsed} · 第 {at} 帧"))
                .child(div().text_color(rgb(self.palette.colors().muted)).child(format!("非丢帧 {ndf}"))))
            .child(field).child(self.action("video-seek", "定位", window, cx, Self::seek_input).px_2())
    }
}

#[cfg(test)]
#[test]
fn elapsed_time_and_non_drop_labels_round_trip_fractional_rates() {
    let clock = Clock::new(&json!({"fps":30000,"fpsDen":1001}));
    assert_eq!(clock.parse("01:00:00.000"), Some(107892));
    assert_eq!(clock.parse("01:00:00:00"), Some(108000));
    assert_eq!(clock.display(108000), ("01:00:03.600".to_owned(), "01:00:00:00".to_owned()));
    assert_eq!(clock.parse(" 108000 "), Some(108000));
    for bad in ["00:00:00:30", "01:60:00.000", "00:00:60:00", "00:00:00.01"] {
        assert_eq!(clock.parse(bad), None);
    }
    for fps in [24000, 30000, 60000, 120000] {
        let clock = Clock::new(&json!({"fps":fps,"fpsDen":1001}));
        for at in [0, 1, 119, 1800, 107892, 99999999] {
            let (ms, ndf) = clock.display(at);
            assert_eq!(clock.parse(&ms), Some(at));
            assert_eq!(clock.parse(&ndf), Some(at));
        }
    }
}
