//! GPUI routes bindings before raw key events. Keep the original packet's repeat
//! and character-input flags when translating a desktop shortcut.
use super::RootView;
use gpui::{App, Context, Div, Entity, Focusable, Global, InputPreference, KeyDownEvent, Keystroke,
    KeystrokeEvent, PlatformInput, Stateful, WeakEntity, WeakFocusHandle, Window, prelude::*};
use gpui_base::{Root, RootPlugin, input::TextareaState};
use std::{cell::Cell, collections::HashMap};

enum Route { Shortcut(Keystroke), Paste }

#[derive(Default)]
struct Keys {
    pending: Cell<Option<Route>>,
    translated: Cell<bool>,
    editors: HashMap<WeakEntity<TextareaState>, WeakFocusHandle>,
}
impl Global for Keys {}

pub(super) fn install(cx: &mut App) {
    cx.set_global(Keys::default());
    Root::register_plugin(cx, |_, _| RawKeys);
    // Focus changes synchronously, while InputEvent::Focus arrives after draw.
    // Resolve the live window focus even on the first paste after switching editors.
    cx.observe_new::<TextareaState>(|state, _, cx| {
        let input = cx.weak_entity();
        let focus = state.focus_handle(cx).downgrade();
        cx.global_mut::<Keys>().editors.insert(input.clone(), focus);
        cx.on_release(move |_, cx| { cx.global_mut::<Keys>().editors.remove(&input); }).detach();
    }).detach();
}

pub(super) fn editor(window: &Window, cx: &App) -> Option<Entity<TextareaState>> {
    let focused = window.focused(cx)?;
    cx.global::<Keys>().editors.iter().find(|(_, handle)| **handle == focused)?.0.upgrade()
}

pub(super) fn remap(event: &KeystrokeEvent, root: &Entity<RootView>, window: &mut Window, cx: &mut App) -> bool {
    let keys = cx.global::<Keys>();
    // Bare modifier releases are also intercepted, but have no KeyDown packet.
    keys.pending.set(None);
    if keys.translated.get() || event.input_preference == InputPreference::CharacterInput { return false; }
    let Some(keystroke) = pion_native_dev::shortcuts::global_key(&event.keystroke) else { return false; };
    if event.context_stack.iter().any(|context| context.contains("Root")) {
        // GPUI finishes an intercepted binding with raw capture on the Root.
        keys.pending.set(Some(Route::Shortcut(keystroke)));
    } else if !super::is_chat_mode_chord(&keystroke) {
        // Same no-focus bridge as the workspace: no repeat bit, no mode switch.
        root.update(cx, |root, cx| root.key(&KeyDownEvent {
            keystroke, is_held: false, prefer_character_input: false,
        }, window, cx));
    }
    window.prevent_default();
    cx.stop_propagation();
    true
}

fn paste_chord(key: &Keystroke) -> bool {
    let m = key.modifiers;
    key.key == "v" && !m.alt && !m.function && !m.shift
        && ((m.control && !m.platform) || (cfg!(target_os = "macos") && m.platform && !m.control))
}

pub(super) fn capture_paste(event: &KeystrokeEvent, root: &Entity<RootView>, window: &mut Window, cx: &mut App) -> bool {
    if event.input_preference == InputPreference::CharacterInput || !paste_chord(&event.keystroke)
        || root.read(cx).backend.is_none() || !root.read(cx).content.read(cx).owns_text_focus(window, cx) { return false; }
    cx.global::<Keys>().pending.set(Some(Route::Paste));
    window.prevent_default();
    cx.stop_propagation();
    true
}

#[test]
fn paste_resolves_the_current_editor_before_focus_events_are_flushed() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        install(cx);
        let win = cx.open_window(gpui::WindowOptions::default(), |_, cx| cx.new(|_| RawKeys)).unwrap();
        let inputs = win.update(cx, |_, window, cx| {
            [0, 1].map(|_| cx.new(|cx| TextareaState::new(window, cx)))
        }).unwrap();
        cx.to_async().spawn(async move |cx| cx.update(|cx| {
            win.update(cx, |_, window, cx| {
                for input in [&inputs[0], &inputs[1], &inputs[0]] {
                    window.focus(&input.focus_handle(cx), cx);
                    assert_eq!(editor(window, cx).as_ref(), Some(input));
                }
                window.blur(cx);
                assert!(editor(window, cx).is_none());
            }).unwrap();
            cx.quit();
        })).detach();
    });
}

#[test]
fn composer_paste_excludes_terminal_and_mixed_modifiers() {
    let paste = |key| paste_chord(&Keystroke::parse(key).unwrap());
    assert!(paste("ctrl-v"));
    assert_eq!(paste("cmd-v"), cfg!(target_os = "macos"));
    for key in ["ctrl-shift-v", "ctrl-cmd-v", "alt-ctrl-v", "fn-cmd-v", "v"] {
        assert!(!paste(key));
    }
}

struct RawKeys;
impl Render for RawKeys {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement { gpui::Empty }
}
impl RootPlugin for RawKeys {
    fn style(&self, surface: &mut Stateful<Div>, _: &mut Window, _: &mut App) {
        surface.interactivity().capture_key_down(|event, window, cx| {
            let Some(route) = cx.global::<Keys>().pending.take() else { return; };
            match route {
                Route::Shortcut(keystroke) => {
                    cx.global::<Keys>().translated.set(true);
                    window.dispatch_event(PlatformInput::KeyDown(KeyDownEvent { keystroke, ..event.clone() }), cx);
                    cx.global::<Keys>().translated.set(false);
                }
                Route::Paste => if !event.is_held && let Some(root) = RootView::for_window(window, cx) {
                    root.update(cx, |root, cx| root.desktop_paste(window, cx));
                },
            }
            window.prevent_default();
            cx.stop_propagation();
        });
        surface.interactivity().capture_key_up(|event, window, cx| {
            let keys = cx.global::<Keys>();
            if keys.translated.get() || RootView::for_window(window, cx).is_none() { return; }
            let Some(keystroke) = pion_native_dev::shortcuts::global_key(&event.keystroke) else { return; };
            keys.translated.set(true);
            window.dispatch_event(PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke }), cx);
            cx.global::<Keys>().translated.set(false);
            window.prevent_default();
            cx.stop_propagation();
        });
    }
}
