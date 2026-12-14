//! Local Appearance editor. Only an explicit save crosses into the window's Store.
use super::{
    Config, Direction, Frame, MAX_SPEED, MIN_SPEED, Playback, Player, Stage,
    paint::{Surface, artwork},
};
use crate::{
    controls::appearance::Section,
    controls::slider::{Edit, Rail, SliderInput, drag_value},
    p4_models::panel_style as style,
    theme::{NativePalette, SIGNAL_ORANGE},
    workbench_controls::button,
};
use gpui::{
    Bounds, Context, ElementId, Entity, EventEmitter, FontWeight, Pixels, Render, Window, canvas, div, fill, point,
    prelude::*, px, rgb, size,
};
use gpui_base::Button;
use pion_ui::ValueRange;
use std::time::Instant;

const SPEED: ValueRange = ValueRange { min: MIN_SPEED, max: MAX_SPEED, step: 0.05 };

// Keep frame notifications on the canvas entity rather than the settings form.
struct Preview {
    started: Instant,
    player: Player,
    config: Config,
    single: bool,
    running: bool,
    contrast: bool,
}

impl Render for Preview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let quiet = cx.reduce_motion() || self.contrast;
        let animate = !quiet && self.running && window.is_visible() && window.is_window_active();
        let config = self.config;
        let frame = if quiet {
            Frame { stage: Stage::Hold, direction: config.clips[1].direction, progress: 0. }
        } else if animate {
            let mode = if self.single { Playback::Single } else { Playback::Sequence };
            self.player
                .advance(cx.background_executor().now().duration_since(self.started), config, mode)
                .expect("preview clips loop")
        } else {
            self.player.last = None;
            self.player.still(config)
        };
        let stage = frame.stage;
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .child(artwork(frame, Surface::Preview { animate }))
            .when(!quiet, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(10.))
                        .left(px(14.))
                        .right(px(14.))
                        .flex()
                        .justify_between()
                        .text_size(px(16.))
                        .text_color(rgb(0xdad8da))
                        .child(format!("0{}  {}", stage as usize + 1, stage.title()))
                        .child(format!("{:.2} s", stage.duration(config))),
                )
            })
    }
}

pub(crate) struct Editor {
    section: Section,
    draft: Config,
    saved: Config,
    stage: Stage,
    rail: Rail,
    duration: Rail,
    drag: Option<(Bounds<Pixels>, f32, bool)>,
    preview: Entity<Preview>,
    single: bool,
    paused: bool,
    enabled: bool,
    palette: NativePalette,
    notice: Option<String>,
}

impl EventEmitter<Config> for Editor {}

impl Editor {
    pub(crate) fn new(config: Config, cx: &mut Context<Self>) -> Self {
        let preview = cx.new(|cx| Preview {
            started: cx.background_executor().now(),
            player: Player::new(Stage::Gather),
            config,
            single: false,
            running: false,
            contrast: false,
        });
        Self {
            section: Section::new(false),
            draft: config,
            saved: config,
            stage: Stage::Gather,
            rail: Rail::new(SPEED, config.clips[0].speed, cx),
            duration: Rail::new(super::LENGTH, config.clips[0].seconds as f32, cx),
            drag: None,
            preview,
            single: false,
            paused: false,
            enabled: false,
            palette: NativePalette::default(),
            notice: None,
        }
    }

    pub(crate) fn sync(&mut self, enabled: bool, palette: NativePalette, cx: &mut Context<Self>) {
        if (self.enabled, self.palette) == (enabled, palette) {
            return;
        }
        self.enabled = enabled;
        self.palette = palette;
        if !enabled {
            self.slide(SliderInput::Cancel, cx);
        }
        self.update_preview(false, cx);
    }

    pub(crate) fn saved(&mut self, result: Result<(), String>, persisted: bool, cx: &mut Context<Self>) {
        self.notice = Some(match result {
            Ok(()) => {
                self.saved = self.draft;
                if persisted { "已保存，下次启动生效".into() } else { "已应用到本窗口".into() }
            }
            Err(message) => format!("保存失败：{message}"),
        });
        cx.notify();
    }

