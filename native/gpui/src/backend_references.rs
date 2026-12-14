//! Inline file references on the existing interactive owner. The parent owns
//! editor/IME authority and commits the replacement and media delta atomically.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
};

use pion_native_dev::{
    agent_wire::{AgentMethod as Method, AgentMode},
    conversation_state::DraftReceipt,
    read_only_owner::{OwnerEvent, OwnerState, ReadOnlyOwner},
};
use serde_json::{Value, json};

use crate::{
    backend_chat::Selection,
    draft_media::{DraftMedia, reference_path},
    inline_trigger::{self, InlineTrigger},
};

use crate::agent_wire::SAFE_INTEGER as SAFE;
const LIST_LIMIT: usize = 40;
const STALE: &str = "stale inline reference intent";

type Current<'a> = (&'a Selection, &'a DraftReceipt, &'a InlineTrigger);
// Selection, complete draft, UTF-16 trigger, relative path, media delta.
type Insertion = (Selection, DraftReceipt, InlineTrigger, String, DraftMedia);

struct Context {
    selection: Selection,
    draft: DraftReceipt,
    trigger: InlineTrigger,
    target: Value,
}

impl Context {
    fn capture((selection, draft, trigger): Current<'_>) -> Self {
        Self {
            selection: selection.clone(),
            draft: draft.clone(),
            trigger: trigger.clone(),
            target: selection.target.wire(selection.revision),
        }
    }

    fn matches(&self, current: Option<Current<'_>>) -> bool {
        current == Some((&self.selection, &self.draft, &self.trigger))
    }
}

struct Listing {
    context: Context,
    token: u64,
    paths: Vec<String>,
    truncated: bool,
}

struct PreparedPath(String);

impl PreparedPath {
    fn new(path: String, draft: &DraftReceipt, trigger: &InlineTrigger) -> Option<Self> {
        inline_trigger::replacement(&draft.text, trigger, &path)?;
        Some(Self(path))
    }
}

enum Operation {
    List,
    Prepare(PreparedPath),
}

impl Operation {
    fn request(&self, context: &Context) -> (Method, Value) {
        match self {
            Self::List => (Method::ReferencesList, json!({
                "target": context.target, "query": context.trigger.query, "limit": LIST_LIMIT
            })),
            Self::Prepare(path) => (Method::ReferencesPrepare, json!({
                "target": context.target, "path": path.0
            })),
        }
    }
}

struct Flight {
    context: Context,
    ticket: u64,
    method: Method,
    operation: Operation,
    retired: bool,
}

pub struct BackendReferences {
    owner: Rc<RefCell<ReadOnlyOwner>>,
    tickets: Rc<Cell<u64>>,
    epoch: u64,
    stopped: bool,
    flight: Option<Flight>,
    retired_flights: HashMap<u64, Flight>,
    display: Option<Listing>,
}

impl BackendReferences {
    pub fn new(owner: Rc<RefCell<ReadOnlyOwner>>, tickets: Rc<Cell<u64>>) -> Self {
        let epoch = owner.borrow().connection_epoch();
        Self { owner, tickets, epoch, stopped: false, flight: None, retired_flights: HashMap::new(), display: None }
    }

