//! Stable picker rows, exact command choices and the visible control projection.
use std::{collections::HashSet, hash::Hash, rc::Rc};

use super::{
    APPLY_FAILED, APPLY_NOT_SENT, Apply, BackendModels, CATALOG_ONLY, Choice, CommandNavigation,
    Display, ExactParameter, Flight, MODEL_PARAMETER_NOT_APPLIED, ModelAction, ModelSearch,
    ModelSearchKind, NO_MODEL_RUNTIME, NOT_SENT, Page, READ_FAILED, THINKING_PARAMETER_NOT_APPLIED,
    ThinkingScale,
};

impl Display {
    fn direct_thinking(&self) -> bool {
        self.search.is_none() && matches!(self.navigation, CommandNavigation::Thinking { level: Some(_) })
    }

    pub(super) fn complete_model_choice(&mut self, apply: &Apply) {
        // Only the latest manual choice can close its own Model opening.
        if self.queued.is_none() && apply.model_opening.is_some() && apply.model_opening == self.search {
            self.complete_search();
        }
    }

    pub(super) fn complete_search(&mut self) {
        if let Some(search) = self.search.take() {
            self.completed_search = Some(search);
        }
    }

    pub(super) fn paging(&self) -> Option<&Page> {
        self.loading.as_ref().or(self.page.as_ref())
    }

    pub(super) fn request_directory(&mut self) {
        if self.catalog_requested { return; }
        self.catalog_requested = true;
        // A Thinking snapshot already includes the first model page.
        if let Some(page) = self.runtime.as_ref().filter(|page| page.next_offset().is_some()) {
            self.loading = Some((**page).clone());
        }
    }

    pub(super) fn request_not_sent(&mut self, read: bool) {
        self.notice = if read { NOT_SENT } else { APPLY_NOT_SENT };
        self.reply_error = None;
        if read {
            self.loading = None;
        }
        if !matches!(self.exact_parameter, Some(ExactParameter::Applied)) {
            self.exact_parameter = None;
        }
    }

    pub(super) fn publish_page(&mut self, latest: &Rc<Page>, publish_models: bool) {
        if publish_models {
            let mut page = latest.as_ref().clone();
            if let Some(old) = self.page.take() {
                page.models = stable_rows(old.models, page.models);
                page.levels = stable_rows(old.levels, page.levels);
            }
            self.page = Some(page);
            self.shown = Some(latest.clone());
            self.refresh_thinking_candidates(&latest.id);
        } else {
            self.publish_values(latest, &latest.id);
        }
    }

    pub(super) fn publish_values(&mut self, latest: &Page, snapshot: &str) {
        if let Some((page, shown)) = self.page.as_mut().zip(self.shown.as_mut())
            && shown.backend == latest.backend
            && (shown.selected != latest.selected || shown.thinking != latest.thinking || shown.levels != latest.levels)
        {
            // Current values are independent of replacement model rows.
            let shown = Rc::make_mut(shown);
            if shown.levels != latest.levels {
                page.levels = stable_rows(std::mem::take(&mut page.levels), latest.levels.clone());
                shown.levels.clone_from(&latest.levels);
            }
            shown.selected.clone_from(&latest.selected);
            shown.thinking.clone_from(&latest.thinking);
        }
        self.refresh_thinking_candidates(snapshot);
    }

    fn refresh_thinking_candidates(&mut self, snapshot: &str) {
        let Some((page, shown)) = self.page.as_ref().zip(self.shown.as_ref()) else { return; };
        let mut seen = HashSet::new();
        let levels: Vec<_> = shown.levels.iter().filter(|level| seen.insert(*level))
            .filter_map(|level| Some((page.levels.iter().position(|row| row == level)?, level.clone())))
            .collect();
        if levels.is_empty() {
            self.thinking_candidates = None;
        } else if self.thinking_candidates.as_ref().is_none_or(|(_, stops)| stops != &levels) {
            self.thinking_candidates = Some((snapshot.to_owned(), levels));
        }
    }

