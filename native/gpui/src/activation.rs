/// GPUI dispatches Click by its down button; a different up button can end
/// that gesture. Never turn a secondary release into a primary action.
pub fn primary_activation(event: &gpui::ClickEvent) -> bool {
    match event {
        gpui::ClickEvent::Keyboard(_) | gpui::ClickEvent::Touch(_) => true,
        gpui::ClickEvent::Mouse(click) => click.down.button == gpui::MouseButton::Left
            && click.up.button == gpui::MouseButton::Left,
    }
}