    fn update_preview(&self, restart: bool, cx: &mut Context<Self>) {
        self.preview.update(cx, |preview, cx| {
            preview.config = self.draft;
            preview.single = self.single;
            preview.running = self.enabled && self.section.open() && !self.paused;
            preview.contrast = self.palette == NativePalette::Contrast;
            if restart {
                preview.player = Player::new(if self.single { self.stage } else { Stage::Gather });
            } else if !preview.running {
                preview.player.last = None;
            }
            cx.notify();
        });
        cx.notify();
    }

    fn play(&mut self, stage: Option<Stage>, cx: &mut Context<Self>) {
        if let Some(stage) = stage {
            self.stage = stage;
        }
        self.single = stage.is_some();
        self.paused = false;
        self.update_preview(true, cx);
    }

    fn adjust(&mut self, duration: bool, value: f32, cx: &mut Context<Self>) {
        let clip = &mut self.draft.clips[self.stage as usize];
        if duration { clip.seconds = f64::from(value); } else { clip.speed = value; }
        self.notice = None;
        let restart = !self.single && self.preview.read(cx).player.stage != self.stage;
        self.single = true;
        self.paused = false;
        self.update_preview(restart, cx);
    }

    pub(crate) fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub(crate) fn slide(&mut self, input: SliderInput, cx: &mut Context<Self>) -> bool {
        let Some((bounds, initial, duration)) = self.drag else {
            return false;
        };
        let speed = match input {
            SliderInput::Preview(x) | SliderInput::Release(x) => drag_value(if duration { super::LENGTH } else { SPEED }, bounds, x).unwrap_or(initial),
            SliderInput::Cancel => {
                self.drag = None;
                self.adjust(duration, initial, cx);
                return true;
            }
        };
        if !matches!(input, SliderInput::Preview(_)) {
            self.drag = None;
        }
        self.adjust(duration, speed, cx);
        true
    }

    fn chip(
        &self,
        id: impl Into<ElementId>,
        title: &str,
        selected: bool,
        available: bool,
        click: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> style::Projected<Button> {
        let id = id.into();
        let p = self.palette;
        let enabled = self.enabled && available;
        let b = button(id.clone(), title.to_owned(), p)
            .h(px(38.))
            .min_w_0()
            .px(px(12.))
            .text_size(px(17.))
            .disabled(!enabled)
            .selected(selected)
            .when(selected, |b| {
                b.font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(p.selection_ink()))
                    .when(p == NativePalette::Contrast, |b| b.underline())
            });
        style::card_feedback(b, id, 0, enabled, 14., p, window, cx).on_click(cx.listener(move |view, _, _, cx| {
            if view.enabled && available {
                click(view, cx);
            }
        }))
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let summary = match (self.draft == self.saved, self.saved.enabled) {
            (false, _) => "有未保存的更改",
            (true, true) => "已开启",
            (true, false) => "已关闭",
        };
        let body = self.section.visible().then(|| self.controls(window, cx));
        self.section.render("appearance-opening", "启动动画", summary.into(), self.enabled, self.palette, body,
            |view, _, cx| {
                view.section.toggle(cx);
                if !view.section.open() { view.slide(SliderInput::Cancel, cx); }
                view.update_preview(false, cx);
            }, window, cx)
    }
}

