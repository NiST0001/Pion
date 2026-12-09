// Exercise the reusable UI models with the application's existing offline lock.
// The GPUI tree tests live in sidebar::tree::tests in the application binary.
#[path = "../../ui/src/scroll.rs"]
mod scroll;
#[path = "../../ui/src/animation.rs"]
mod animation;
#[path = "../../ui/src/sidebar.rs"]
mod sidebar;

#[test]
fn sidebar_destination_keeps_the_active_flight_before_a_queued_request() {
    use sidebar::{FlyDirection, SidebarMode, SidebarMotion};
    let mut motion = SidebarMotion::new(SidebarMode::Bots);
    assert_eq!(motion.destination(), SidebarMode::Bots);
    assert_eq!(motion.direction(), FlyDirection::Up);
    assert!(!motion.is_animating());
    motion.request(0.0, SidebarMode::Sessions, 1);
    motion.request(0.1, SidebarMode::Settings, 1);
    assert_eq!(motion.destination(), SidebarMode::Sessions);
    assert_eq!(motion.target(), SidebarMode::Settings);
    assert!(motion.is_animating());
    motion.set_direction(FlyDirection::Left);
    motion.advance(0.94, false);
    assert_eq!(motion.destination(), SidebarMode::Settings);
    assert_eq!(motion.direction(), FlyDirection::Left);
    assert!(motion.is_animating());
    motion.advance(1.88, false);
    assert_eq!(motion.destination(), SidebarMode::Settings);
    assert!(!motion.is_animating());
}