    pub(super) fn choice(&self, index: usize, exact_parameter: bool) -> Option<Apply> {
        let page = self.page.as_ref()?;
        let source = if exact_parameter { self.runtime.as_ref()? } else { self.shown.as_ref()? };
        let choice = match self.navigation {
            CommandNavigation::Model { .. } => {
                let model = page.models.get(index)?;
                if !source.models.iter().any(|row| row == model && (exact_parameter || row.visible)) { return None; }
                Choice::Model(model.clone())
            }
            CommandNavigation::Thinking { .. } => {
                let level = page.levels.get(index)?;
                let available = if exact_parameter { source.levels.contains(level) } else {
                    self.thinking_candidates.as_ref()?.1.iter().any(|(row, _)| *row == index)
                };
                if !available { return None; }
                Choice::Thinking(level.clone())
            }
        };
        let model_opening = self.search.filter(|s| !exact_parameter && s.kind == ModelSearchKind::Model);
        Some(Apply { backend: source.backend.clone()?, choice, model_opening })
    }

    /// Resolve only against the latest complete authoritative runtime rows.
    /// Stable display rows may include retired models, so they only supply the
    /// final action index after an exact runtime match has been established.
    pub(super) fn take_exact_parameter_action(&mut self, backend: &str) -> Option<ModelAction> {
        if self.exact_parameter_consumed || self.snapshot_requested {
            return None;
        }
        let runtime = self.runtime.as_ref()?;
        if runtime.backend.as_deref() != Some(backend) { return None; }
        if matches!(self.navigation, CommandNavigation::Model { .. })
            && (runtime.offset.checked_add(runtime.stride)? < runtime.runtime_total
                || runtime.models.len() != runtime.runtime_total)
        {
            return None;
        }
        self.exact_parameter_consumed = true;
        let page = self.page.as_ref()?;
        let action = match &self.navigation {
            CommandNavigation::Model { provider_id: Some(parameter) } => {
                // Neither the slash boundary nor the qualified spelling is unique by construction.
                let mut matches = runtime.models.iter().filter(|model| model.matches_parameter(parameter));
                let (Some(model), None) = (matches.next(), matches.next()) else {
                    self.notice = MODEL_PARAMETER_NOT_APPLIED;
                    return None;
                };
                let index = page.models.iter().position(|row| row == model)?;
                if runtime.selected.as_ref() == Some(model) { Some(ModelAction::Current(index)) }
                else { self.choice(index, true).map(|_| ModelAction::Choose(index)) }
            }
            CommandNavigation::Thinking { level: Some(parameter) } => {
                if !runtime.supports_thinking_argument(parameter) {
                    self.notice = THINKING_PARAMETER_NOT_APPLIED;
                    return None;
                }
                let index = page.levels.iter().position(|level| level == parameter)?;
                if runtime.thinking.as_ref() == Some(parameter) { Some(ModelAction::Current(index)) }
                else { self.choice(index, true).map(|_| ModelAction::Choose(index)) }
            }
            _ => None,
        }?;
        self.exact_parameter = Some(ExactParameter::Action(action));
        Some(action)
    }

    pub(super) fn accept_parameter_apply(&mut self, flight: &Flight) {
        if let (Some(ExactParameter::Applying { backend, choice }), Flight::Apply(Apply {
            backend: accepted_backend, choice: accepted_choice, ..
        })) = (&self.exact_parameter, flight)
            && backend == accepted_backend && choice == accepted_choice
        {
            self.exact_parameter = Some(ExactParameter::Applied);
        }
    }
}

impl BackendModels {
    pub(crate) fn search(&self) -> Option<ModelSearch> { self.display.as_ref()?.search }

    /// Positive exit for this exact opening, scoped just like the active search.
    /// Close, replacement and owner retirement discard both projections.
    pub(crate) fn completed_search(&self) -> Option<ModelSearch> { self.display.as_ref()?.completed_search }

    pub(crate) fn direct_thinking(&self) -> bool { self.display.as_ref().is_some_and(Display::direct_thinking) }