impl Editor {
    fn controls(&self, window: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        let p = self.palette;
        let contrast = p == NativePalette::Contrast;
        let motion = !contrast && !cx.reduce_motion();
        let stage = self.stage;
        let clip = self.draft.clips[stage as usize];
        let title = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .child(div().text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).child("播放与预览"))
            .child(self.chip(
                "opening-enabled",
                if self.draft.enabled { "启动时播放 · 开" } else { "启动时播放 · 关" },
                self.draft.enabled,
                true,
                |view, cx| {
                    view.draft.enabled = !view.draft.enabled;
                    view.notice = None;
                    cx.notify();
                },
                window,
                cx,
            ));
        let playback = style::actions()
            .justify_center()
            .child(self.chip(
                "opening-all",
                "组合预览",
                !self.single,
                motion,
                |view, cx| view.play(None, cx),
                window,
                cx,
            ))
            .child(self.chip(
                "opening-repeat",
                "单段循环",
                self.single,
                motion,
                |view, cx| view.play(Some(view.stage), cx),
                window,
                cx,
            ))
            .child(self.chip(
                "opening-pause",
                if self.paused { "继续" } else { "暂停" },
                false,
                motion,
                |view, cx| {
                    view.paused = !view.paused;
                    view.update_preview(false, cx);
                },
                window,
                cx,
            ));
        let screen = div()
            .w(px(312.))
            .min_w_0()
            .flex_grow(1.)
            .flex()
            .flex_col()
            .gap_3()
            .child(div().w_full().h(px(276.)).overflow_hidden().child(self.preview.clone()))
            .when(motion, |d| d.child(playback));
        let mut stages = div().flex().flex_wrap().gap_2();
        for step in Stage::ALL {
            let value = self.draft.clips[step as usize];
            let selected = step == stage;
            let summary = format!("{} · {:.2}×", value.direction.title(), value.speed);
            let tab = self
                .chip(
                    ("opening-stage", step as usize),
                    step.title(),
                    selected,
                    true,
                    move |view, cx| view.play(Some(step), cx),
                    window,
                    cx,
                )
                .accessibility_label(format!("{}，{summary}", step.title()))
                .w(px(116.))
                .flex_grow(1.)
                .h(px(68.))
                .flex_col()
                .gap_1()
                .rounded(px(14.))
                .px_1()
                .text_size(px(19.))
                .child(
                    div()
                        .text_size(px(15.))
                        .text_color(rgb(if selected { p.selection_ink() } else { p.colors().muted }))
                        .child(summary),
                );
            stages = stages.child(tab);
        }
        let mut directions = div().flex().flex_col().gap_2();
        for group in Direction::ALL.chunks(3) {
            let mut row = div().flex().flex_wrap().gap_2();
            for &direction in group {
                let selected = clip.direction == direction;
                let id = ("opening-direction", 6 * stage as usize + direction as usize);
                let choice = self
                    .chip(
                        id,
                        direction.title(),
                        selected,
                        true,
                        move |view, cx| {
                            view.draft.clips[stage as usize].direction = direction;
                            view.notice = None;
                            view.play(Some(stage), cx);
                        },
                        window,
                        cx,
                    )
                    .w(px(94.))
                    .flex_grow(1.)
                    .h(px(42.))
                    .gap_2()
                    .rounded(px(14.))
                    .child(motif(direction, if selected && !contrast { SIGNAL_ORANGE } else { p.colors().text }));
                row = row.child(choice);
            }
            directions = directions.child(row);
        }
        let mut speed = div().flex().flex_col().gap_2();
        for duration in [true, false] {
            let (rail, id, label, value, reset) = if duration {
                (&self.duration, "opening-duration", "持续时间", clip.seconds as f32, Config::default().clips[stage as usize].seconds as f32)
            } else {
                (&self.rail, "opening-speed", "速度", clip.speed, 1.)
            };
            let bar = rail.render(label, value, p, self.enabled, true,
                move |view: &Self| (view.enabled && stage == view.stage).then_some(value),
                move |view, edit, cx| match edit {
                    Edit::Begin(bounds, x) => {
                        view.drag = Some((bounds, value, duration));
                        view.slide(SliderInput::Preview(x), cx);
                    }
                    Edit::Set(v) => view.adjust(duration, v, cx),
                    Edit::Reset => view.adjust(duration, reset, cx),
                }, window, cx);
            let readout = if duration { format!("{value:.2} s") }
                else { format!("{value:.2}×   ·   实际 {:.2} s", stage.duration(self.draft)) };
            speed = speed.child(div().flex().justify_between().flex_wrap().text_size(px(18.))
                .child(format!("{}{label}", stage.title()))
                .child(div().text_color(rgb(p.selection_ink())).font_weight(FontWeight::SEMIBOLD).child(readout)))
                .child(div().id(id).px(px(8.)).w_full().child(bar));
        }
        let controls = div()
            .w(px(360.))
            .min_w_0()
            .flex_grow(1.)
            .flex()
            .flex_col()
            .justify_between()
            .gap_3()
            .child(stages)
            .child(directions)
            .child(speed)
            .child(
                style::actions()
                    .justify_end()
                    .child(self.chip(
                        "opening-defaults",
                        "恢复默认",
                        false,
                        self.draft != Config::default(),
                        |view, cx| {
                            view.draft = Config::default();
                            view.notice = None;
                            view.play(None, cx);
                        },
                        window,
                        cx,
                    ))
                    .child(
                        self.chip(
                            "opening-save",
                            "保存开场",
                            false,
                            self.draft != self.saved,
                            |view, cx| cx.emit(view.draft),
                            window,
                            cx,
                        )
                        .text_color(rgb(p.selection_ink()))
                        .font_weight(FontWeight::SEMIBOLD),
                    ),
            );
        style::settings_surface(p, cx)
            .flex_none()
            .child(title)
            .child(div().w_full().min_w_0().flex().flex_wrap().gap(px(20.)).child(screen).child(controls))
            .when_some(self.notice.as_deref(), |d, notice| d.child(style::settings_hint(notice, p)))
    }
}

