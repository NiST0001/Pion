//! Local identities only; additional entries stand in for a long rail.
pub(super) struct Bot {
    pub key: &'static str,
    pub name: &'static str,
    pub color: [f32; 3],
    pub light: u64,
    pub link: u64,
}

pub(super) use pion_raytrace_lab::ui_material::{UI_BLUE as BLUE, UI_GOLD as GOLD};

macro_rules! demo_bots {
    ($(($n:literal, $color:ident)),+ $(,)?) => { &[
        Bot { key: "tide", name: "光潮", color: BLUE, light: 100, link: 200 },
        Bot { key: "amber", name: "琥珀", color: GOLD, light: 101, link: 201 },
        Bot { key: "violet", name: "紫罗兰", color: BLUE, light: 102, link: 202 },
        Bot { key: "mint", name: "薄荷", color: GOLD, light: 103, link: 10_003 },
        $(Bot { key: concat!("local-bot-", $n), name: concat!("Bot ", $n),
            color: $color, light: 11_000 + $n, link: 10_000 + $n }),+
    ] };
}

pub(super) const BOTS: &[Bot] = demo_bots![
    (5, BLUE), (6, GOLD), (7, BLUE), (8, GOLD),
    (9, BLUE), (10, GOLD), (11, BLUE), (12, GOLD),
    (13, BLUE), (14, GOLD), (15, BLUE), (16, GOLD),
    (17, BLUE), (18, GOLD), (19, BLUE), (20, GOLD),
    (21, BLUE), (22, GOLD), (23, BLUE), (24, GOLD),
    (25, BLUE), (26, GOLD), (27, BLUE), (28, GOLD),
    (29, BLUE), (30, GOLD), (31, BLUE), (32, GOLD),
];
pub(super) const BOT_COUNT: usize = BOTS.len();

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn local_keys_and_light_ids_are_stable_and_disjoint() {
        assert_eq!(BOTS.len(), 32);
        assert_eq!(BOTS[..4].iter().map(|b| (b.key, b.light)).collect::<Vec<_>>(),
            [("tide", 100), ("amber", 101), ("violet", 102), ("mint", 103)]);
        let mut keys = HashSet::new();
        let mut lights: HashSet<_> = [250, 400, 9000, 9001, 3000, 3001, 3002, 3003].into();
        for bot in BOTS {
            assert!(keys.insert(bot.key));
            assert!(lights.insert(bot.light));
            assert!(lights.insert(bot.link));
        }
    }
}