    pub(crate) fn thinking_command_error(&self) -> Option<&'static str> {
        let display = self.display.as_ref().filter(|d| d.direct_thinking())?;
        if self.pending() || display.snapshot_requested || display.exact_parameter.is_some() { return None; }
        match display.notice {
            NOT_SENT | APPLY_NOT_SENT | APPLY_FAILED | READ_FAILED | THINKING_PARAMETER_NOT_APPLIED => Some(display.notice),
            _ if display.shown.as_ref().is_some_and(|p| p.backend.is_none()) => Some(NO_MODEL_RUNTIME),
            _ if display.exact_parameter_consumed => Some("未确认目标思考等级，已保留命令。"),
            _ => None,
        }
    }

    pub(crate) fn thinking_scale(&self) -> Option<ThinkingScale> {
        let display = self.display.as_ref()?;
        if display.folded || display.direct_thinking() || !matches!(display.navigation, CommandNavigation::Thinking { .. }) { return None; }
        let shown = display.shown.as_ref()?;
        let backend = shown.backend.as_ref()?;
        let (snapshot, levels) = display.thinking_candidates.as_ref()?;
        let current = levels.iter().position(|(_, level)| shown.thinking.as_ref() == Some(level));
        let desired = display.queued.as_ref().and_then(|apply| apply.thinking_for(backend))
            .or_else(|| match self.current_flight() {
                Some(Flight::Apply(apply)) => apply.thinking_for(backend),
                _ => None,
            }).and_then(|wanted| levels.iter().position(|(_, level)| level == wanted));
        Some(ThinkingScale { token: self.token, snapshot: snapshot.clone(), levels: levels.clone(), current, desired, confirmed: display.thinking_receipt })
    }

    pub(crate) fn choices_enabled(&self) -> bool {
        self.display.as_ref().filter(|d| !d.folded).and_then(|d| d.shown.as_ref()).is_some_and(|page| page.backend.is_some())
    }

    pub fn controls(&self) -> Option<(String, Vec<(u64, ModelAction, String)>)> {
        let display = self.display.as_ref()?;
        if display.folded || display.direct_thinking() || display.completed_search.is_some() { return None; }
        let title = match &display.navigation {
            CommandNavigation::Model { .. } if display.shown.as_ref().is_some_and(|page| page.backend.is_none()) => "本地模型目录 · 只读",
            CommandNavigation::Model { .. } => "选择会话模型",
            CommandNavigation::Thinking { .. } => "选择思考等级",
        };
        let problem = match display.notice {
            MODEL_PARAMETER_NOT_APPLIED => Some("未找到唯一匹配的模型"),
            THINKING_PARAMETER_NOT_APPLIED => Some("此思考等级不可用"),
            NOT_SENT | APPLY_NOT_SENT | READ_FAILED | APPLY_FAILED => Some(display.notice),
            _ => None,
        };
        let mut actions = Vec::new();
        let mut add = |action, label| actions.push((self.token, action, label));
        add(ModelAction::Close, String::new());
        if matches!(display.navigation, CommandNavigation::Model { .. }) {
            add(ModelAction::Refresh, "刷新".into());
        }
        if let Some((page, shown)) = display.page.as_ref().zip(display.shown.as_ref()) {
            match &display.navigation {
                CommandNavigation::Model { .. } => {
                    let visible: HashSet<_> = shown.models.iter().filter(|model| model.visible).collect();
                    let can_replace = display.queued.is_some() || matches!(self.current_flight(), Some(Flight::Apply(Apply {
                        choice: Choice::Model(_), ..
                    })));
                    for (index, model) in page.models.iter().enumerate() {
                        let Some(&model) = visible.get(model) else { continue; };
                        let action = if !can_replace && self.show_model(&display.selection) && shown.selected.as_ref() == Some(model) { ModelAction::Current(index) }
                            else { ModelAction::Choose(index) };
                        add(action, shown.model_label(model));
                    }
                }
                CommandNavigation::Thinking { .. } => {
                    if let Some(scale) = self.thinking_scale() {
                        for (position, (index, level)) in scale.levels.into_iter().enumerate() {
                            let action = if scale.desired.is_none() && scale.current == Some(position) { ModelAction::Current(index) }
                                else { ModelAction::Choose(index) };
                            add(action, level);
                        }
                    }
                }
            }
        }
        let mut text = title.to_owned();
        let availability = display.shown.as_ref().filter(|page| page.backend.is_none())
            .and_then(|page| matches!(display.navigation, CommandNavigation::Model { .. })
                .then_some(if page.catalog_total > 0 { CATALOG_ONLY } else { NO_MODEL_RUNTIME }));
        if let Some(detail) = problem.or(availability) {
            text.push('\n');
            text.push_str(detail);
        }
        Some((text, actions))
    }
}

fn stable_rows<T: Clone + Eq + Hash>(mut previous: Vec<T>, latest: Vec<T>) -> Vec<T> {
    let mut seen: HashSet<T> = previous.iter().cloned().collect();
    previous.extend(latest.into_iter().filter(|row| seen.insert(row.clone())));
    previous
}