#[cfg(test)]
#[test]
fn preview_and_speed_rail_follow_the_edited_stage() {
    use gpui::{AnyWindowHandle, MouseButton, MouseDownEvent, PlatformInput, WindowOptions};
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let editor = cx.new(|cx| Editor::new(Config::default(), cx));
        let win = cx
            .open_window(WindowOptions::default(), |window, cx| {
                cx.new(|cx| gpui_base::Root::new(editor.clone(), window, cx))
            })
            .unwrap();
        AnyWindowHandle::from(win)
            .update(cx, |_, window, cx| {
                editor.update(cx, |view, cx| {
                    view.sync(true, NativePalette::default(), cx);
                    assert!(!view.preview.read(cx).running);
                    view.section.reveal();
                    view.play(Some(Stage::Hold), cx);
                });
                window.refresh();
                window.draw(cx).clear(cx);
                let bounds = editor.read(cx).rail.state.read(cx).bounds();
                assert!(bounds.size.width > px(0.));
                window.dispatch_event(
                    PlatformInput::MouseDown(MouseDownEvent {
                        button: MouseButton::Left,
                        position: bounds.center(),
                        click_count: 1,
                        ..Default::default()
                    }),
                    cx,
                );
                editor.update(cx, |view, cx| {
                    assert!(view.dragging());
                    assert_ne!(view.draft.clips[1].speed, 1.);
                    assert_eq!(view.preview.read(cx).config, view.draft);
                    view.slide(SliderInput::Cancel, cx);
                    assert_eq!(view.draft, Config::default());
                    view.adjust(true, 4., cx);
                    view.adjust(false, 2., cx);
                    assert_eq!(Stage::Hold.duration(view.draft), 2.);
                    view.play(None, cx);
                    assert!(!view.preview.read(cx).single);
                    assert_eq!(view.preview.read(cx).config.clips.map(|clip| clip.speed), [1., 2., 1.]);
                    assert_eq!(view.saved, Config::default());
                    view.sync(false, NativePalette::default(), cx);
                    assert!(!view.preview.read(cx).running);
                });
            })
            .unwrap();
        cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
    });
}

/// Small, grid-aligned direction marks ride the same glass as their labels.
fn motif(direction: Direction, color: u32) -> impl IntoElement {
    let rows = match direction {
        Direction::Swirl => [0x3e, 0x41, 0x5d, 0x55, 0x50, 0x4f, 0x20],
        Direction::Left => [0x08, 0x10, 0x20, 0x7f, 0x20, 0x10, 0x08],
        Direction::Right => [0x08, 0x04, 0x02, 0x7f, 0x02, 0x04, 0x08],
        Direction::Up => [0x08, 0x1c, 0x2a, 0x49, 0x08, 0x08, 0x08],
        Direction::Wings => [0x00, 0x41, 0x63, 0x36, 0x1c, 0x08, 0x00],
        Direction::Radial => [0x08, 0x22, 0x00, 0x49, 0x00, 0x22, 0x08],
    };
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let rect = style::projected_icon(bounds);
            let unit = rect.size.width / 7.;
            for (y, bits) in rows.into_iter().enumerate() {
                for x in 0..7 {
                    if bits & (64 >> x) != 0 {
                        let origin = rect.origin + point(unit * x as f32, unit * y as f32);
                        window.paint_quad(fill(Bounds::new(origin, size(unit, unit)), rgb(color)));
                    }
                }
            }
        },
    )
    .size(px(14.))
}