    pub fn list(&mut self, selection: &Selection, draft: &DraftReceipt, trigger: &InlineTrigger) -> Result<(), &'static str> {
        let current = Some((selection, draft, trigger));
        self.observe(current);
        if self.pending() { return Err("inline reference request pending"); }
        if selection.route.is_empty() || !selection.target.valid()
            || inline_trigger::derive(&draft.text, trigger.range.end..trigger.range.end, false).as_ref() != Some(trigger)
        {
            return Err(STALE);
        }
        self.retire_display();
        self.submit(Context::capture((selection, draft, trigger)), Operation::List)
    }

    pub fn choose(&mut self, token: u64, index: usize, selection: &Selection, draft: &DraftReceipt, trigger: &InlineTrigger) -> Result<(), &'static str> {
        self.observe(Some((selection, draft, trigger)));
        if self.pending() { return Err("inline reference request pending"); }
        let listing = self.display.as_ref().filter(|listing| listing.token == token).ok_or(STALE)?;
        let path = listing.paths.get(index).ok_or(STALE)?;
        let prepared = PreparedPath::new(path.clone(), draft, trigger).ok_or("inline reference exceeds draft capacity")?;
        // One-shot display token, including when a result later turns out to
        // be unusable. No second click on this menu can repeat the prepare.
        let listing = self.display.take().ok_or(STALE)?;
        self.submit(listing.context, Operation::Prepare(prepared))
    }

    pub fn controls(&self) -> Option<(String, Vec<(u64, usize, String)>)> {
        let listing = self.display.as_ref()?;
        let title = match (listing.paths.is_empty(), listing.truncated) {
            (true, false) => "暂无可引用的文本文件",
            (true, true) => "当前没有文本文件候选 · 请继续输入筛选",
            (false, false) => "点击添加文本引用",
            (false, true) => "点击添加文本引用 · 请继续输入筛选",
        };
        let controls = listing.paths.iter().enumerate()
            .map(|(index, path)| (listing.token, index, path.clone())).collect();
        Some((title.into(), controls))
    }

    pub fn retire_display(&mut self) {
        self.display = None;
        if let Some(mut flight) = self.flight.take() {
            flight.retired = true;
            self.retired_flights.insert(flight.ticket, flight);
        }
    }

    /// Includes a retired request until its actual completion or owner join.
    /// Filename listing itself need not block normal Send.
    pub fn pending(&self) -> bool { self.flight.is_some() }
    pub fn has_pending(&self) -> bool { self.pending() || !self.retired_flights.is_empty() }

    /// After the original owner's guardian has joined and drained its tail.
    pub fn owner_joined(&mut self) {
        self.stopped = true;
        self.retire_display();
        self.flight = None;
        self.retired_flights.clear();
    }

    /// Supply events from the captured owner only (`Rejected` has no epoch).
    /// Pass `None` when the editor is hidden, retired or in IME preedit. Call
    /// `retire_display` on authority loss even if the exact draft can reappear.
    /// The returned media is an addition; the parent must recheck context and
    /// use `DraftMedia::append` with its live metadata and the new full text
    /// before committing. The draft receipt here carries IDs, not byte costs.
    pub fn owner_event(&mut self, event: &OwnerEvent, current: Option<Current<'_>>) -> Option<Insertion> {
        self.observe(current);
        match event {
            OwnerEvent::Fault { epoch, .. } if *epoch == self.epoch => {
                self.stopped = true;
                self.retire_display();
                return None;
            }
            OwnerEvent::Closed { epoch } if *epoch == self.epoch => {
                self.owner_joined();
                return None;
            }
            _ => {}
        }
        let ticket = match event {
            OwnerEvent::Response(r) if r.connection_epoch == self.epoch => Some((r.ticket, Some(r.method))),
            OwnerEvent::Rejected { ticket } => Some((*ticket, None)),
            _ => None,
        };
        if let Some((ticket, method)) = ticket
            && self.retired_flights.get(&ticket).is_some_and(|f| method.is_none_or(|method| method == f.method)) {
            self.retired_flights.remove(&ticket);
            return None;
        }
        let flight = self.flight.as_ref()?;
        let value = match event {
            OwnerEvent::Response(r) if r.connection_epoch == self.epoch
                && r.ticket == flight.ticket && r.method == flight.method => r.result.as_ref().ok(),
            OwnerEvent::Rejected { ticket } if *ticket == flight.ticket => None,
            _ => return None,
        };
        let flight = self.flight.take()?;
        if self.stopped || flight.retired { return None; }
        let value = value?;
        let context = flight.context;
        match flight.operation {
            Operation::List => {
                let (paths, truncated) = parse_list(value, &context)?;
                self.display = Some(Listing { context, token: flight.ticket, paths, truncated });
                None
            }
            Operation::Prepare(prepared) => {
                let media = parse_prepare(value, &context, &prepared.0)?;
                Some((context.selection, context.draft, context.trigger, prepared.0, media))
            }
        }
    }

    fn observe(&mut self, current: Option<Current<'_>>) {
        if self.display.as_ref().is_some_and(|listing| !listing.context.matches(current)) {
            self.display = None;
        }
        if self.flight.as_ref().is_some_and(|flight| !flight.context.matches(current)) {
            self.retire_display();
        }
    }

    fn submit(&mut self, context: Context, operation: Operation) -> Result<(), &'static str> {
        let mut owner = self.owner.borrow_mut();
        if self.stopped || !(1..=SAFE).contains(&self.epoch) || owner.connection_epoch() != self.epoch
            || owner.mode() != AgentMode::Interactive || owner.state() != OwnerState::Ready
        {
            return Err("inline reference owner unavailable");
        }
        let ticket = self.tickets.get().checked_add(1).filter(|ticket| *ticket <= SAFE)
            .ok_or("inline reference ticket exhausted")?;
        let (method, params) = operation.request(&context);
        self.tickets.set(ticket);
        owner.request(method, params, ticket)?;
        self.flight = Some(Flight { context, ticket, method, operation, retired: false });
        Ok(())
    }
}

