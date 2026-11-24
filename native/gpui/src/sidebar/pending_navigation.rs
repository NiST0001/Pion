//! Owner-wide projection. No timers, resolution or session lookup. Only a
//! complete accepted snapshot for a request kind changes that kind's counts.
use std::{collections::BTreeMap, path::Path};

use serde_json::Value;

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(crate) struct PendingScope {
    pub cwd: String,
    pub path: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PendingKind { Permission, Question }
impl PendingKind {
    pub fn wire(self) -> &'static str { match self { Self::Permission => "permission", Self::Question => "question" } }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct PendingCounts {
    pub permissions: usize,
    pub questions: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct PendingGroup {
    pub scope: PendingScope,
    pub token: u64,
    pub counts: PendingCounts,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct PendingRow {
    pub group: PendingGroup,
    pub jump: Option<PendingJump>,
    pub route: Option<String>,
    pub title: String,
    pub unavailable: &'static str,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct PendingJump {
    pub scope: PendingScope,
    pub token: u64,
    pub kind: PendingKind,
    pub request_id: String,
}

#[derive(Default)]
pub(crate) struct PendingNavigation {
    permissions: Option<BTreeMap<PendingScope, Vec<String>>>,
    questions: Option<BTreeMap<PendingScope, Vec<String>>>,
    groups: BTreeMap<PendingScope, PendingGroup>,
    last_token: u64,
}

impl PendingNavigation {
    pub fn replace(&mut self, kind: PendingKind, values: &[Value]) {
        let next = scoped_requests(values);
        let source = match kind {
            PendingKind::Permission => &mut self.permissions,
            PendingKind::Question => &mut self.questions,
        };
        if source.as_ref() == Some(&next) { return; }
        *source = Some(next);
        let mut counts = BTreeMap::<PendingScope, PendingCounts>::new();
        for (scope, count) in self.permissions.iter().flatten() {
            counts.entry(scope.clone()).or_default().permissions = count.len();
        }
        for (scope, count) in self.questions.iter().flatten() {
            counts.entry(scope.clone()).or_default().questions = count.len();
        }
        self.groups.retain(|scope, _| counts.contains_key(scope));
        for (scope, counts) in counts {
            if let Some(group) = self.groups.get_mut(&scope) {
                group.counts = counts;
            } else if let Some(token) = self.last_token.checked_add(1) {
                self.last_token = token;
                self.groups.insert(scope.clone(), PendingGroup { scope, token, counts });
            }
        }
    }

    pub fn verified(&self) -> bool { self.permissions.is_some() && self.questions.is_some() }

    pub fn groups(&self) -> impl Iterator<Item = &PendingGroup> { self.groups.values() }

    pub fn jump(&self, group: &PendingGroup) -> Option<PendingJump> {
        [(PendingKind::Permission, &self.permissions), (PendingKind::Question, &self.questions)]
            .into_iter().find_map(|(kind, requests)| Some(PendingJump {
                scope: group.scope.clone(), token: group.token, kind,
                request_id: requests.as_ref()?.get(&group.scope)?.first()?.clone(),
            }))
    }

    pub fn current(&self, jump: &PendingJump) -> bool {
        let requests = match jump.kind { PendingKind::Permission => &self.permissions, PendingKind::Question => &self.questions };
        self.groups.get(&jump.scope).is_some_and(|group| group.token == jump.token)
            && requests.as_ref().and_then(|requests| requests.get(&jump.scope))
                .is_some_and(|ids| ids.contains(&jump.request_id))
    }

    pub fn retire(&mut self) {
        *self = Self { last_token: self.last_token, ..Self::default() };
    }
}

fn scoped_requests(values: &[Value]) -> BTreeMap<PendingScope, Vec<String>> {
    // Count request identities once per kind. Conflicting scopes for a single
    // request ID are ambiguous; dropping the ID avoids claiming either scope.
    let mut requests = BTreeMap::new();
    for value in values {
        if value["source"] == "provider-auth" || value["scope"] == "global" || value["secret"] == true { continue; }
        let Some(id) = identity(&value["id"], 512) else { continue; };
        let scope = dir(&value["cwd"]).zip(dir(&value["sessionPath"]))
            .map(|(cwd, path)| PendingScope { cwd: cwd.into(), path: path.into() });
        requests.entry(id).and_modify(|previous| {
            if *previous != scope { *previous = None; }
        }).or_insert(scope);
    }
    let mut grouped = BTreeMap::<_, Vec<_>>::new();
    for (id, scope) in requests {
        if let Some(scope) = scope { grouped.entry(scope).or_default().push(id.to_owned()); }
    }
    grouped
}

fn identity(value: &Value, limit: usize) -> Option<&str> {
    value.as_str().filter(|s| !s.is_empty() && !s.contains('\0') && s.encode_utf16().count() <= limit)
}
fn dir(value: &Value) -> Option<&str> {
    identity(value, 4096).filter(|s| Path::new(s).is_absolute())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pending_navigation_keeps_background_scopes_and_retires_only_ended_groups() {
        use PendingKind::*;
        let row = |id: &str, cwd: &str| json!({"id":id,"cwd":cwd,"sessionPath":"/sdk/s.jsonl"});
        let a = row("same", "/work/a");
        let b = row("other", "/work/b");
        let mut nav = PendingNavigation::default();
        nav.replace(Permission, &[a.clone(), b.clone(), b.clone()]);
        assert!(!nav.verified());
        let a_jump = nav.jump(nav.groups().next().unwrap()).unwrap();
        let b_jump = nav.jump(nav.groups().nth(1).unwrap()).unwrap();
        let mut auth = row("auth", "/work/auth");
        auth["source"] = json!("provider-auth");
        nav.replace(Question, &[a.clone(), auth, json!({"id":"unscoped","cwd":"/work/c"})]);
        assert!(nav.verified());
        assert_eq!(nav.groups().count(), 2);
        assert_eq!(nav.groups().next().unwrap().counts, PendingCounts { permissions: 1, questions: 1 });
        nav.replace(Permission, &[]);
        assert!(!nav.current(&a_jump)); // The question remains, but this permission was revoked.
        assert_eq!(nav.groups().next().unwrap().scope.cwd, "/work/a");
        assert!(!nav.current(&b_jump));
        nav.replace(Permission, &[b]);
        assert!(!nav.current(&b_jump));
        nav.replace(Question, &[]);
        assert!(!nav.current(&a_jump));
        assert_eq!(nav.groups().count(), 1);
    }
}
