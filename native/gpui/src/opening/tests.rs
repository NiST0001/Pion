use super::*;

fn snapshot(stage: Stage, direction: Direction, progress: f64) -> Vec<(i32, u32)> {
    let mut result = Vec::new();
    motion::draw(Frame { stage, direction, progress }, |d| {
        assert!(d.x.is_finite() && d.y.is_finite() && d.width.is_finite());
        assert!((0.0..=1.0).contains(&d.alpha));
        if progress == 0. || progress == 1. {
            assert_eq!((d.width, d.alpha), (1., 1.));
            assert_eq!((d.x + 0.5).fract().abs() + (d.y + 0.5).fract().abs(), 0.);
        }
        result.push((((d.y + 59.5) * 120. + d.x + 59.5) as i32, d.color));
    });
    result.sort_unstable();
    result
}

#[test]
fn all_eighteen_modules_join_on_the_same_authored_grid() {
    let full = snapshot(Stage::Gather, Direction::Swirl, 1.);
    assert_eq!(full.len(), 2930);
    assert!(full.windows(2).all(|pair| pair[0].0 != pair[1].0));
    // Sorted position / sRGB pairs of the approved art/pixel-lily pose.
    assert_eq!(
        full.iter()
            .fold(2166136261u32, |hash, &(i, c)| ((hash ^ i as u32).wrapping_mul(16777619) ^ c).wrapping_mul(16777619)),
        0xcce27217
    );
    for dir in Direction::ALL {
        assert!(snapshot(Stage::Gather, dir, 0.).is_empty());
        assert_eq!(snapshot(Stage::Gather, dir, 1.), full);
        assert_eq!(snapshot(Stage::Hold, dir, 0.), full);
        assert_eq!(snapshot(Stage::Hold, dir, 1.), full);
        assert_eq!(snapshot(Stage::Dissolve, dir, 0.), full);
        assert!(snapshot(Stage::Dissolve, dir, 1.).is_empty());
    }
    for stage in Stage::ALL {
        let mut seen = std::collections::HashSet::new();
        for dir in Direction::ALL {
            let pose = snapshot(stage, dir, 0.42);
            assert_ne!(pose, full);
            assert_eq!(pose, snapshot(stage, dir, 0.42));
            assert!(seen.insert(pose));
        }
    }
}

#[test]
fn opening_background_breaks_into_stable_blocks_and_clears_before_handoff() {
    use gpui::{Bounds, point, px, size};

    for (w, h) in [(1365., 768.), (312., 276.), (405., 840.)] {
        let bounds = Bounds::new(point(px(3.5), px(7.25)), size(px(w), px(h)));
        let mask = |progress| {
            let frame = Frame { stage: Stage::Dissolve, direction: Direction::Wings, progress };
            let mut tiles = Vec::new();
            paint::veil_blocks(bounds, frame.veil(), |tile, alpha| tiles.push((tile, alpha)));
            tiles
        };
        assert_eq!(mask(0.), vec![(bounds, 1.)]);
        let early = mask(0.31);
        let area: f32 = early.iter().map(|(tile, _)| tile.size.width.as_f32() * tile.size.height.as_f32()).sum();
        assert!((area - w * h).abs() < w * h * 0.0001);
        let mid = mask(0.64);
        assert_eq!(mid, mask(0.64));
        assert!(mid.len() < early.len());
        assert!(mid.iter().any(|(_, alpha)| *alpha == 1.));
        assert!(mid.iter().any(|(_, alpha)| *alpha < 1.));
        for (tile, alpha) in mask(0.75) {
            assert!(mid.iter().any(|(old, a)| *old == tile && *a >= alpha));
        }
        assert!(mask(0.98).is_empty());
    }
}

#[test]
fn startup_waits_only_at_hold_and_preview_can_loop_each_clip() {
    let mut c = Config::default();
    let mut p = Player::new(Stage::Gather);
    let run = |p: &mut Player, ms, waiting, c| p.advance(Duration::from_millis(ms), c, Playback::Startup { waiting });
    assert_eq!(run(&mut p, 5000, true, c).unwrap().progress, 0.);
    assert_eq!(run(&mut p, 5750, true, c).unwrap().progress, 0.5);
    c.clips[0].speed = 2.;
    assert_eq!(run(&mut p, 6125, true, c).unwrap().stage, Stage::Hold);
    assert_eq!(run(&mut p, 9000, true, c).unwrap().stage, Stage::Hold);
    let release = run(&mut p, 9900, false, c).unwrap();
    assert_eq!(release.stage, Stage::Dissolve);
    assert_eq!(release.veil(), 1.);
    assert_eq!(run(&mut p, 11060, false, c).unwrap().veil(), 0.);
    assert!(run(&mut p, 11200, false, c).is_none());
    for stage in Stage::ALL {
        let mut single = Player::new(stage);
        single.advance(Duration::ZERO, c, Playback::Single);
        let sample = single.advance(Duration::from_secs_f64(stage.duration(c) * 2.5), c, Playback::Single).unwrap();
        assert_eq!(sample.stage, stage);
        assert!((sample.progress - 0.5).abs() < 0.0001);
    }
    let mut sequence = Player::new(Stage::Gather);
    sequence.advance(Duration::ZERO, c, Playback::Sequence);
    assert_eq!(sequence.advance(Duration::from_millis(3300), c, Playback::Sequence).unwrap().stage, Stage::Gather);
}