fn exact(value: &Value, keys: &[&str]) -> bool {
    value.as_object().is_some_and(|o| o.len() == keys.len() && keys.iter().all(|key| o.contains_key(*key)))
}

// The listing service returns all Git candidates. Mirror the existing host
// prepare allowlist so only supported filenames become clickable; the host
// still checks the filesystem, containment, identity and actual text bytes.
fn supported_name(name: &str) -> bool {
    const NAMES: &str = ".editorconfig .env .gitattributes .gitignore .gitmodules .npmrc dockerfile gemfile license makefile procfile rakefile readme";
    const EXTENSIONS: &str = "bash c cc cfg conf cpp cs csharp css csv dockerfile env go graphql gql h hpp htm html ini java js json jsonc jsx kt less lock log markdown md mdx mjs mts patch php py rb rs sass scss sh sql svelte swift toml ts tsx txt vue xml yaml yml zsh";
    let name = name.to_lowercase();
    let suffix = name.rsplit('.').next().unwrap_or(&name);
    NAMES.split_ascii_whitespace().any(|s| s == name) || EXTENSIONS.split_ascii_whitespace().any(|s| s == suffix)
}

fn parse_list(value: &Value, context: &Context) -> Option<(Vec<String>, bool)> {
    if !exact(value, &["target", "query", "entries", "truncated"])
        || value["target"] != context.target || value["query"].as_str()? != context.trigger.query
    {
        return None;
    }
    let truncated = value["truncated"].as_bool()?;
    let entries = value["entries"].as_array()?;
    let mut seen = HashSet::new();
    let mut paths = Vec::new();
    for entry in entries {
        if !exact(entry, &["path", "label"]) { return None; }
        let path = entry["path"].as_str()?;
        let label = entry["label"].as_str()?;
        if !reference_path(path) || Some(label) != path.rsplit('/').next() || !seen.insert(path) {
            return None;
        }
        if supported_name(label) {
            paths.push(path.to_owned());
        }
    }
    Some((paths, truncated))
}

