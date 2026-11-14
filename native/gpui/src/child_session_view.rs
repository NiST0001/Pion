//! Memory-only child projection: retained text and source identity.
use std::time::Instant;
use crate::business_wire::BusinessScope;

#[derive(Clone)]
pub struct ChildRow { pub id: String, pub kind: String, pub text: String, pub tool_name: Option<String>, pub state: Option<String> }
#[derive(Clone)]
pub struct ChildProjection {
    pub scope: BusinessScope,
    pub backend: String,
    pub id: String,
    pub runtime: String,
    pub parent_tool_call: String,
    pub revision: u64,
    pub name: String,
    pub rows: Vec<ChildRow>,
    pub truncated: bool,
    pub deadline: Option<Instant>,
}
impl ChildProjection {
    pub fn same_source(&self, other: &Self) -> bool {
        self.scope.target == other.scope.target && self.scope.epoch == other.scope.epoch
            && self.scope.selection == other.scope.selection && self.id == other.id
            && self.runtime == other.runtime && self.backend == other.backend
            && self.parent_tool_call == other.parent_tool_call
    }
    pub fn accepts_update(&self, other: &Self, now: Instant) -> bool {
        self.same_source(other) && other.revision >= self.revision
            && self.deadline.is_none_or(|deadline| deadline > now)
            && other.deadline.is_none_or(|deadline| deadline > now)
    }
    pub fn current(&self, scope: &BusinessScope, now: Instant) -> bool {
        self.scope.target == scope.target && self.scope.epoch == scope.epoch
            && self.scope.selection == scope.selection && scope.active
            && self.deadline.is_none_or(|deadline| deadline > now)
    }
    pub fn retain_deadline(&mut self, previous: &Self) {
        self.deadline = match (previous.deadline, self.deadline) {
            (Some(old), Some(new)) => Some(old.min(new)), (Some(old), None) => Some(old), (None, new) => new,
        };
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::conversation_state::ConversationTarget;
    #[test]
    fn publication_requires_original_parent_incarnation_and_deadline() {
        let scope = BusinessScope { target: Some(ConversationTarget::new_session("/p".into())), epoch: 2, selection: 3, active: true };
        let mut p = ChildProjection { scope: scope.clone(), backend: "b".into(), id: "c".into(), runtime: "r".into(), parent_tool_call: "t".into(), revision: 4, name: "child".into(), rows: vec![], truncated: false, deadline: None };
        let now = Instant::now();
        assert!(p.current(&scope, now));
        for changed in [BusinessScope { epoch: 9, ..scope.clone() }, BusinessScope { selection: 9, ..scope.clone() }, BusinessScope { active: false, ..scope.clone() }] { assert!(!p.current(&changed, now)); }
        let mut next = p.clone(); next.revision += 1; assert!(p.accepts_update(&next, now));
        next.revision = 1; assert!(!p.accepts_update(&next, now));
        next = p.clone(); next.parent_tool_call = "other-tool".into(); assert!(!p.accepts_update(&next, now));
        next = p.clone(); next.backend = "other-backend".into(); assert!(!p.accepts_update(&next, now));
        next = p.clone(); next.runtime = "other-runtime".into(); assert!(!p.accepts_update(&next, now));
        next = p.clone(); p.deadline = Some(now); assert!(!p.current(&scope, now)); assert!(!p.accepts_update(&next, now));
    }
}
