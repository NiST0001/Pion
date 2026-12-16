//! Explicit sidebar intent and publication of catalog opens.
use super::{App, Entity, MainView, OwnerEvent, OwnerState, Selection, Window, Workspace};
use crate::bots::BotOpen;
use pion_native_dev::conversation_state::ConversationTarget;

const BLOCKED: &str = "当前界面暂不可操作，未切换会话。原草稿已保留。";
const SOURCE: &str = "当前会话选择尚未确认，暂未切换。原草稿已保留。";
const BUSY: &str = "当前会话仍有操作在途，暂未切换。原草稿已保留。";
const IME: &str = "请先结束输入法组合，再点选会话。原草稿已保留。";
const STALE: &str = "会话目录已更新，请重新点选仍可用的会话。";
const FAILED: &str = "未能确认目标会话；当前目录及草稿已保留，可重新点选。";

#[derive(Default)]
pub(super) struct BotSessions {
    opening: Option<BotOpen>,
    last: Option<BotOpen>,
    project: Option<(String, Option<Selection>)>,
}

enum SidebarOpen {
    Bot(BotOpen),
    Route { route: String, target: ConversationTarget, new_draft: bool },
    Catalog { target: ConversationTarget, label: String, generation: u64 },
}

impl SidebarOpen {
    fn target(&self) -> &ConversationTarget {
        match self {
            Self::Bot(bot) => &bot.target,
            Self::Route { target, .. } | Self::Catalog { target, .. } => target,
        }
    }
}

pub(super) struct PendingSidebarOpen {
    revision: u64,
    intent: SidebarOpen,
    // Carries the matched catalog flight's handoff through source restoration.
    follows_catalog_select: bool,
}

impl Workspace {
    pub(crate) fn catalog_navigation_pending(&self) -> bool { self.chat.catalog_open().is_some() }

    pub(crate) fn sidebar_open_needs_handoff(&self) -> bool {
        self.pending_sidebar_open.is_some() || self.catalog_navigation_pending()
    }

    fn catalog_source_pending(&self) -> bool {
        self.chat.catalog_host_selection_pending() || self.sidebar_source_discarding(self.chat.selection())
    }

    pub(super) fn refresh_project_catalog(&mut self) {
        self.chat.catalog.refresh();
        if self.draft_catalog.cwd() != self.chat.cwd() {
            self.draft_catalog = crate::draft_catalog::DraftCatalog::new(self.chat.epoch(), self.chat.cwd().to_owned());
        } else {
            self.draft_catalog.refresh();
        }
        self.dirty |= self.reading.retry_failed_read(&self.chat);
    }

