//! Opt-in CPU benchmark of a standalone SidebarView with synthetic metadata.
use gpui::{AppContext, WindowBounds, WindowOptions, bounds, point, px, size};
use std::time::Instant;

use super::{SidebarState, SidebarView};

pub(super) fn catalog(n: usize) -> Vec<(String, String)> {
    (0..n)
        .map(|i| {
            (
                format!("/fixture/session-{i:04}"),
                format!("Synthetic session {i:04}"),
            )
        })
        .collect()
}

#[test]
#[ignore = "headless CPU timings; run alone with --ignored --nocapture"]
fn synthetic_sidebar_frames() {
    const WARMUP: usize = 60;
    const SAMPLES: usize = 480;
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let mut content_overhead: Option<f32> = None;
        for n in [4, 32, 256, 1024] {
            let window = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(bounds(
                            point(px(0.), px(0.)),
                            size(px(1000.), px(800.)),
                        ))),
                        ..Default::default()
                    },
                    |window, cx| {
                        cx.new(|cx| {
                            let mut sidebar =
                                SidebarView::new(window, cx, SidebarState::default(), false);
                            sidebar.start_in_sessions();
                            sidebar.set_shell_style(true, 0., cx);
                            sidebar.set_backend_sessions("/fixture", catalog(n));
                            sidebar.select_backend_route(Some("/fixture/session-0002"));
                            sidebar.advance(window, false, false, false, cx);
                            sidebar
                        })
                    },
                )
                .unwrap();
            let scroll = window.read(cx).unwrap().session_scroll.native();
            let range = scroll.max_offset().y.as_f32();
            let overhead = range + scroll.bounds().size.height.as_f32() - super::session_list::SESSION_SLOT * n as f32;
            if n == 4 {
                assert_eq!(range, 0., "the short list fits the viewport");
                continue;
            }
            assert!(range > 0. && overhead > 44.); // Includes project heading and tools.
            assert!((overhead - *content_overhead.get_or_insert(overhead)).abs() <= 1.);
            for scrolling in [false, true] {
                let mut timings = Vec::with_capacity(SAMPLES);
                for frame in 0..WARMUP + SAMPLES {
                    // The offset sequence spans the catalog and repeats every 60 frames.
                    let y = if scrolling {
                        range * (frame % 60) as f32 / 59.
                    } else {
                        0.
                    };
                    scroll.set_offset(point(px(0.), px(-y)));
                    let start = Instant::now();
                    cx.update_window(window.into(), |_, window, cx| {
                        window.refresh();
                        window.draw(cx).clear(cx);
                    })
                    .unwrap();
                    if frame >= WARMUP {
                        timings.push(start.elapsed().as_nanos());
                    }
                }
                timings.sort_unstable();
                println!(
                    "{n:4} {:6} n={SAMPLES} p50={:8.1}us p95={:8.1}us",
                    if scrolling { "scroll" } else { "static" },
                    timings[SAMPLES / 2] as f64 / 1000.,
                    timings[SAMPLES * 95 / 100] as f64 / 1000.
                );
            }
        }
        cx.to_async()
            .spawn(async |cx| cx.update(|cx| cx.quit()))
            .detach();
    });
}
