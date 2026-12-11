use super::*;

#[test]
fn interaction_hints_share_ready_reads_and_coalesce_one_trailing_read_per_domain() {
    let mut recovery = InteractionRecovery::default();
    recovery.synchronize(1);
    recovery.invalidate(1, 2 | 4);
    for index in 0..2 {
        assert!(recovery.take_attempt(index));
        recovery.started(index, index as u64 + 10);
    }
    for _ in 0..100 {
        recovery.invalidate(1, 127);
        assert!(!recovery.take_attempt(0));
        assert!(!recovery.take_attempt(1));
    }
    recovery.settled(10);
    assert!(recovery.take_attempt(0));
    assert!(!recovery.take_attempt(1));
    recovery.started(0, 20);
    recovery.settled(11);
    assert!(recovery.take_attempt(1));
    recovery.started(1, 21);
    recovery.settled(20);
    recovery.settled(21);
    assert!(!recovery.take_attempt(0));
    assert!(!recovery.take_attempt(1));
}

#[test]
fn interaction_failures_are_quiet_and_old_epochs_cannot_rearm_queries() {
    let mut recovery = InteractionRecovery::default();
    recovery.synchronize(1);
    recovery.invalidate(1, 6);
    assert!(recovery.take_attempt(0)); // Failed admission: no real ticket.
    assert!(!recovery.take_attempt(0));
    assert!(recovery.take_attempt(1));
    recovery.started(1, 10);
    recovery.settled(10); // Ordinary error: no new hint.
    assert!(!recovery.take_attempt(1));
    recovery.invalidate(1, 6);
    recovery.retire(1);
    recovery.synchronize(2);
    recovery.invalidate(1, 6);
    recovery.settled(10);
    assert!(!recovery.take_attempt(0));
    assert!(!recovery.take_attempt(1));
    recovery.invalidate(2, 2);
    assert!(recovery.take_attempt(0));
    assert!(!recovery.take_attempt(1));
}