    fn sidebar_open_intent(&self, catalog: Option<(ConversationTarget, String)>, route: Option<&str>,
        new_draft: bool) -> Result<Option<SidebarOpen>, &'static str> {
        if let Some((target, label)) = catalog.filter(|_| self.chat.interactive()) {
            // Sidebar captured the clicked row before this reader's snapshot was
            // projected. A newer partial publication is not negative evidence.
            if self.chat.catalog_route(&target).is_none() { return Err(STALE); }
            return Ok(Some(SidebarOpen::Catalog { target, label, generation: self.chat.catalog.generation() }));
        }
        let Some(route) = route else { return Ok(None); };
        let target = self.chat.sidebar_route_target(route).cloned().or_else(|| self.chat.is_unallocated_route(route)
            .then(|| ConversationTarget::new_session(self.chat.cwd().to_owned()))).ok_or(STALE)?;
        Ok(Some(SidebarOpen::Route { route: route.to_owned(), target, new_draft }))
    }

    /// The pump may consume the existing sidebar click before an older ACK,
    /// but only after admission. A blocked or stale peek leaves the flight alone.
    pub(crate) fn defer_sidebar_session(&mut self, catalog: Option<(ConversationTarget, String)>, route: Option<&str>,
        new_draft: bool, exposed: bool, content: &Entity<MainView>, window: &mut Window, cx: &mut App) -> Result<bool, &'static str> {
        if !self.sidebar_open_needs_handoff() { return Ok(false); }
        let ordinary = !self.chat.interactive() || catalog.as_ref().is_none_or(|(target, _)|
            self.chat.ordinary_catalog_route(target).is_some());
        // An unsent catalog intent can be replaced by ordinary local selection.
        // Once a Select is dispatched, keep its existing source recovery slot.
        if ordinary && !self.catalog_navigation_pending()
            && !self.pending_sidebar_open.as_ref().is_some_and(|p| p.follows_catalog_select)
        { return Ok(false); }
        self.sidebar_editor(exposed, content, window, cx)?;
        self.stage_sidebar_open(catalog, route, new_draft)
    }

    fn stage_sidebar_open(&mut self, catalog: Option<(ConversationTarget, String)>, route: Option<&str>,
        new_draft: bool) -> Result<bool, &'static str> {
        let Some(intent) = self.sidebar_open_intent(catalog, route, new_draft)? else { return Ok(false); };
        self.stage_sidebar_open_intent(intent)?;
        Ok(true)
    }

    fn stage_sidebar_open_intent(&mut self, intent: SidebarOpen) -> Result<(), &'static str> {
        if self.owner.borrow().state() != OwnerState::Ready || !self.chat.has_workspace() { return Err(SOURCE); }
        if let SidebarOpen::Route { route, target, .. } = &intent
            && (self.local_draft_discarded(&target.cwd, route) || self.drafts.discarding(&target.cwd, route))
        {
            return Err("草稿已删除或正在删除。");
        }
        self.retire_session_menu();
        // A source discard can invalidate the existing reservation.
        let already_opening = !self.sidebar_source_discarding(self.chat.selection()) && self.chat.coalesces_catalog_click(intent.target());
        let follows_catalog_select = self.catalog_navigation_pending()
            || self.pending_sidebar_open.as_ref().is_some_and(|p| p.follows_catalog_select);
        self.pending_sidebar_open = (!already_opening).then_some(PendingSidebarOpen {
            revision: self.chat.selection_revision(), intent, follows_catalog_select,
        });
        self.notice = None;
        self.dirty = true;
        Ok(())
    }

    pub(crate) fn request_sidebar_draft(&mut self, route: &str, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        match self.defer_sidebar_session(None, Some(route), true, true, content, window, cx) {
            Ok(false) => {
                self.pending_sidebar_open = None;
                self.select_new_draft(route, cx);
            }
            Ok(true) => {},
            Err(notice) => self.workbench_notice(notice),
        }
    }

    pub(crate) fn request_sidebar_session(&mut self, catalog: Option<(ConversationTarget, String)>, route: Option<&str>,
        exposed: bool, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        self.retire_session_menu();
        if !exposed {
            self.workbench_notice(BLOCKED);
            return;
        }
        if self.children.selected.is_some() {
            self.children.select(None);
            // Returning to the parked conversation is display-only, even for a bound UUID.
            if !self.sidebar_open_needs_handoff() && self.chat.selection().is_some_and(|current| {
                catalog.as_ref().map_or_else(|| route == Some(current.route.as_str()), |(target, _)| *target == current.target)
            }) { return; }
        }
        if self.sidebar_selection_conflict() {
            self.workbench_notice(BUSY);
            return;
        }
        if self.sidebar_open_needs_handoff() {
            match self.defer_sidebar_session(catalog.clone(), route, false, exposed, content, window, cx) {
                Ok(true) => return,
                Ok(false) => {},
                Err(notice) => { self.workbench_notice(notice); return; }
            }
        }
        if catalog.is_none() || !self.chat.interactive() {
            if route.is_some() || (!self.chat.interactive() && catalog.is_none()) {
                self.pending_sidebar_open = None;
                self.select(route, cx);
            }
            return;
        }
        match self.sidebar_open_intent(catalog, route, false) {
            Ok(Some(intent)) => self.open_sidebar_session(intent, exposed, content, window, cx),
            Err(notice) => self.workbench_notice(notice),
            Ok(None) => {},
        }
    }

    fn open_sidebar_session(&mut self, intent: SidebarOpen, exposed: bool,
        content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        match intent {
            SidebarOpen::Bot(bot) => self.open_bot(&bot, content, window, cx),
            SidebarOpen::Route { route, new_draft, .. } => {
                if new_draft { self.select_new_draft(&route, cx); }
                else { self.select(Some(&route), cx); }
            }
            SidebarOpen::Catalog { target, label, generation } => {
                if let Some(route) = self.chat.ordinary_catalog_route(&target).map(str::to_owned) {
                    self.pending_sidebar_open = None;
                    self.select(Some(&route), cx);
                } else if self.catalog_source_pending() {
                    if let Err(notice) = self.sidebar_editor(exposed, content, window, cx)
                        .and_then(|_| self.stage_sidebar_open_intent(SidebarOpen::Catalog { target, label, generation }))
                    {
                        self.workbench_notice(notice);
                    }
                } else if let Err(notice) = self.begin_sidebar_catalog_open(&target, &label, generation, true, exposed, content, window, cx) {
                    self.workbench_notice(notice);
                }
            }
        }
    }

    pub(crate) fn drain_sidebar_session(&mut self, exposed: bool, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        if self.pending_sidebar_open.is_none() { return; }
        self.catalog_navigation_tick(exposed, content, window, cx);
        // The accepted click survives temporary display/IME/modal pauses.
        // Resume this same intent once the existing editor admission is clear.
        if self.sidebar_editor(exposed, content, window, cx).is_err() { return; }
        if let Some(intent) = self.take_ready_sidebar_open() {
            self.open_sidebar_session(intent, exposed, content, window, cx);
        }
    }

    fn take_ready_sidebar_open(&mut self) -> Option<SidebarOpen> {
        let pending = self.pending_sidebar_open.as_ref()?;
        if self.catalog_source_pending()
            || matches!(&pending.intent, SidebarOpen::Route { route, target, .. } if self.drafts.discarding(&target.cwd, route))
        { return None; }
        self.pending_sidebar_open.take().map(|pending| pending.intent)
    }

    pub(crate) fn active_bot(&self) -> Option<&BotOpen> {
        self.workbench.bots.project.as_ref()?;
        self.workbench.bots.last.as_ref().filter(|bot|
            self.chat.selection().is_some_and(|s| s.target == bot.target))
    }

    pub(crate) fn open_bot(&mut self, bot: &BotOpen, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        self.retire_session_menu();
        let result = self.catalog_editor(self.chat.selection(), true, content, window, cx).and_then(|_| {
            if self.catalog_source_pending() {
                return self.stage_sidebar_open_intent(SidebarOpen::Bot(bot.clone()));
            }
            self.pending_sidebar_open = None;
            self.submit_sidebar_catalog_open(&bot.target, &bot.name, self.chat.catalog.generation(), true, cx)?;
            self.workbench.bots.opening = Some(bot.clone());
            Ok(())
        });
        if let Err(message) = result { self.bot_notice(message, cx); }
    }

    fn bot_notice(&self, message: &'static str, cx: &mut App) {
        if let Some(view) = self.workbench() {
            view.read(cx).bots.clone().update(cx, |p, cx| p.open_failed(message, cx));
        }
    }

    pub(crate) fn cancel_bot_open(&mut self) {
        if matches!(self.pending_sidebar_open.as_ref().map(|p| &p.intent), Some(SidebarOpen::Bot(_))) {
            self.pending_sidebar_open = None;
        }
        if self.workbench.bots.opening.is_some() { self.chat.retire_catalog_open(false); }
    }

    pub(crate) fn switch_bot_mode(&mut self, bots: bool, content: &Entity<MainView>, window: &mut Window, cx: &mut App) {
        if bots {
            // Only an explicit return to the tab can resume a previously opened Bot.
            if let Some(bot) = self.workbench.bots.last.clone()
                && self.workbench().is_some_and(|w| w.read(cx).bots.read(cx).chat_name(&bot.id).is_some()) {
                self.open_bot(&bot, content, window, cx);
            }
            return;
        }
        self.cancel_bot_open();
        let Some((cwd, selection)) = self.workbench.bots.project.take() else { return; };
        self.retire_recovery_display(cx);
        self.retire_selection_display(cx);
        self.notice = self.chat.restore_project_chat(cwd, selection).err();
        self.sync_catalog_drafts();
        self.update_panel(cx);
        self.dirty = true;
    }

    fn sync_catalog_drafts(&mut self) {
        self.draft_catalog.retire();
        self.recovered_drafts = Some(self.chat.workbench_local_drafts().map(str::to_owned).collect());
    }

    pub(super) fn begin_sidebar_catalog_open(&mut self, target: &ConversationTarget, label: &str, generation: u64, resume: bool,
        exposed: bool, content: &Entity<MainView>, window: &mut Window, cx: &mut App) -> Result<(), &'static str> {
        if !self.chat.catalog_source_ready() {
            return Err(if self.chat.catalog_host_selection_pending() { BUSY } else { SOURCE });
        }
        self.catalog_editor(self.chat.selection(), exposed, content, window, cx)?;
        self.submit_sidebar_catalog_open(target, label, generation, resume, cx)
    }

    fn submit_sidebar_catalog_open(&mut self, target: &ConversationTarget, label: &str, generation: u64, resume: bool,
        cx: &mut App) -> Result<(), &'static str> {
        let source_was_catalog = self.chat.selection().is_some_and(|s| self.chat.catalog.contains(&s.target));
        self.chat.begin_catalog_open(target.clone(), label, generation, source_was_catalog, resume).map_err(|_| FAILED)?;
        self.update_panel(cx);
        self.notice = None;
        self.dirty = true;
        Ok(())
    }

    fn sidebar_selection_conflict(&self) -> bool {
        self.workbench_destination_pending() || self.pending_jump.is_some()
    }

    fn sidebar_source_discarding(&self, source: Option<&Selection>) -> bool {
        // Other selection holds are already represented in BackendChat.
        source.is_some_and(|s| self.drafts.discarding(&s.target.cwd, &s.route))
    }

    pub(super) fn catalog_editor(&self, source: Option<&Selection>, exposed: bool, content: &Entity<MainView>, window: &mut Window,
        cx: &mut App) -> Result<(), &'static str> {
        self.sidebar_editor(exposed, content, window, cx)?;
        if self.sidebar_source_discarding(source) { return Err(BUSY); }
        Ok(())
    }

    fn sidebar_editor(&self, exposed: bool, content: &Entity<MainView>, window: &mut Window,
        cx: &mut App) -> Result<(), &'static str> {
        if !exposed || cx.has_active_drag() || gpui_base::active_focus_trap(window, cx).is_some()
        {
            return Err(BLOCKED);
        }
        if self.sidebar_selection_conflict() { return Err(BUSY); }
        // Route binding parks the original editor and all its media. Check
        // actual marked text, without requiring an editor or journal receipt.
        if self.panel.update(cx, |view, cx| view.question_composing(window, cx))
            || content.update(cx, |view, cx| view.backend_draft_has_preedit(window, cx))
        {
            return Err(IME);
        }
        Ok(())
    }

    pub(super) fn catalog_navigation_tick(&mut self, _exposed: bool, _content: &Entity<MainView>, _window: &mut Window, _cx: &mut App) {
        if self.pending_sidebar_open.is_none() && !self.catalog_navigation_pending() { return; }
        self.recheck_catalog_navigation();
    }

    fn recheck_catalog_navigation(&mut self) {
        if self.pending_sidebar_open.as_ref().is_some_and(|pending|
            pending.revision != self.chat.selection_revision() || self.owner.borrow().state() != OwnerState::Ready
            || match &pending.intent {
                SidebarOpen::Bot(_) => false,
                SidebarOpen::Catalog { target, generation, .. } => self.chat.catalog.disproves(target, *generation)
                    || self.chat.catalog_route(target).is_none(),
                SidebarOpen::Route { route, target, .. } => self.local_draft_discarded(&target.cwd, route)
                    || self.chat.sidebar_route_target(route).map_or_else(
                        || target.cwd != self.chat.cwd() || target.session_path.is_some() || !self.chat.is_unallocated_route(route),
                        |now| now != target),
            })
        {
            self.pending_sidebar_open = None;
            self.chat.retire_catalog_open(false);
        }
        let Some(flight) = self.chat.catalog_open() else { return; };
        let source_missing = flight.source_was_catalog && flight.source().is_some_and(|s|
            self.chat.catalog.disproves(&s.target, flight.generation()));
        // A permanent Bot session is indexed by its own Core database.
        let target_missing = self.workbench.bots.opening.as_ref().map(|bot| &bot.target) != Some(flight.target())
            && self.chat.catalog.disproves(flight.target(), flight.generation());
        if source_missing || target_missing
            || self.sidebar_source_discarding(flight.source())
            || self.owner.borrow().state() != OwnerState::Ready
        {
            self.chat.retire_catalog_open(source_missing);
        }
    }

    pub(super) fn catalog_navigation_event(&mut self, event: &OwnerEvent, exposed: bool, cx: &mut App) {
        let Some(flight) = self.chat.catalog_open() else { return; };
        let cancelled = flight.retired();
        let previous_cwd = self.chat.cwd().to_owned();
        let history_floor = self.chat.tickets().get();
        let superseded = self.pending_sidebar_open.is_some();
        let source = self.workbench.bots.opening.as_ref().and_then(|_| self.chat.selection().cloned());
        let Some(result) = self.chat.catalog_open_event(event, superseded) else { return; };
        let opening = self.workbench.bots.opening.take();
        if let Some(pending) = &mut self.pending_sidebar_open {
            // Only this matched settlement can carry the intent across the
            // source's re-registration revision (or a proven local rejection).
            pending.revision = self.chat.selection_revision();
        }
        match &result {
            Ok(selection) => {
                self.retire_recovery_display(cx);
                self.retire_selection_display(cx);
                if previous_cwd != self.chat.cwd() { self.sync_catalog_drafts(); }
                if let Some(bot) = opening {
                    // A → B keeps the original project, including a blank workspace.
                    self.workbench.bots.project.get_or_insert((previous_cwd, source));
                    self.workbench.bots.last = Some(bot);
                }
                self.unread_selection = selection.target.session_path.as_deref().and_then(|path|
                    self.unread.receipt_for(&selection.target.cwd, path, selection.target.session_id.as_deref()))
                    .and_then(|unread| self.chat.unread_history_ticket(history_floor).ok().map(|ticket| (selection.clone(), unread, ticket)));
            }
            Err(_) if opening.is_some() => {
                if !cancelled && !superseded { self.bot_notice(FAILED, cx); }
            }
            Err(_) if !superseded && exposed && self.session_menu.is_none() => self.notice = Some(FAILED),
            Err(_) => {},
        }
        self.session_menu_catalog_result(result.as_ref().map_err(|error| *error));
        self.update_panel(cx);
        self.dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::{backend_interactions::InteractionPanel, media_dialog::MediaDialog};
    use gpui::{AppContext, WindowOptions};
    use pion_native_dev::{agent_client::ReadOnlyPaths, agent_wire::AgentMethod as Method,
        conversation_state::DraftReceipt, read_only_owner::ReadOnlyOwner};
    use std::{cell::RefCell, fs, path::PathBuf, rc::Rc, thread, time::{Duration, Instant, SystemTime}};

    const DRAFT: &str = "local-draft:12345678-1234-4234-8234-123456789abc";

    // Use the existing real stdio owner, with a private fixture that never
    // starts an SDK. Status releases one captured request; the Send is held
    // separately until all Selects have settled.
    const PEER: &str = r#"
const fs = require('node:fs');
const assert = require('node:assert/strict');
function read(n) {
  const b = Buffer.alloc(n);
  for (let i = 0; i < n;) {
    const count = fs.readSync(0, b, i, n - i);
    if (!count) process.exit(1);
    i += count;
  }
  return b;
}
function write(value) {
  const b = Buffer.from(JSON.stringify(value)), head = Buffer.alloc(4);
  head.writeUInt32BE(b.length);
  fs.writeSync(1, head);
  fs.writeSync(1, b);
}
const reply = (id, value) => write({kind:'response', id, ok:true, value});
const held = [], selects = [];
let scans = 0, heldSend, child;
const favorites = ['/logs/local.jsonl', '/logs/B.jsonl',
  {cwd:'/catalog', sessionPath:'/logs/B.jsonl', favorite:false}];
const snapshotId = 'aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa';
for (;;) {
  const f = JSON.parse(read(read(4).readUInt32BE()));
  const {id, params:p} = f;
  switch (f.kind) {
    case 'desktop-hello':
      write(f);
      write({kind:'desktop-selected', major:1, minor:0, families:['agent','control']});
      break;
    case 'desktop-accept': write({kind:'ready', agentEnabled:true}); break;
    case 'request':
      switch (f.method) {
        case 'session.list':
          reply(id, heldSend && p.cwd !== '/catalog' && !p.cwd.startsWith('/bots/')
            ? [{id:'local', path:'/logs/local.jsonl', projectCwd:p.cwd, name:'Local'}] : []);
          break;
        case 'session.state': reply(id, null); break;
        case 'project.trust.get':
          reply(id, {cwd:p.cwd, decision:'trusted', requiresTrust:false, source:'not-required'}); break;
        case 'permission.policy.get':
          reply(id, {cwd:p.cwd, source:'default', rules:Object.fromEntries(
            ['read','write','shell','network','external'].map(k => [k, 'ask']))}); break;
        case 'project.catalog': {
          const items = [{kind:'project', cwd:'/catalog', name:'project'},
            {kind:'worktree', projectCwd:'/catalog', cwd:'/catalog', name:'main'},
            ...['A','B', ...(scans++ === 0 ? ['C'] : [])].map(id =>
              ({kind:'session', cwd:'/catalog', path:`/logs/${id}.jsonl`, id, label:id}))];
          if (scans > 1) items.push({kind:'unavailable', cwd:'/catalog'});
          reply(id, {generation:p.generation, offset:0, nextOffset:null, items});
          break;
        }
        case 'display.read': reply(id, {version:1, state:'ready'}); break;
        case 'display.collections': {
          assert(!('cwd' in p));
          const page = {version:1, kind:p.kind, snapshotId, total:favorites.length};
          if (p.kind === 'favorite-snapshot') reply(id, page);
          else {
            assert.equal(p.kind, 'favorite-paths');
            assert.equal(p.snapshotId, snapshotId);
            const items = favorites.slice(p.offset, p.offset + 2);
            const end = p.offset + items.length;
            reply(id, {...page, offset:p.offset, items, nextOffset:end < favorites.length ? end : null});
          }
          break;
        }
        case 'display.favorite.set':
          assert.deepEqual(selects, [null]);
          assert.deepEqual(p, {snapshotId, cwd:'/catalog', sessionPath:'/logs/A.jsonl', favorite:favorites.length === 3});
          if (p.favorite) favorites.push({cwd:p.cwd, sessionPath:p.sessionPath, favorite:true});
          else favorites.pop();
          reply(id, {version:1, ...p});
          break;
        case 'conversation.select':
          if (selects.length) assert(heldSend);
          selects.push(p.target.sessionId);
          held.push(() => reply(id, {phase:'accepted', target:p.target}));
          break;
        case 'conversation.send':
          assert.equal(heldSend, undefined);
          assert.deepEqual(selects, [null]);
          assert.equal(p.target.sessionId, null);
          assert.equal(p.message, 'held source send');
          heldSend = () => write({kind:'response', id, ok:false, error:'operation-failed'});
          child = {id:'child', name:'Reader', backendId:'b', runtimeId:'r', parentToolCallId:'call',
            cwd:p.target.cwd, parentSessionPath:'/logs/local.jsonl', parentSessionId:'local',
            status:'running', truncated:false, revision:1};
          write({kind:'event', sequence:1, channel:'pion:subagent-sessions', value:null});
          break;
        case 'business.request': {
          assert.equal(p.target, null);
          assert.equal(p.domain, 'tasks');
          assert.equal(p.operation, 'subagent.sidebar');
          const payload = {readOnly:true, revision:1, sessions:[child]};
          if (p.args.id) {
            assert.deepEqual(p.args, {id:'child', backendId:'b', runtimeId:'r', parentToolCallId:'call', revision:null});
            payload.session = {...child, rows:[{id:'a', kind:'assistant', text:'result'}]};
          }
          reply(id, {...p, payload});
          break;
        }
        case 'drafts.discardLocal':
          held.push(() => write({kind:'response', id, ok:false, error:'operation-busy'}));
          break;
        case 'session.history.page': assert(['local', 'C', 'bot-a', 'bot-b'].includes(p.target.sessionId)); reply(id, null); break;
        case 'control.status':
          if (held.length) held.shift()();
          else { assert(heldSend); heldSend(); heldSend = undefined; }
          reply(id, null);
          break;
        default: throw new Error(`unexpected request: ${f.method}`);
      }
      break;
    case 'shutdown':
      assert.deepEqual(selects, [null, 'local', null, 'A', null, 'C', 'bot-a', 'bot-b', 'C']);
      assert.equal(held.length, 0);
      assert.equal(heldSend, undefined);
      write({kind:'stopped'});
      process.exit(0);
    default: throw new Error(`unexpected frame: ${f.kind}`);
  }
}
"#;

    #[track_caller]
    fn pump_until(workspace: &mut Workspace, cx: &mut App, done: impl Fn(&Workspace) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !done(workspace) {
            let events = workspace.owner.borrow_mut().poll();
            for event in events {
                assert!(!matches!(event, OwnerEvent::Fault { .. } | OwnerEvent::Rejected { .. }), "{event:?}");
                workspace.chat.catalog.observe(&event);
                workspace.children.observe(&event);
                workspace.favorites.event(&mut workspace.owner.borrow_mut(), &workspace.chat.tickets(), &event);
                workspace.recheck_catalog_navigation();
                workspace.catalog_navigation_event(&event, true, cx);
                workspace.drafts.handle_event(workspace.chat.epoch(), &event);
                workspace.chat.handle_event_with_sidebar_open(event, workspace.pending_sidebar_open.is_some());
            }
            workspace.children.tick(&mut workspace.owner.borrow_mut(), true);
            assert!(Instant::now() < deadline, "fixture receipt did not settle");
            thread::sleep(Duration::from_millis(1));
        }
    }

    fn release(workspace: &Workspace) {
        let tickets = workspace.chat.tickets();
        let ticket = tickets.get() + 1;
        tickets.set(ticket);
        workspace.owner.borrow_mut().read(Method::Status, serde_json::Value::Null, ticket).unwrap();
    }

    fn publish(workspace: &mut Workspace, cx: &mut App) {
        let revision = workspace.chat.catalog.revision();
        workspace.chat.catalog.refresh();
        workspace.chat.tick_catalog();
        pump_until(workspace, cx, |w| w.chat.catalog.revision() > revision);
    }

    fn drain(workspace: &mut Workspace, cx: &mut App) {
        let Some(SidebarOpen::Catalog { target, label, generation }) = workspace.take_ready_sidebar_open()
        else { panic!("expected a ready catalog click"); };
        workspace.submit_sidebar_catalog_open(&target, &label, generation, true, cx).unwrap();
        assert!(workspace.take_ready_sidebar_open().is_none());
    }

    #[test]
    #[ignore = "requires explicit PION_WIRE_TEST_NODE; uses a synthetic stdio peer, no SDK"]
    fn select_and_editor_busy_preserve_last_click_across_partial_catalog_and_superseded_ack() {
        let node = PathBuf::from(std::env::var_os("PION_WIRE_TEST_NODE").expect("explicit Node"));
        let root = std::env::temp_dir().join(format!("pion-catalog-open-{}-{}", std::process::id(),
            SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir(&root).unwrap();
        let entry = root.join("peer.cjs");
        fs::write(&entry, PEER).unwrap();
        let paths = ReadOnlyPaths { node, entry: entry.clone(), runtime_entry: entry, user_data: root.clone(),
            sdk_agent_dir: root.clone(), catalog_coding_root: None, catalog_ai_root: None, preview_executable: None,
            external_opener: None, node_pty_root: None, notification_executable: None };
        gpui_platform::headless().run(move |cx| {
            gpui_base::init(cx);
            let owner = Rc::new(RefCell::new(ReadOnlyOwner::new_interactive(8)));
            let cwd = root.to_str().unwrap();
            let startup = super::super::Startup::new(owner.clone(), paths.clone(), Some(cwd.to_owned())).unwrap();
            owner.borrow_mut().connect(paths).unwrap();
            let mut workspace = None;
            let mut content = None;
            let window = cx.open_window(WindowOptions::default(), |window, cx| {
                let panel = cx.new(|cx| InteractionPanel::new(window, cx));
                let dialog = cx.new(|cx| MediaDialog::new(window, cx, false));
                let auth = cx.new(|cx| InteractionPanel::new(window, cx));
                let terminal = startup.terminal(cx);
                workspace = Some(startup.attach(panel, dialog, auth, terminal, cx));
                let view = cx.new(|cx| MainView::new(window, cx, Default::default(), Default::default(), Default::default(), false, Default::default()));
                content = Some(view.clone());
                cx.new(|cx| gpui_base::Root::new(view, window, cx))
            }).unwrap();
            let mut w = workspace.unwrap();
            pump_until(&mut w, cx, |w| w.owner.borrow().state() == OwnerState::Ready);
            publish(&mut w, cx);
            // Capture the same exact row identities that were painted before
            // the next reader publication; this test leaves Sidebar out of scope.
            let clicks: Vec<_> = w.chat.catalog.snapshot().unwrap().projects[0].branches[0].sessions.iter()
                .map(|s| (s.target.clone(), s.label.clone())).collect();
            let [a, b, c] = clicks.as_slice() else { panic!("expected A/B/C"); };

            w.chat.select_draft(DRAFT).unwrap();
            release(&w);
            pump_until(&mut w, cx, |w| w.chat.can_send());
            // Star and unstar a foreign row with a draft open. Both writes use
            // the real worktree without issuing any conversation.select.
            use crate::sidebar::{favorites::FavoriteStatus, organizer::{SessionMenuIntent, SessionMenuOperation}};
            let content = content.unwrap();
            let parked = w.chat.selection().unwrap().clone();
            w.favorites.sync(&mut owner.borrow_mut(), &w.chat.tickets(), false);
            let ready = |w: &Workspace| w.favorites.project().status == FavoriteStatus::Ready;
            pump_until(&mut w, cx, ready);
            let paths = w.favorites.project().paths;
            assert!(paths.contains(cwd, "/logs/local.jsonl"));
            assert!(!paths.contains("/catalog", "/logs/B.jsonl"));
            let click = |w: &mut Workspace, cx: &mut App, intent: &SessionMenuIntent| {
                cx.update_window(window.into(), |_, window, cx| w.start_session_menu(intent, true, &content, window, cx)).unwrap();
            };
            let add = SessionMenuIntent { epoch: w.chat.epoch(), cwd: cwd.into(), label: a.1.clone(),
                selection: Some((parked.revision, parked.target.clone())), target: a.0.clone(),
                route: w.chat.catalog_route(&a.0).unwrap(), operation: SessionMenuOperation::Favorite(true), drop_target: None };
            let mut remove = SessionMenuIntent { operation: SessionMenuOperation::Favorite(false), ..add.clone() };
            let starred = |w: &Workspace| w.favorites.project().paths.contains("/catalog", "/logs/A.jsonl");
            for quick in [true, false] {
                click(&mut w, cx, &add);
                assert!(w.favorites.project().status == FavoriteStatus::Saving);
                pump_until(&mut w, cx, starred);
                if quick {
                    // Already visible while the next writable snapshot is paging in.
                    assert!(w.favorites.project().status == FavoriteStatus::Loading);
                } else {
                    pump_until(&mut w, cx, ready);
                    publish(&mut w, cx);
                    assert!(w.chat.catalog.session(&a.0).is_some() && w.chat.catalog.notice().is_some());
                    // Ignore unrelated selection changes, but reject a replaced row at the same path.
                    remove.selection = None;
                    let mut stale = remove.clone();
                    stale.target.session_id = Some("replaced".into());
                    click(&mut w, cx, &stale);
                    assert!(w.notice.is_some() && ready(&w) && starred(&w));
                }
                click(&mut w, cx, &remove);
                assert_eq!(w.notice, None);
                pump_until(&mut w, cx, ready);
                assert!(!starred(&w));
                assert_eq!(w.chat.selection(), Some(&parked));
                assert!(!w.catalog_navigation_pending() && !w.session_menu_pending());
            }
            let mode = w.chat.current_mode().unwrap();
            w.chat.send(DRAFT, DraftReceipt { revision: 1, text: "held source send".into(),
                attachment_ids: vec![], reference_ids: vec![] }, mode).unwrap();
            // The peer publishes the saved row only after seeing the Send.
            w.chat.refresh_list().unwrap();
            pump_until(&mut w, cx, |w| w.chat.registered_session_targets().any(|(_, t)| t.session_id.as_deref() == Some("local")));
            let (route, target) = w.chat.registered_session_targets().next().unwrap();
            let (route, target) = (route.to_owned(), target.clone());
            assert!(w.chat.mutation_pending() && !w.catalog_source_pending());
            w.chat.set_draft_transaction_hold(true);
            assert!(!w.sidebar_open_needs_handoff());
            w.active = false;
            cx.update_window(window.into(), |_, window, cx| {
                assert!(!window.is_visible(), "headless window stays hidden");
                assert!(w.sidebar_editor(true, &content, window, cx).is_ok(),
                    "a captured row click survives workspace/window focus changes");
                w.request_sidebar_session(Some(a.clone()), None, true, &content, window, cx);
                assert!(w.pending_sidebar_open.is_some(), "accepted click reaches the existing handoff slot");
                w.catalog_navigation_tick(false, &content, window, cx);
                w.drain_sidebar_session(false, &content, window, cx);
                assert!(w.pending_sidebar_open.is_some(), "display pause retains the exact accepted intent");
            }).unwrap();
            assert!(w.take_ready_sidebar_open().is_none(), "catalog waits for the real host hold");
            cx.update_window(window.into(), |_, window, cx| {
                w.request_sidebar_session(Some((target, "Local".into())), Some(&route), true, &content, window, cx);
            }).unwrap();
            assert_eq!(w.chat.route(), Some(route.as_str()), "ordinary selection switches display under the host hold");
            assert!(w.pending_sidebar_open.is_none(), "the newer click replaces the undispatched catalog intent");
            assert!(w.chat.mutation_pending() && !w.chat.session_selection_pending());
            w.chat.set_draft_transaction_hold(false);
            assert!(w.chat.session_selection_pending());
            release(&w);
            pump_until(&mut w, cx, |w| !w.chat.session_selection_pending() && !w.children.labels.is_empty());

            // Read a child during an in-flight parent Send. Neither the read nor
            // clicking the parked parent should dispatch another Select.
            let parked = w.chat.selection().unwrap().clone();
            let child = w.children.labels[0].key.clone();
            assert_eq!(child.parent, parked.target);
            w.children.select(Some(child));
            pump_until(&mut w, cx, |w| w.children.body.is_some());
            assert_eq!(w.children.body.as_ref().unwrap().rows[0].text, "result");
            cx.update_window(window.into(), |_, window, cx| {
                w.request_sidebar_session(Some((parked.target.clone(), "Local".into())), Some(&route), true, &content, window, cx);
            }).unwrap();
            assert!(w.children.selected.is_none() && w.chat.mutation_pending());
            assert_eq!(w.chat.selection(), Some(&parked));

            w.chat.select_draft(DRAFT).unwrap();
            assert!(w.chat.session_selection_pending() && !w.catalog_navigation_pending());
            assert!(!w.sidebar_open_needs_handoff() && w.catalog_source_pending());
            assert!(w.stage_sidebar_open(Some(a.clone()), None, false).unwrap());
            assert!(w.take_ready_sidebar_open().is_none(), "catalog must wait for the source Select ACK");
            w.drafts.discard_local(&mut owner.borrow_mut(), &w.chat.tickets(), cwd, DRAFT, None).unwrap();
            release(&w); // exact source Select ACK
            pump_until(&mut w, cx, |w| !w.chat.session_selection_pending());
            assert!(!w.chat.catalog_host_selection_pending() && w.sidebar_source_discarding(w.chat.selection()));
            assert!(w.take_ready_sidebar_open().is_none());
            assert_eq!(w.pending_sidebar_open.as_ref().unwrap().intent.target(), &a.0);
            // The editor owner alone still admits another click, with no
            // catalog flight yet. Returning to A replaces B in the same slot.
            assert!(w.sidebar_open_needs_handoff());
            assert!(w.stage_sidebar_open(Some(b.clone()), None, false).unwrap());
            assert!(w.stage_sidebar_open(Some(a.clone()), None, false).unwrap());
            release(&w); // exact editor operation receipt
            pump_until(&mut w, cx, |w| !w.sidebar_source_discarding(w.chat.selection()));
            cx.update_window(window.into(), |_, window, cx| {
                w.drain_sidebar_session(false, &content, window, cx);
                assert!(w.pending_sidebar_open.is_some());
                assert!(!w.catalog_navigation_pending(), "paused intent has not dispatched");
                w.drain_sidebar_session(true, &content, window, cx);
                w.drain_sidebar_session(true, &content, window, cx);
                assert!(w.pending_sidebar_open.is_none(), "resumed intent dispatches only once");
                w.catalog_navigation_tick(false, &content, window, cx);
            }).unwrap();
            assert_eq!(w.chat.catalog_open().unwrap().target(), &a.0);

            publish(&mut w, cx);
            assert!(!w.chat.catalog.disproves(&c.0, w.chat.catalog.generation()),
                "partial publication keeps the previously captured row eligible");
            assert!(w.stage_sidebar_open(Some(b.clone()), None, false).unwrap());
            assert!(w.stage_sidebar_open(Some(c.clone()), None, false).unwrap());
            publish(&mut w, cx); // an even newer partial is still not a removal
            release(&w); // exact accepted A ACK must only restore the source
            pump_until(&mut w, cx, |w| !w.catalog_navigation_pending());
            assert_eq!(w.chat.route(), Some(DRAFT));
            assert_eq!(w.chat.cwd(), cwd);
            assert!(w.chat.history().is_none() && !w.chat.advance_row_open());
            assert!(w.take_ready_sidebar_open().is_none(), "exact source restore still owns selection");
            let pending = w.pending_sidebar_open.as_ref().unwrap();
            assert_eq!(pending.intent.target(), &c.0);
            assert!(pending.follows_catalog_select);
            release(&w);
            pump_until(&mut w, cx, |w| !w.chat.catalog_host_selection_pending());
            assert!(w.chat.mutation_pending(), "recovering the source Select must leave the older Send pending");
            drain(&mut w, cx);
            assert_eq!(w.chat.catalog_open().unwrap().target(), &c.0);
            release(&w);
            pump_until(&mut w, cx, |w| !w.catalog_navigation_pending());
            let selected = w.chat.selection().unwrap().clone();
            assert_eq!(selected.target, c.0);
            assert!(w.chat.mutation_pending(), "catalog Select adopted while the original Send is still in flight");
            // The permanent sessions are not rows in the ordinary project catalog.
            // Only their exact Select ACK can light a card, and A → B must keep C parked.
            for id in ["bot-a", "bot-b"] {
                let bot = BotOpen { id: id.into(), name: "同名".into(), target: ConversationTarget {
                    cwd: format!("/bots/{id}"), session_path: Some(format!("/bots/{id}/main.jsonl")), session_id: Some(id.into()),
                }};
                let previous = w.chat.selection().cloned();
                cx.update_window(window.into(), |_, window, cx| w.open_bot(&bot, &content, window, cx)).unwrap();
                assert_eq!(w.chat.selection(), previous.as_ref());
                assert_ne!(w.active_bot().map(|b| b.id.as_str()), Some(id));
                release(&w);
                pump_until(&mut w, cx, |w| !w.catalog_navigation_pending() && w.chat.listed());
                assert_eq!(w.active_bot().unwrap().id, id);
                assert_eq!(w.chat.selection().unwrap().target, bot.target);
            }
            cx.update_window(window.into(), |_, window, cx| w.switch_bot_mode(false, &content, window, cx)).unwrap();
            assert!(w.active_bot().is_none());
            release(&w);
            pump_until(&mut w, cx, |w| !w.chat.catalog_host_selection_pending() && w.chat.listed());
            let restored = w.chat.selection().unwrap();
            assert_eq!((&restored.route, &restored.target), (&selected.route, &selected.target));
            assert!(restored.revision > selected.revision);
            let selected = restored.clone();
            release(&w); // original Send receipt, not another Select
            pump_until(&mut w, cx, |w| !w.chat.mutation_pending());
            assert_eq!(w.chat.selection(), Some(&selected));
            assert!(w.stage_sidebar_open(Some(a.clone()), None, false).unwrap());
            w.pending_sidebar_open.as_mut().unwrap().revision -= 1;
            w.recheck_catalog_navigation();
            assert!(w.pending_sidebar_open.is_none(), "changed selection retires its old intent");
            w.stage_sidebar_open_intent(SidebarOpen::Route {
                route: "session:removed".into(), target: a.0.clone(), new_draft: false,
            }).unwrap();
            w.recheck_catalog_navigation();
            assert!(w.pending_sidebar_open.is_none(), "removed route retires its accepted intent");
            assert!(w.stage_sidebar_open(Some(a.clone()), None, false).unwrap());
            owner.borrow_mut().request_shutdown();
            w.recheck_catalog_navigation();
            assert!(w.pending_sidebar_open.is_none(), "closing owner retires pending intent");
            assert_eq!(w.stage_sidebar_open(Some(a.clone()), None, false), Err(SOURCE));
            assert_eq!(w.chat.selection(), Some(&selected));
            owner.borrow_mut().finish_blocking().unwrap();
            fs::remove_dir_all(root).unwrap();
            cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
        });
    }
}
