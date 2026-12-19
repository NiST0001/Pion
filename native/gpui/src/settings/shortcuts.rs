//! Shared keyboard catalogue. Printable bindings are resolved by their focused owner only.
use crate::p4_preferences::PreferencesPanel;
use gpui::{App, Keystroke, WeakEntity, Window};
use std::{cell::RefCell, collections::BTreeMap};

pub type Bindings = BTreeMap<String, String>;
pub const GROUPS: &[(&str, &[(&str, &str)])] = &[
    (
        "工作区与对话",
        &[
            ("f12", "打开或关闭画面参数"),
            ("ctrl-shift-f9", "最小化窗口"),
            ("ctrl-shift-f10", "最大化或还原窗口"),
            ("ctrl-tab", "切换对话模式"),
            ("tab", "下一页签 / 排队 / 补全 / 缩进"),
            ("shift-tab", "上一页签 / 反向遍历 / 减少缩进"),
            ("enter", "发送 / 确认 / 打开"),
            ("shift-enter", "输入框换行"),
            ("escape", "取消 / 关闭 / 返回"),
            ("ctrl-1", "页签 1 / 文件列表"),
            ("ctrl-2", "页签 2 / 文件网格"),
            ("ctrl-3", "页签 3 / 文件分栏"),
            ("ctrl-4", "页签 4 / 文件详情"),
            ("ctrl-5", "页签 5"),
            ("ctrl-6", "页签 6"),
            ("ctrl-7", "页签 7"),
            ("ctrl-8", "页签 8"),
            ("ctrl-9", "页签 9"),
            ("n", "关键词下一处 / 时间线吸附"),
            ("shift-n", "关键词上一处"),
        ],
    ),
    (
        "编辑与终端",
        &[
            ("ctrl-a", if cfg!(target_os = "macos") { "移至行首 / 全选文件" } else { "全选" }),
            ("ctrl-c", "复制 / 终端中断"),
            ("ctrl-x", "剪切"),
            ("ctrl-v", "粘贴"),
            ("ctrl-shift-c", "终端复制 / 复制文件路径"),
            ("ctrl-shift-v", "终端粘贴"),
            ("ctrl-z", if cfg!(target_os = "macos") { "文件与创作撤销" } else { "撤销" }),
            ("ctrl-y", if cfg!(target_os = "macos") { "创作重做" } else { "重做" }),
            ("ctrl-shift-z", "文件与创作重做"),
            ("ctrl-f", if cfg!(target_os = "macos") { "查找文件" } else { "查找" }),
            ("ctrl-h", if cfg!(target_os = "macos") { "显示隐藏文件" } else { "替换 / 显示隐藏文件" }),
            #[cfg(not(target_os = "macos"))]
            ("ctrl-[", "减少缩进"),
            #[cfg(not(target_os = "macos"))]
            ("ctrl-]", "增加缩进"),
            #[cfg(not(target_os = "macos"))]
            ("ctrl-.", "代码操作"),
            ("backspace", "向前删除 / 上级目录 / 移除片段"),
            ("delete", "向后删除 / 回收站 / 波纹删除 / 清除参数"),
            ("shift-backspace", "向前删除（备用）"),
            ("shift-delete", "删除文字 / 永久删除文件"),
            ("ctrl-backspace", if cfg!(target_os = "macos") { "向前删除（备用）" } else { "删除至词首" }),
            #[cfg(not(target_os = "macos"))]
            ("ctrl-delete", "删除至词尾"),
            ("alt-backspace", "删除至词首（备用）"),
            ("alt-delete", "删除至词尾（备用）"),
        ],
    ),
    #[cfg(target_os = "macos")]
    (
        "Mac 编辑",
        &[
            ("cmd-a", "全选"),
            ("cmd-c", "复制 / 终端复制"),
            ("cmd-x", "剪切"),
            ("cmd-v", "粘贴 / 终端粘贴"),
            ("cmd-z", "撤销"),
            ("shift-cmd-z", "重做"),
            ("cmd-f", "查找"),
            ("shift-cmd-f", "替换"),
            ("cmd-enter", "确认输入"),
            ("cmd-[", "减少缩进"),
            ("cmd-]", "增加缩进"),
            ("cmd-.", "代码操作"),
            ("cmd-backspace", "删除至行首"),
            ("cmd-delete", "删除至行尾"),
            ("cmd-left", "行首"),
            ("cmd-right", "行尾"),
            ("cmd-up", "文首"),
            ("cmd-down", "文尾"),
            ("shift-cmd-left", "选至行首"),
            ("shift-cmd-right", "选至行尾"),
            ("shift-cmd-up", "选至文首"),
            ("shift-cmd-down", "选至文尾"),
            ("alt-cmd-up", "上方添加光标"),
            ("alt-cmd-down", "下方添加光标"),
        ],
    ),
    (
        "导航与选择",
        &[
            ("up", "上移 / 上一条输入 / 上一轨"),
            ("down", "下移 / 下一条输入 / 下一轨"),
            ("left", "左移 / 上一帧"),
            ("right", "右移 / 下一帧"),
            ("home", "行首 / 起点 / 最小值"),
            ("end", "行尾 / 终点 / 最大值"),
            ("pageup", "向上翻页"),
            ("pagedown", "向下翻页"),
            #[cfg(not(target_os = "macos"))]
            ("ctrl-home", "文首"),
            #[cfg(not(target_os = "macos"))]
            ("ctrl-end", "文尾"),
            #[cfg(not(target_os = "macos"))]
            ("ctrl-left", "上一词"),
            #[cfg(not(target_os = "macos"))]
            ("ctrl-right", "下一词"),
            ("shift-up", "向上选取"),
            ("shift-down", "向下选取"),
            ("shift-left", "向左选取 / 后退一秒"),
            ("shift-right", "向右选取 / 前进一秒"),
            ("shift-home", "选至行首"),
            ("shift-end", "选至行尾"),
            #[cfg(not(target_os = "macos"))]
            ("ctrl-shift-home", "选至文首"),
            #[cfg(not(target_os = "macos"))]
            ("ctrl-shift-end", "选至文尾"),
            #[cfg(not(target_os = "macos"))]
            ("ctrl-shift-left", "选至上一词"),
            #[cfg(not(target_os = "macos"))]
            ("ctrl-shift-right", "选至下一词"),
            ("alt-shift-left", "选至上一词（备用）"),
            ("alt-shift-right", "选至下一词（备用）"),
            #[cfg(not(target_os = "macos"))]
            ("ctrl-alt-up", "上方添加光标"),
            #[cfg(not(target_os = "macos"))]
            ("ctrl-alt-down", "下方添加光标"),
            ("alt-shift-up", if cfg!(target_os = "linux") { "上方添加光标 / 向上分栏" } else { "向上分栏" }),
            ("alt-shift-down", if cfg!(target_os = "linux") { "下方添加光标 / 向下分栏" } else { "向下分栏" }),
        ],
    ),
    (
        "文件管理",
        &[
            ("ctrl-l", "编辑路径"),
            ("ctrl-d", "收藏目录"),
            ("ctrl-n", "新建文件"),
            ("ctrl-shift-n", "新建文件夹"),
            ("ctrl-i", "属性"),
            ("ctrl-shift-f", "筛选"),
            ("f2", "重命名文件或素材"),
            ("f3", "放大预览"),
            ("f5", "刷新目录"),
            ("shift-f10", "文件或会话菜单"),
            ("menu", "会话菜单键"),
            ("contextmenu", "会话菜单键（备用）"),
            ("ctrl-enter", "确认选择 / 保存表单"),
            ("ctrl-space", "切换文件选中"),
            ("alt-left", "后退"),
            ("alt-right", "前进"),
            ("alt-up", "上级目录"),
            ("ctrl-=", "放大视图"),
            ("ctrl-shift-=", "放大视图（备用）"),
            ("ctrl--", "缩小视图"),
            ("ctrl-0", "重置视图"),
        ],
    ),
    (
        "创作与预览",
        &[
            ("space", "文件预览 / 播放或暂停"),
            ("f", "聚焦节点"),
            ("0", "适配画布或时间线"),
            ("-", "缩小"),
            ("=", "放大"),
            ("shift-=", "放大（备用）"),
            ("ctrl-s", "保存工程"),
            ("ctrl-b", "分割片段"),
            ("s", "分割片段（备用）"),
            ("i", "设入点"),
            ("o", "设出点"),
            ("alt-x", "清除入出点"),
            ("v", "选择工具"),
            ("a", "选择工具（备用）"),
            ("c", "裁减工具"),
            ("b", "裁减工具（备用）"),
            ("x", "波纹裁减工具"),
            (",", "片段前移一帧"),
            (".", "片段后移一帧"),
            ("q", "波纹 −1 帧"),
            ("w", "波纹 +1 帧"),
            ("e", "滚动 −1 帧"),
            ("r", "滚动 +1 帧"),
            ("shift-z", "滑移 −1 帧"),
            ("shift-x", "滑移 +1 帧"),
            ("shift-c", "滑动 −1 帧"),
            ("shift-v", "滑动 +1 帧"),
        ],
    ),
];