fn parse_prepare(value: &Value, context: &Context, path: &str) -> Option<DraftMedia> {
    if !exact(value, &["target", "reference"]) || value["target"] != context.target { return None; }
    let item = &value["reference"];
    // Check the exact metadata-only DTO before cloning any of its fields.
    if !exact(item, &["id", "name", "path", "mimeType", "byteLength"])
        || item["path"].as_str()? != path || Some(item["name"].as_str()?) != path.rsplit('/').next()
    {
        return None;
    }
    let media = DraftMedia::parse(&json!([]), &json!([item]))?;
    let id = &media.references.first()?.id;
    (!context.draft.reference_ids.contains(id) && !context.draft.attachment_ids.contains(id)).then_some(media)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pion_native_dev::{agent_wire::Response, conversation_state::ConversationTarget};

    const PATH: &str = "目录/😀 \"notes\".md";
    const ID: &str = "reference-12345678-1234-4123-8123-123456789abc";

    fn context() -> Context {
        let selection = Selection {
            route: "draft".into(), target: ConversationTarget::new_session("/project".into()), revision: 1,
        };
        let draft = DraftReceipt {
            revision: 3, text: "😀 ＠notes".into(), attachment_ids: vec![], reference_ids: vec![],
        };
        let trigger = InlineTrigger { range: 3..9, query: "notes".into() };
        Context::capture((&selection, &draft, &trigger))
    }

    fn current(context: &Context) -> Option<Current<'_>> {
        Some((&context.selection, &context.draft, &context.trigger))
    }

    fn list_value(context: &Context) -> Value {
        json!({"target": context.target, "query": "notes", "truncated": true, "entries": [
            {"path": PATH, "label": "😀 \"notes\".md"}, {"path": "notes.png", "label": "notes.png"}
        ]})
    }

    fn prepare_value(context: &Context) -> Value {
        json!({"target": context.target, "reference": {
            "id": ID, "name": "😀 \"notes\".md", "path": PATH, "mimeType": "text/plain", "byteLength": 0
        }})
    }

    fn backend() -> BackendReferences {
        BackendReferences::new(Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(7))), Rc::new(Cell::new(42)))
    }

    fn reply(epoch: u64, ticket: u64, method: Method, result: Result<Value, String>) -> OwnerEvent {
        OwnerEvent::Response(Response { connection_epoch: epoch, ticket, id: 1, method, result })
    }

    fn stage(backend: &mut BackendReferences, ticket: u64, operation: Operation) {
        let context = context();
        let (method, _) = operation.request(&context);
        backend.flight = Some(Flight { context, ticket, method, operation, retired: false });
    }

    #[test]
    fn discovery_requires_exact_envelope_and_lexically_safe_text_candidates() {
        let context = context();
        let value = list_value(&context);
        assert_eq!(parse_list(&value, &context), Some((vec![PATH.into()], true)));
        for (key, invalid) in [("target", json!({})), ("query", json!("other")), ("truncated", json!(0)), ("extra", json!(0))] {
            let mut bad = value.clone();
            bad[key] = invalid;
            assert!(parse_list(&bad, &context).is_none(), "{key}");
        }
        for path in ["../notes.md", "/notes.md", "dir/.GiT/notes.md", "x\\notes.md", "dir/\u{202e}notes.md", "\u{fffd}.md", PATH] {
            let mut bad = value.clone();
            bad["entries"][1] = json!({"path": path, "label": path.rsplit('/').next()});
            assert!(parse_list(&bad, &context).is_none(), "{path}");
        }
    }

    #[test]
    fn list_ticket_is_one_shot_and_retirement_drains_only_the_original_response() {
        let context = context();
        let mut backend = backend();
        stage(&mut backend, 41, Operation::List);
        for (epoch, ticket, method) in [(8, 41, Method::ReferencesList), (7, 40, Method::ReferencesList), (7, 41, Method::ReferencesPrepare)] {
            backend.owner_event(&reply(epoch, ticket, method, Ok(list_value(&context))), current(&context));
            assert!(backend.pending() && backend.controls().is_none());
        }
        let response = reply(7, 41, Method::ReferencesList, Ok(list_value(&context)));
        backend.retire_display();
        backend.owner_event(&response, current(&context));
        assert!(!backend.pending() && backend.controls().is_none());

        stage(&mut backend, 42, Operation::List);
        backend.owner_event(&reply(7, 42, Method::ReferencesList, Ok(list_value(&context))), current(&context));
        assert_eq!(backend.controls().unwrap().1, vec![(42, 0, PATH.into())]);
        let choose = |backend: &mut BackendReferences, token, index| backend.choose(token, index, &context.selection, &context.draft, &context.trigger);
        assert_eq!(choose(&mut backend, 41, 0), Err(STALE));
        assert_eq!(choose(&mut backend, 42, 1), Err(STALE));
        // Correct click consumes the menu even when the dormant fixture owner
        // rejects admission; the same token has no further authority.
        assert_eq!(choose(&mut backend, 42, 0), Err("inline reference owner unavailable"));
        assert_eq!(choose(&mut backend, 42, 0), Err(STALE));
    }

    #[test]
    fn prepare_uses_only_metadata_and_full_fresh_context() {
        let mut context = context();
        let mut backend = backend();
        let prepare = || Operation::Prepare(PreparedPath::new(PATH.into(), &context.draft, &context.trigger).unwrap());
        stage(&mut backend, 42, prepare());
        let response = reply(7, 42, Method::ReferencesPrepare, Ok(prepare_value(&context)));
        let (selection, draft, trigger, path, media) = backend.owner_event(&response, current(&context)).unwrap();
        assert_eq!((selection, draft, trigger), (context.selection.clone(), context.draft.clone(), context.trigger.clone()));
        assert_eq!(path, PATH);
        assert_eq!(media.reference_ids(), vec![ID.to_owned()]);
        assert!(backend.owner_event(&response, current(&context)).is_none());

        stage(&mut backend, 43, prepare());
        let error = reply(7, 43, Method::ReferencesPrepare, Err("unknown host result".into()));
        assert!(backend.owner_event(&error, current(&context)).is_none());
        assert!(!backend.pending() && backend.controls().is_none());
        assert!(backend.owner_event(&reply(7, 43, Method::ReferencesPrepare, Ok(prepare_value(&context))), current(&context)).is_none());

        stage(&mut backend, 44, prepare());
        let value = prepare_value(&context);
        context.draft.reference_ids.push(ID.into()); // same text and revision, different media
        assert!(backend.owner_event(&reply(7, 44, Method::ReferencesPrepare, Ok(value.clone())), current(&context)).is_none());
        assert!(parse_prepare(&value, &context, PATH).is_none());
        context.draft.reference_ids.clear();
        assert!(parse_prepare(&value, &context, "notes.md").is_none());
        let mut bad = value.clone();
        bad["reference"]["content"] = json!("source bytes");
        assert!(parse_prepare(&bad, &context, PATH).is_none());
        let mut large = value.clone();
        large["reference"]["byteLength"] = json!(3 * 1024 * 1024 + 1);
        assert!(parse_prepare(&large, &context, PATH).is_some());
        context.draft.reference_ids.resize(40, ID.into());
        context.draft.attachment_ids.resize(40, "attachment-fixture".into());
        assert!(PreparedPath::new(PATH.into(), &context.draft, &context.trigger).is_some());
        context.draft.reference_ids.clear();
        context.draft.text.push_str(&" ".repeat(120_000));
        assert!(PreparedPath::new(PATH.into(), &context.draft, &context.trigger).is_some());
    }

    #[test]
    fn retired_source_reply_preserves_new_source_flight_and_display() {
        let old = context();
        let mut backend = backend();
        stage(&mut backend, 41, Operation::List);
        backend.retire_display();
        assert!(!backend.pending() && backend.has_pending());
        let mut fresh = context();
        fresh.selection.route = "other".into();
        fresh.selection.revision += 1;
        fresh.target = fresh.selection.target.wire(fresh.selection.revision);
        let (method, _) = Operation::List.request(&fresh);
        backend.flight = Some(Flight { context: fresh, ticket: 42, method, operation: Operation::List, retired: false });
        let fresh = &backend.flight.as_ref().unwrap().context;
        let fresh_context = Context::capture((&fresh.selection, &fresh.draft, &fresh.trigger));
        backend.owner_event(&reply(7, 41, Method::ReferencesList, Ok(list_value(&old))), current(&fresh_context));
        assert_eq!(backend.flight.as_ref().unwrap().ticket, 42);
        assert!(backend.retired_flights.is_empty());
    }

    #[test]
    fn fault_retires_but_preserves_the_pending_slot_until_join() {
        let context = context();
        let mut backend = backend();
        stage(&mut backend, 42, Operation::List);
        backend.owner_event(&OwnerEvent::Fault { epoch: 7, code: "test" }, current(&context));
        backend.owner_event(&OwnerEvent::Closed { epoch: 8 }, current(&context));
        assert!(!backend.pending() && backend.has_pending());
        backend.owner_joined();
        assert!(!backend.has_pending());
        backend.owner_event(&reply(7, 42, Method::ReferencesList, Ok(list_value(&context))), current(&context));
        assert!(backend.controls().is_none());
    }
}
