//! Explicit focused-view selection copy. No OS clipboard reads or terminal events.
use gpui::{App,ClipboardItem,Window};
use gpui_base::TextSelection;

pub fn copy_selected(window:&mut Window,cx:&mut App)->bool {
    let text=TextSelection::selected_text(window,cx);
    if text.is_empty(){return false;}
    cx.write_to_clipboard(ClipboardItem::new_string(text));
    true
}