type Save = Box<dyn Fn(&Bindings) -> Result<(), String>>;
#[derive(Default)]
struct Keymap {
    bindings: Bindings,
    save: Option<Save>,
    recording: Option<(WeakEntity<PreferencesPanel>, &'static str)>,
}
thread_local! { static MAP: RefCell<Keymap> = RefCell::default(); }

pub fn install(bindings: Bindings, save: impl Fn(&Bindings) -> Result<(), String> + 'static) {
    MAP.replace(Keymap {
        bindings,
        save: Some(Box::new(save)),
        recording: None,
    });
    #[cfg(target_os = "linux")]
    gpui_linux::set_keymap(|key| {
        if let Some(mapped) = global_key(key) { *key = mapped; }
    });
}

/// Wayland translates at offer dispatch; the other desktop hosts use GPUI's input events.
pub fn global_key(key: &Keystroke) -> Option<Keystroke> {
    MAP.with_borrow(|map| {
        if map.recording.is_some() || map.bindings.is_empty() { return None; }
        translate(&map.bindings, key, false)
    })
}

fn name(key: &Keystroke) -> String {
    let m = key.modifiers;
    let mut s = String::new();
    for (on, prefix) in [
        (m.control, "ctrl-"),
        (m.alt, "alt-"),
        (m.shift || key.key == "+", "shift-"),
        (m.platform, "cmd-"),
        (m.function, "fn-"),
    ] {
        if on {
            s.push_str(prefix);
        }
    }
    s.push_str(if key.key == "+" { "=" } else { &key.key });
    s.make_ascii_lowercase();
    s
}
fn local(id: &str) -> bool {
    let base = id.strip_prefix("shift-").unwrap_or(id);
    base.chars().count() == 1 || base == "space"
}
fn translate(bindings: &Bindings, key: &Keystroke, printable: bool) -> Option<Keystroke> {
    let pressed = name(key);
    // Preferences may also contain bindings for another desktop's catalogue.
    let known = |id: &str| GROUPS.iter().flat_map(|(_, rows)| *rows)
        .find(|&&(key, _)| key == id).map(|&(key, _)| key);
    if let Some(default) = bindings.iter()
        .filter(|(id, value)| **value == pressed && local(id) == printable)
        .find_map(|(id, _)| known(id))
    {
        return Keystroke::parse(default).ok();
    }
    if local(&pressed) == printable && bindings.contains_key(&pressed) && known(&pressed).is_some() {
        return Some(Keystroke {
            key: "unbound".into(),
            key_char: None,
            modifiers: Default::default(),
        });
    }
    None
}
pub fn local_key(key: &Keystroke) -> Keystroke {
    MAP.with_borrow(|map| {
        (!map.bindings.is_empty())
            .then(|| translate(&map.bindings, key, true))
            .flatten()
    })
    .unwrap_or_else(|| key.clone())
}
pub fn local_event(event: &gpui::KeyDownEvent) -> gpui::KeyDownEvent {
    gpui::KeyDownEvent {
        keystroke: local_key(&event.keystroke),
        ..event.clone()
    }
}
pub fn snapshot() -> (Bindings, Option<&'static str>) {
    MAP.with_borrow(|map| (map.bindings.clone(), map.recording.as_ref().map(|r| r.1)))
}
pub(crate) fn record(owner: WeakEntity<PreferencesPanel>, id: &'static str) {
    MAP.with_borrow_mut(|map| map.recording = Some((owner, id)));
}
pub(crate) fn cancel(owner: WeakEntity<PreferencesPanel>) {
    MAP.with_borrow_mut(|map| {
        if map.recording.as_ref().is_some_and(|r| r.0 == owner) {
            map.recording = None;
        }
    });
}
pub(crate) fn change(id: Option<&str>, value: Option<String>) -> Result<(), String> {
    MAP.with_borrow_mut(|map| {
        let mut next = map.bindings.clone();
        if let Some(id) = id {
            let value = value.unwrap_or_else(|| id.into());
            if !local(id) && local(&value) {
                return Err("请选择组合键或功能键，保留正常文字输入。".into());
            }
            if let Some((_, label)) =
                GROUPS
                    .iter()
                    .flat_map(|(_, rows)| *rows)
                    .find(|&&(other, _)| {
                        other != id
                            && (next.get(other).map_or(other, String::as_str) == value
                                || (other == value && local(id) != local(other)))
                    })
            {
                return Err(format!("该按键已分配给「{label}」，请选择其他按键。"));
            }
            if id == value {
                next.remove(id);
            } else {
                next.insert(id.into(), value);
            }
        } else {
            next.clear();
        }
        if let Some(save) = &map.save {
            save(&next)?;
        }
        map.bindings = next;
        Ok(())
    })
}
pub fn capture(key: &Keystroke, window: &mut Window, cx: &mut App) -> bool {
    // GPUI synthesizes a keystroke for a modifier released on its own. The
    // desktop remapper needs an actual KeyDown packet for the recorded chord.
    if matches!(key.key.as_str(), "control" | "alt" | "shift" | "platform" | "function") {
        return false;
    }
    let Some((owner, id)) = MAP.with_borrow_mut(|map| map.recording.take()) else {
        return false;
    };
    let Ok(accepted) = owner.update(cx, |panel, cx| {
        if !panel.shortcut_focus.is_focused(window) {
            return false;
        }
        let value = name(key);
        panel.shortcut_error = if value == "escape" {
            None
        } else {
            change(Some(id), Some(value)).err().map(|e| (id, e))
        };
        cx.notify();
        true
    }) else {
        return false;
    };
    accepted
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shortcut_catalog_roundtrips_and_keeps_printable_keys_local() {
        let mut seen = std::collections::HashSet::new();
        for &(id, _) in GROUPS.iter().flat_map(|(_, rows)| *rows) {
            assert!(seen.insert(id));
            assert_eq!(name(&Keystroke::parse(id).unwrap()), id);
        }
        change(Some("f12"), Some("ctrl-k".into())).unwrap();
        assert!(change(Some("enter"), Some("ctrl-k".into())).is_err());
        assert!(change(Some("enter"), Some("g".into())).is_err());
        change(Some("n"), Some("g".into())).unwrap();
        let (bindings, _) = snapshot();
        let mapped =
            |s, local| translate(&bindings, &Keystroke::parse(s).unwrap(), local).map(|k| name(&k));
        assert_eq!(mapped("ctrl-k", false).as_deref(), Some("f12"));
        assert_eq!(mapped("f12", false).as_deref(), Some("unbound"));
        assert_eq!(mapped("g", false), None);
        assert_eq!(mapped("g", true).as_deref(), Some("n"));
        let mut shared = bindings.clone();
        shared.insert("cmd-other".into(), "ctrl-k".into());
        assert_eq!(translate(&shared, &Keystroke::parse("ctrl-k").unwrap(), false).unwrap().key, "f12");
        assert!(translate(&shared, &Keystroke::parse("cmd-other").unwrap(), false).is_none());
        assert!(global_key(&Keystroke::parse("g").unwrap()).is_none());
        change(Some("ctrl-v"), Some("ctrl-p".into())).unwrap();
        assert_eq!(name(&global_key(&Keystroke::parse("ctrl-p").unwrap()).unwrap()), "ctrl-v");
        assert_eq!(name(&global_key(&Keystroke::parse("ctrl-v").unwrap()).unwrap()), "unbound");
        assert!(global_key(&Keystroke::parse("fn-ctrl-p").unwrap()).is_none());
        #[cfg(target_os = "macos")]
        {
            assert!(change(Some("cmd-v"), Some("cmd-left".into())).is_err());
            change(Some("cmd-v"), Some("cmd-p".into())).unwrap();
            assert_eq!(name(&global_key(&Keystroke::parse("cmd-p").unwrap()).unwrap()), "cmd-v");
        }
        change(Some("ctrl-enter"), Some("ctrl-j".into())).unwrap();
        change(Some("enter"), Some("ctrl-enter".into())).unwrap();
        assert!(change(Some("ctrl-enter"), None).is_err());
        change(None, None).unwrap();
        assert!(snapshot().0.is_empty());
    }
}
