//! Shared, seekable Oneiron opening. No video, browser, or independent frame loop.
mod editor;
mod mark;
mod motion;
mod paint;
#[cfg(test)]
mod tests;
pub(crate) use editor::Editor;
pub(crate) use paint::overlay;

use std::time::Duration;

const WHITE: u32 = 0xfffdf1;
const GOLD: u32 = 0xffb34a;
const FIRE: u32 = 0xff7018;
const ORANGE: u32 = 0xff7709;

fn smooth(a: f64, b: f64, x: f64) -> f64 {
    let t = ((x - a) / (b - a)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

fn mix(a: u32, b: u32, k: f64) -> u32 {
    let channel = |n: u32| {
        let x = ((a >> n) & 255) as f64;
        (x + (((b >> n) & 255) as f64 - x) * k).round() as u32
    };
    (channel(16) << 16) | (channel(8) << 8) | channel(0)
}

fn random(mut seed: u32) -> impl FnMut() -> f64 {
    move || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed as f64 / 4294967296.
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stage {
    Gather,
    Hold,
    Dissolve,
}

impl Stage {
    pub(crate) const ALL: [Self; 3] = [Self::Gather, Self::Hold, Self::Dissolve];
    pub(crate) fn key(self) -> &'static str {
        ["gather", "hold", "dissolve"][self as usize]
    }
    fn title(self) -> &'static str {
        ["聚拢", "驻留", "消散"][self as usize]
    }
    fn duration(self, config: Config) -> f64 {
        let clip = config.clips[self as usize];
        clip.seconds / f64::from(clip.speed)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Direction {
    Swirl,
    Left,
    Right,
    Up,
    Wings,
    Radial,
}

impl Direction {
    const ALL: [Self; 6] = [Self::Swirl, Self::Left, Self::Right, Self::Up, Self::Wings, Self::Radial];
    fn title(self) -> &'static str {
        ["旋涡", "左侧", "右侧", "上方", "双翼", "放射"][self as usize]
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Clip {
    pub direction: Direction,
    pub speed: f32,
    pub seconds: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Config {
    pub enabled: bool,
    pub clips: [Clip; 3],
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            clips: std::array::from_fn(|i| Clip {
                direction: [Direction::Swirl, Direction::Right, Direction::Wings][i],
                speed: 1., seconds: [1.50, 1.25, 1.20][i],
            }),
        }
    }
}

pub(crate) const LENGTH: pion_ui::ValueRange = pion_ui::ValueRange { min: 0.1, max: 10., step: 0.05 };
pub(crate) const MIN_SPEED: f32 = 0.25;
pub(crate) const MAX_SPEED: f32 = 4.;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Frame {
    pub stage: Stage,
    pub direction: Direction,
    pub progress: f64,
}

impl Frame {
    fn veil(self) -> f64 {
        if self.stage == Stage::Dissolve { ((0.98 - self.progress) / 0.68).clamp(0., 1.) } else { 1. }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Playback {
    Startup { waiting: bool },
    Sequence,
    Single,
}

pub(crate) struct Player {
    stage: Stage,
    progress: f64,
    last: Option<Duration>,
}

impl Player {
    pub(crate) fn new(stage: Stage) -> Self {
        Self { stage, progress: 0., last: None }
    }

    fn still(&self, config: Config) -> Frame {
        Frame { stage: self.stage, progress: self.progress, direction: config.clips[self.stage as usize].direction }
    }

    /// Retain fractional phase on speed changes. Only the initial home load can
    /// extend Hold, and only at the dark end of a sweep.
    pub(crate) fn advance(&mut self, now: Duration, config: Config, playback: Playback) -> Option<Frame> {
        let mut dt = self.last.replace(now).map_or(0., |last| now.saturating_sub(last).as_secs_f64());
        if matches!(playback, Playback::Sequence) {
            dt %= Stage::ALL.into_iter().map(|stage| stage.duration(config)).sum::<f64>();
        }
        loop {
            let duration = self.stage.duration(config);
            let remaining = (1. - self.progress) * duration;
            if dt < remaining {
                self.progress += dt / duration;
                break;
            }
            dt -= remaining;
            self.progress = 0.;
            if matches!(playback, Playback::Single)
                || (self.stage == Stage::Hold && matches!(playback, Playback::Startup { waiting: true }))
            {
                self.progress = (dt / duration).fract();
                break;
            }
            self.stage = match self.stage {
                Stage::Gather => Stage::Hold,
                Stage::Hold => Stage::Dissolve,
                Stage::Dissolve if matches!(playback, Playback::Sequence) => Stage::Gather,
                Stage::Dissolve => return None,
            };
        }
        Some(self.still(config))
    }
}
