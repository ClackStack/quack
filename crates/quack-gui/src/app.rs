//! Top-level Elm Architecture (`QuackApp`) driving multi-workspace sessions,
//! Field Guide themes, decision-focus plates, responsive rails, and modals.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use iced::widget::{
    column, container, mouse_area, opaque, operation, row, scrollable, space, stack, text,
    text_editor,
};
use iced::{
    Alignment, Background, Border, Color, Element, Fill, Length, Subscription, Task, Theme,
    clipboard, keyboard, system, time, window,
};
use quack_core::Resume;
use quack_protocol::{
    Answer, ApprovalDecision, ApprovalPolicy, ExportFormat, InputItem, ModelId, Op, ProviderId,
    SecretText, TurnOverrides, WorkMode, WriteScope,
};

use crate::appinfo::SettingControl;
use crate::assets::fonts;
use crate::bridge::{self, BridgeEvent, BridgeHandle};
use crate::commands::{ComposerSuggestion, PaletteEntry, composer_suggestions, palette_entries};
use crate::desktop::{self, Preferences};
use crate::domain::{
    JobCategory, SettingsSection, extract_last_code_block, format_toml_string_array,
    parse_memory_note_body, project_name, summarize_jobs,
};
use crate::hooks_ui::McpBindingRow;
use crate::messages::{
    MemoryEditorTab, MemoryField, Message, ModalKind, PaletteAction, RailTab, UiForms,
};
use crate::session::{HookSetupSignal, PendingRestore, SessionState, TranscriptItem};
use crate::theme::{self, ThemePreference, Tokens};
use crate::views;
use crate::widgets::markdown::{CodeHighlights, HighlightJob, highlight_to_lines};
use crate::{LaunchTarget, OpenError, Payload, RecentFolder, SavedTab, TabId};

/// Root application state for the native `iced` desktop client.
#[derive(Debug)]
pub struct QuackApp {
    bridge: Option<BridgeHandle>,
    sessions: Vec<SessionState>,
    active_tab: Option<TabId>,
    recent: Vec<RecentFolder>,
    highlights: CodeHighlights,

    // Navigation & responsive layout
    rail_tab: RailTab,
    job_filter: Option<JobCategory>,
    collapsed_projects: HashSet<TabId>,
    closing_tabs: HashSet<TabId>,
    window_width: f32,
    window_focused: bool,
    preferences: Preferences,
    left_drawer_open: bool,
    context_rail_collapsed: bool,
    context_drawer_open: bool,

    // Theme, UI scale & animation
    theme_pref: ThemePreference,
    system_dark: bool,
    ui_scale: f32,
    pond_phase: f32,
    river_phase: f32,
    now: Instant,

    // Opening / errors / overlays
    opening: bool,
    open_error: Option<String>,
    active_modal: Option<ModalKind>,
    forms: UiForms,
    toast: Option<(String, Instant)>,
    last_esc_at: Option<Instant>,
    closing_window: Option<window::Id>,
}

impl QuackApp {
    pub fn boot() -> (Self, Task<Message>) {
        Self::boot_with_preferences(Preferences::default())
    }

    pub fn boot_with_preferences(preferences: Preferences) -> (Self, Task<Message>) {
        let restore_maximized = preferences.maximized;
        let app = Self {
            bridge: None,
            sessions: Vec::new(),
            active_tab: None,
            recent: Vec::new(),
            highlights: CodeHighlights::new(),
            rail_tab: RailTab::Projects,
            job_filter: None,
            collapsed_projects: HashSet::new(),
            closing_tabs: HashSet::new(),
            window_width: preferences.width,
            window_focused: true,
            left_drawer_open: false,
            context_rail_collapsed: false,
            context_drawer_open: false,
            theme_pref: preferences.theme.unwrap_or_default(),
            system_dark: false,
            ui_scale: preferences.scale,
            preferences,
            pond_phase: 0.0,
            river_phase: 0.0,
            now: Instant::now(),
            opening: false,
            open_error: None,
            active_modal: None,
            forms: UiForms::default(),
            toast: None,
            last_esc_at: None,
            closing_window: None,
        };
        let init_theme = system::theme().map(Message::SystemThemeChanged);
        let maximize = if restore_maximized {
            window::oldest().and_then(|id| window::maximize(id, true))
        } else {
            Task::none()
        };
        (app, Task::batch([init_theme, maximize]))
    }

    pub fn scale_factor(&self) -> f32 {
        self.ui_scale
    }

    pub fn title(&self) -> String {
        if let Some(session) = self.active_session() {
            let proj = project_name(&session.cwd);
            if session.title.trim().is_empty() {
                format!("{proj} — quack")
            } else {
                format!("{} · {proj} — quack", session.title.trim())
            }
        } else {
            "quack".to_owned()
        }
    }

    pub fn theme(&self) -> Theme {
        theme::iced_theme(self.theme_pref.resolve(self.system_dark))
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let bridge_sub = bridge::subscription().map(Message::Bridge);
        let theme_sub = system::theme_changes().map(Message::SystemThemeChanged);
        let window_sub = window::events().filter_map(|(id, event)| match event {
            window::Event::Resized(size) => Some(Message::WindowResized(size)),
            window::Event::Moved(position) => Some(Message::WindowMoved(position)),
            window::Event::Focused => Some(Message::WindowFocused(true)),
            window::Event::Unfocused => Some(Message::WindowFocused(false)),
            window::Event::FileDropped(path) => Some(Message::FileDropped(path)),
            window::Event::CloseRequested => Some(Message::WindowCloseRequested(id)),
            _ => None,
        });

        let keys_sub = keyboard::listen().filter_map(|event| match event {
            keyboard::Event::KeyPressed {
                key,
                modifiers,
                repeat: false,
                ..
            } => Some(Message::KeyPressed(key, modifiers)),
            _ => None,
        });

        let reduced_motion = self
            .active_session()
            .and_then(|s| s.info.as_ref())
            .is_some_and(|i| i.ui.reduced_motion);

        let any_busy = self.sessions.iter().any(SessionState::is_busy);
        let any_paddling = self.sessions.iter().any(|s| s.plan.contains("[~]"));

        // Smooth 60ms tick for pond ripples / paddling duck / toast expiry, or 500ms tick
        // for live elapsed timers on active turns and tool cards.
        let tick_sub = if ((self.show_welcome_art() || any_paddling) && !reduced_motion)
            || self.toast.is_some()
        {
            time::every(Duration::from_millis(60)).map(Message::Tick)
        } else if any_busy {
            time::every(Duration::from_millis(500)).map(Message::Tick)
        } else {
            Subscription::none()
        };

        Subscription::batch([bridge_sub, theme_sub, window_sub, keys_sub, tick_sub])
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Bridge(event) => self.handle_bridge_event(event),

            Message::SystemThemeChanged(mode) => {
                self.system_dark = matches!(mode, iced::theme::Mode::Dark);
                Task::none()
            }

            Message::WindowResized(size) => {
                let had_drawer = self.left_drawer_open || self.context_drawer_open;
                self.window_width = size.width;
                if size.width > 960.0 {
                    self.left_drawer_open = false;
                }
                if size.width > 1180.0 {
                    self.context_drawer_open = false;
                }
                let focus = if had_drawer && !self.left_drawer_open && !self.context_drawer_open {
                    self.focus_composer_if_ready()
                } else {
                    Task::none()
                };
                let geometry = window::oldest().and_then(move |id| {
                    window::is_maximized(id)
                        .map(move |maximized| Message::WindowGeometry(Some(size), None, maximized))
                });
                Task::batch([focus, geometry])
            }

            Message::WindowGeometry(size, position, maximized) => {
                self.preferences.maximized = maximized;
                if !maximized {
                    if let Some(size) = size
                        && size.width >= 720.0
                        && size.height >= 480.0
                    {
                        self.preferences.width = size.width;
                        self.preferences.height = size.height;
                    }
                    if let Some(position) = position {
                        self.preferences.position = Some((position.x, position.y));
                    }
                }
                Task::none()
            }

            Message::WindowMoved(position) => window::oldest().and_then(move |id| {
                window::is_maximized(id)
                    .map(move |maximized| Message::WindowGeometry(None, Some(position), maximized))
            }),

            Message::WindowFocused(focused) => {
                self.window_focused = focused;
                Task::none()
            }

            Message::WindowCloseRequested(id) => {
                if self.closing_window.is_some() {
                    return Task::none();
                }
                self.closing_window = Some(id);
                window::is_maximized(id)
                    .then(move |maximized| {
                        window::size(id).then(move |size| {
                            window::position(id).map(move |position| {
                                Message::WindowGeometry(Some(size), position, maximized)
                            })
                        })
                    })
                    .chain(Task::done(Message::FinishWindowClose))
            }

            Message::FinishWindowClose => {
                let Some(id) = self.closing_window else {
                    return Task::none();
                };
                if let Err(err) = self.preferences.save() {
                    tracing::warn!(%err, "could not save desktop preferences");
                }
                self.persist_open_tabs();
                if let Some(handle) = &self.bridge {
                    handle.shutdown_all();
                    Task::none()
                } else {
                    window::close(id)
                }
            }

            Message::Tick(now) => {
                self.now = now;
                if self.show_welcome_art() {
                    self.pond_phase = (self.pond_phase + 0.05) % std::f32::consts::TAU;
                }
                if self.sessions.iter().any(|s| s.plan.contains("[~]")) {
                    self.river_phase = (self.river_phase + 0.08) % std::f32::consts::TAU;
                }
                if let Some((_, expires)) = &self.toast
                    && now >= *expires
                {
                    self.toast = None;
                }
                Task::none()
            }

            Message::KeyPressed(key, modifiers) => self.handle_key(key, modifiers),

            Message::CycleTheme => {
                self.theme_pref = self.theme_pref.cycle();
                self.preferences.theme = Some(self.theme_pref);
                self.show_toast(format!("Theme: {}", self.theme_pref.label()));
                Task::none()
            }

            Message::SetTheme(pref) => {
                self.theme_pref = pref;
                self.preferences.theme = Some(pref);
                Task::none()
            }

            Message::AdjustUiScale(delta) => {
                let next = ((self.ui_scale + delta) * 20.0).round() / 20.0;
                self.ui_scale = next.clamp(0.85, 1.30);
                self.preferences.scale = self.ui_scale;
                self.show_toast(format!(
                    "Text scale: {}%",
                    (self.ui_scale * 100.0).round() as u32
                ));
                Task::none()
            }

            Message::ResetUiScale => {
                self.ui_scale = 1.0;
                self.preferences.scale = self.ui_scale;
                self.show_toast("Text scale: 100%".to_owned());
                Task::none()
            }

            Message::PickFolder => {
                if self.opening {
                    return Task::none();
                }
                Task::perform(
                    desktop::dialog::pick_folder("Open project folder", None),
                    Message::FolderPicked,
                )
            }

            Message::FolderPicked(Ok(Some(path))) => {
                self.open_workspace(path, Resume::Latest, true)
            }
            Message::FolderPicked(Ok(None)) => Task::none(),
            Message::FolderPicked(Err(err)) => {
                if self.active_session().is_none() {
                    self.open_error = Some(format!("{err}, or enter a folder path above"));
                    operation::focus(views::welcome::MANUAL_PATH_ID)
                } else {
                    self.show_error_toast(err);
                    Task::none()
                }
            }

            Message::ManualPathChanged(val) => {
                self.forms.manual_path = val;
                Task::none()
            }

            Message::OpenManualPath => {
                let raw = self.forms.manual_path.trim().to_owned();
                if raw.is_empty() {
                    return Task::none();
                }
                self.forms.manual_path.clear();
                self.open_workspace(PathBuf::from(raw), Resume::Latest, true)
            }

            Message::OpenFolder { cwd, resume_latest } => {
                let resume = if resume_latest {
                    Resume::Latest
                } else {
                    Resume::New
                };
                self.open_workspace(PathBuf::from(cwd), resume, true)
            }

            Message::SelectTab(tab) => {
                if self.sessions.iter().any(|s| s.tab == tab) {
                    self.activate_tab(Some(tab));
                    self.persist_open_tabs();
                }
                let scroll = self.active_session().map_or_else(Task::none, |s| {
                    if s.transcript_pinned {
                        snap_transcript_end()
                    } else {
                        operation::scroll_to(
                            views::transcript::TRANSCRIPT_SCROLL_ID,
                            scrollable::AbsoluteOffset {
                                x: 0.0,
                                y: s.transcript_scroll_y,
                            },
                        )
                    }
                });
                Task::batch([scroll, self.focus_composer_if_ready()])
            }

            Message::CloseTab(tab) => {
                self.closing_tabs.insert(tab);
                self.collapsed_projects.remove(&tab);
                let next = self.sessions.iter().find(|s| s.tab != tab).map(|s| s.tab);
                if self.active_tab == Some(tab) {
                    self.activate_tab(next);
                }
                if let Some(handle) = &self.bridge {
                    handle.close_tab(tab);
                }
                self.sessions.retain(|s| s.tab != tab);
                self.persist_open_tabs();
                self.focus_composer_if_ready()
            }

            Message::ReopenTab(tab) => {
                let cwd = self
                    .sessions
                    .iter()
                    .find(|s| s.tab == tab)
                    .map(|s| s.cwd.clone());
                self.closing_tabs.insert(tab);
                self.collapsed_projects.remove(&tab);
                if self.active_tab == Some(tab) {
                    let next = self.sessions.iter().find(|s| s.tab != tab).map(|s| s.tab);
                    self.activate_tab(next);
                }
                if let Some(handle) = &self.bridge {
                    handle.close_tab(tab);
                }
                self.sessions.retain(|s| s.tab != tab);
                if let Some(cwd) = cwd {
                    self.open_workspace(PathBuf::from(cwd), Resume::Latest, true)
                } else {
                    Task::none()
                }
            }

            Message::ToggleProjectCollapsed(tab) => {
                if !self.collapsed_projects.remove(&tab) {
                    self.collapsed_projects.insert(tab);
                }
                Task::none()
            }

            Message::SetRailTab(tab) => {
                self.rail_tab = tab;
                Task::none()
            }
            Message::SetJobFilter(filter) => {
                self.job_filter = filter;
                Task::none()
            }
            Message::OpenJobAgent { tab, index } => {
                self.activate_tab(Some(tab));
                self.persist_open_tabs();
                let tasks = self.open_modal(ModalKind::Tasks);
                self.forms.tasks_selected = Some(index);
                tasks
            }

            Message::ToggleLeftRail => {
                self.left_drawer_open = !self.left_drawer_open;
                if self.left_drawer_open {
                    self.context_drawer_open = false;
                    unfocus_widgets()
                } else {
                    self.focus_composer_if_ready()
                }
            }

            Message::ToggleContextRail => {
                if self.window_width <= 1180.0 {
                    self.context_drawer_open = !self.context_drawer_open;
                    if self.context_drawer_open {
                        self.left_drawer_open = false;
                        return unfocus_widgets();
                    }
                } else {
                    self.context_rail_collapsed = !self.context_rail_collapsed;
                }
                self.focus_composer_if_ready()
            }

            // Header & Session actions
            Message::StartRename => {
                if let Some(s) = self.active_session() {
                    self.forms.rename_draft = s.title.clone();
                    self.forms.renaming_title = true;
                    return Task::batch([
                        operation::focus(views::header::HEADER_RENAME_ID),
                        operation::select_all(views::header::HEADER_RENAME_ID),
                    ]);
                }
                Task::none()
            }
            Message::RenameChanged(val) => {
                self.forms.rename_draft = val;
                Task::none()
            }
            Message::CommitRename => {
                self.forms.renaming_title = false;
                let next = self.forms.rename_draft.trim().to_owned();
                if !next.is_empty() {
                    self.send_active_op(Op::SetTitle { title: next });
                }
                self.focus_composer_if_ready()
            }
            Message::CancelRename => {
                self.forms.renaming_title = false;
                self.focus_composer_if_ready()
            }

            Message::NewJob => {
                if let Some(s) = self.active_session_mut() {
                    s.switching = true;
                }
                self.send_active_op(Op::NewSession);
                self.send_active_op(Op::ListSessions);
                self.focus_composer_if_ready()
            }
            Message::ResumeSession(id) => {
                if let Some(s) = self.active_session_mut() {
                    s.switching = true;
                }
                self.send_active_op(Op::ResumeSession { id });
                self.focus_composer_if_ready()
            }
            Message::ForkSession => {
                self.send_active_op(Op::ForkSession { title: None });
                self.send_active_op(Op::ListSessions);
                self.focus_composer_if_ready()
            }
            Message::ForkWorktree => {
                self.send_active_op(Op::ForkWorktree { name: None });
                Task::none()
            }
            Message::TryAnotherModel => {
                self.send_active_op(Op::ForkSession { title: None });
                self.send_active_op(Op::ListSessions);
                self.show_toast("Forked job — choose another model".to_owned());
                self.open_modal(ModalKind::Models)
            }
            Message::RefreshSessions => {
                self.send_active_op(Op::ListSessions);
                Task::none()
            }
            Message::ExportSession(format) => {
                let Some(active) = self.active_session() else {
                    return Task::none();
                };
                let tab = active.tab;
                let session = active.session_id.clone();
                let directory = PathBuf::from(&active.cwd);
                let (label, extension) = match format {
                    ExportFormat::Markdown => ("Markdown", "md"),
                    ExportFormat::Json => ("JSON", "json"),
                };
                Task::perform(
                    desktop::dialog::save_file(
                        "Export session",
                        Some(directory),
                        format!("quack-session.{extension}"),
                        label,
                        extension,
                    ),
                    move |result| Message::ExportPathPicked {
                        tab,
                        session: session.clone(),
                        format,
                        result,
                    },
                )
            }
            Message::ExportPathPicked {
                tab,
                session,
                format,
                result,
            } => {
                match result {
                    Ok(Some(path)) => {
                        if self
                            .sessions
                            .iter()
                            .any(|s| s.tab == tab && s.session_id == session)
                        {
                            self.send_tab_op(
                                tab,
                                Op::Export {
                                    format,
                                    path: Some(path.to_string_lossy().into_owned()),
                                },
                            );
                        } else {
                            self.show_toast(
                                "The session changed while the export dialog was open".to_owned(),
                            );
                        }
                    }
                    Ok(None) => {}
                    Err(err) => self.show_error_toast(err),
                }
                self.focus_composer_if_ready()
            }
            Message::DismissActionError => {
                if let Some(s) = self.active_session_mut() {
                    s.action_error = None;
                }
                self.focus_composer_if_ready()
            }
            Message::DismissIssue(tab) => {
                if let Some(s) = self.sessions.iter_mut().find(|s| s.tab == tab) {
                    s.issue = None;
                    s.action_error = None;
                    s.sign_in_error = None;
                }
                Task::none()
            }
            Message::DismissCompatBanner => {
                self.forms.compat_banner_dismissed = true;
                Task::none()
            }
            Message::DismissUpdateBanner => {
                self.forms.update_banner_dismissed = true;
                Task::none()
            }

            // Composer & turns
            Message::DraftAction(action) => {
                let is_edit = action.is_edit();
                if is_edit {
                    self.forms.suggestion_index = 0;
                    self.forms.suggestions_dismissed_for = None;
                }
                if let Some(s) = self.active_session_mut() {
                    s.draft.perform(action);
                    if is_edit {
                        s.history_cursor = None;
                    }
                    let txt = s.draft.text();
                    let tab = s.tab;
                    if s.workspace_files.is_empty()
                        && txt.contains('@')
                        && let Some(handle) = &self.bridge
                    {
                        handle.list_files(tab, 3000);
                    }
                    // `@path#symbol` live symbol lookup via tree-sitter outline.
                    if let Some(tok) = txt.split_whitespace().last()
                        && let Some(rest) = tok.strip_prefix('@')
                        && let Some((path, sym_q)) = rest.split_once('#')
                        && !path.is_empty()
                        && let Some(handle) = &self.bridge
                    {
                        let q = (!sym_q.is_empty()).then(|| sym_q.to_owned());
                        handle.list_symbols(tab, path.to_owned(), q);
                    }
                }
                Task::none()
            }

            Message::SubmitPrompt => self.submit_active_prompt(),
            Message::SubmitSteer => self.submit_active_steer(),
            Message::ToggleSteerMode => {
                if let Some(s) = self.active_session_mut()
                    && s.is_busy()
                {
                    s.steer_mode = !s.steer_mode;
                }
                self.focus_composer_if_ready()
            }

            Message::InterruptTurn => {
                let interrupt = self
                    .active_tab
                    .map_or_else(Task::none, |tab| self.update(Message::InterruptTab(tab)));
                Task::batch([interrupt, self.focus_composer_if_ready()])
            }

            Message::InterruptTab(tab) => {
                if let Some(s) = self.sessions.iter_mut().find(|s| s.tab == tab) {
                    s.cancel_queued_prompts();
                }
                self.send_tab_op(tab, Op::Interrupt);
                Task::none()
            }

            Message::HistoryStep(up) => {
                if let Some(s) = self.active_session_mut() {
                    s.step_history(up);
                }
                self.focus_composer_if_ready()
            }

            Message::PickAttachment => {
                let directory = self
                    .active_session()
                    .map(|s| PathBuf::from(&s.cwd))
                    .filter(|p| p.is_dir());
                Task::perform(
                    desktop::dialog::pick_file("Attach file or image", directory),
                    Message::AttachmentPicked,
                )
            }

            Message::AttachmentPicked(Ok(Some(path))) => {
                if let Some(tab) = self.active_tab {
                    self.update(Message::AttachPath(tab, path))
                } else {
                    Task::none()
                }
            }
            Message::AttachmentPicked(Ok(None)) => self.focus_composer_if_ready(),
            Message::AttachmentPicked(Err(err)) => {
                self.show_error_toast(err);
                self.focus_composer_if_ready()
            }
            Message::FileDropped(path) => {
                if let Some(tab) = self.active_tab
                    && self.composer_accepts_focus()
                    && path.is_file()
                {
                    self.update(Message::AttachPath(tab, path))
                } else {
                    Task::none()
                }
            }
            Message::AttachPath(tab, path) => {
                if let Some(s) = self.sessions.iter_mut().find(|s| s.tab == tab && !s.closed) {
                    let ext = path
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(str::to_ascii_lowercase)
                        .unwrap_or_default();
                    let p_str = path.display().to_string();
                    if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp") {
                        if !s.attached_images.contains(&p_str) {
                            s.attached_images.push(p_str);
                        }
                    } else {
                        let rel = path
                            .strip_prefix(&s.cwd)
                            .map(|r| r.display().to_string())
                            .unwrap_or(p_str);
                        if !s.attached_files.contains(&rel) {
                            s.attached_files.push(rel);
                        }
                    }
                }
                if self.active_tab == Some(tab) {
                    self.focus_composer_if_ready()
                } else {
                    Task::none()
                }
            }
            Message::PasteComposer => self.active_tab.map_or_else(Task::none, |tab| {
                clipboard::read().map(move |text| Message::ComposerClipboardText(tab, text))
            }),
            Message::ComposerClipboardText(tab, text) => {
                if let Some(text) = text.filter(|text| !text.is_empty()) {
                    let action = text_editor::Action::Edit(text_editor::Edit::Paste(text.into()));
                    if self.active_tab == Some(tab) {
                        return self.update(Message::DraftAction(action));
                    }
                    if let Some(s) = self.sessions.iter_mut().find(|s| s.tab == tab && !s.closed) {
                        s.draft.perform(action);
                    }
                } else if let Some(handle) = &self.bridge {
                    handle.send(bridge::BridgeCommand::PasteImage { tab });
                }
                Task::none()
            }

            Message::RemoveAttachedFile(idx) => {
                if let Some(s) = self.active_session_mut()
                    && idx < s.attached_files.len()
                {
                    s.attached_files.remove(idx);
                }
                self.focus_composer_if_ready()
            }

            Message::RemoveAttachedImage(idx) => {
                if let Some(s) = self.active_session_mut()
                    && idx < s.attached_images.len()
                {
                    s.attached_images.remove(idx);
                }
                self.focus_composer_if_ready()
            }

            Message::InsertMention(path) => {
                if let Some(s) = self.active_session_mut() {
                    let current = s.draft.text();
                    let next = if let Some(pos) = current.rfind('@') {
                        format!("{}@{path} ", &current[..pos])
                    } else {
                        format!("{current}@{path} ")
                    };
                    s.set_draft_text(&next);
                    if !s.attached_files.contains(&path) {
                        s.attached_files.push(path);
                    }
                }
                self.focus_composer_if_ready()
            }

            Message::InsertSymbolMention { path, symbol } => {
                if let Some(s) = self.active_session_mut() {
                    let current = s.draft.text();
                    let next = if let Some(pos) = current.rfind('@') {
                        format!("{}@{path}#{symbol} ", &current[..pos])
                    } else {
                        format!("{current}@{path}#{symbol} ")
                    };
                    s.set_draft_text(&next);
                    if !s.attached_files.contains(&path) {
                        s.attached_files.push(path);
                    }
                }
                self.focus_composer_if_ready()
            }

            Message::InsertSlash(cmd) => {
                self.forms.suggestion_index = 0;
                self.forms.suggestions_dismissed_for = None;
                if let Some(s) = self.active_session_mut() {
                    s.set_draft_text(&format!("{cmd} "));
                }
                self.focus_composer_if_ready()
            }

            Message::StepSuggestion(delta) => {
                if let Some(s) = self.active_session() {
                    let items = composer_suggestions(&s.draft.text(), s);
                    if !items.is_empty() {
                        let len = items.len();
                        let cur = self.forms.suggestion_index.min(len - 1);
                        self.forms.suggestion_index = if delta < 0 {
                            (cur + len - 1) % len
                        } else {
                            (cur + 1) % len
                        };
                    }
                }
                Task::none()
            }

            Message::AcceptSuggestion => self.accept_active_suggestion(false),

            Message::AcceptOrSubmitSuggestion => self.accept_active_suggestion(true),

            Message::DismissSuggestions => {
                if let Some(s) = self.active_session() {
                    self.forms.suggestions_dismissed_for = Some(s.draft.text());
                }
                self.forms.suggestion_index = 0;
                Task::none()
            }

            Message::SetWorkMode(mode) => {
                self.send_active_op(Op::SetWorkMode { mode });
                self.focus_composer_if_ready()
            }
            Message::ToggleApprovalsPicker => {
                self.forms.approvals_picker_open = !self.forms.approvals_picker_open;
                if self.forms.approvals_picker_open {
                    self.forms.thinking_picker_open = false;
                }
                self.focus_composer_if_ready()
            }
            Message::SetApprovalPolicy(policy) => {
                self.forms.approvals_picker_open = false;
                if let Some(s) = self.active_session_mut() {
                    if policy == ApprovalPolicy::Yolo {
                        if s.approvals != ApprovalPolicy::Yolo {
                            s.pre_yolo_approvals = Some(s.approvals);
                        }
                    } else {
                        s.pre_yolo_approvals = None;
                    }
                }
                self.send_active_op(Op::SetApprovalPolicy { policy });
                self.focus_composer_if_ready()
            }
            Message::ToggleYolo(explicit) => {
                self.forms.approvals_picker_open = false;
                let target = if let Some(s) = self.active_session_mut() {
                    let enable = explicit.unwrap_or(s.approvals != ApprovalPolicy::Yolo);
                    if enable {
                        if s.approvals != ApprovalPolicy::Yolo {
                            s.pre_yolo_approvals = Some(s.approvals);
                        }
                        ApprovalPolicy::Yolo
                    } else {
                        s.pre_yolo_approvals.take().unwrap_or(ApprovalPolicy::Ask)
                    }
                } else {
                    return Task::none();
                };
                self.send_active_op(Op::SetApprovalPolicy { policy: target });
                self.focus_composer_if_ready()
            }
            Message::ToggleSandbox => {
                let off = self.active_session().is_some_and(|s| !s.sandbox_off);
                self.send_active_op(Op::SetSandbox { off });
                Task::none()
            }
            Message::ToggleThinkingPicker => {
                self.forms.thinking_picker_open = !self.forms.thinking_picker_open;
                if self.forms.thinking_picker_open {
                    self.forms.approvals_picker_open = false;
                }
                self.focus_composer_if_ready()
            }
            Message::SetReasoningEffort(effort) => {
                self.forms.thinking_picker_open = false;
                self.send_active_op(Op::SetReasoningEffort { effort });
                self.focus_composer_if_ready()
            }
            Message::CycleShowReasoning => {
                if let Some(s) = self.active_session_mut() {
                    s.show_reasoning = s.show_reasoning.cycle();
                    let lbl = s.show_reasoning.label();
                    self.show_toast(format!("Field thoughts: {lbl}"));
                }
                Task::none()
            }
            Message::AcceptPlan(clear_context) => {
                if let Some(s) = self.active_session_mut() {
                    s.plan_review = None;
                }
                self.send_active_op(Op::AcceptPlan {
                    mode: String::new(),
                    clear_context,
                });
                self.focus_composer_if_ready()
            }
            Message::ExitPlanMode => {
                if let Some(s) = self.active_session_mut() {
                    s.plan_review = None;
                }
                self.send_active_op(Op::SetWorkMode {
                    mode: WorkMode::Edit,
                });
                self.focus_composer_if_ready()
            }

            // Transcript & markdown
            Message::TranscriptScrolled(tab, viewport) => {
                if let Some(s) = self.sessions.iter_mut().find(|s| s.tab == tab) {
                    let content_h = viewport.content_bounds().height;
                    let view_h = viewport.bounds().height;
                    let dist_from_bottom = content_h - view_h - viewport.absolute_offset().y;
                    s.transcript_scroll_y = viewport.absolute_offset().y;
                    s.transcript_pinned = dist_from_bottom <= 24.0;
                }
                Task::none()
            }
            Message::JumpToLatest => {
                if let Some(s) = self.active_session_mut() {
                    s.transcript_pinned = true;
                }
                snap_transcript_end()
            }
            Message::Markdown(interaction) => match interaction {
                crate::widgets::markdown::Interaction::OpenLink(uri) => {
                    if let Err(e) = bridge::open_external_url(&uri) {
                        self.show_toast(e);
                    }
                    Task::none()
                }
                crate::widgets::markdown::Interaction::CopyCode(code) => {
                    self.show_toast("Copied code block".to_owned());
                    clipboard::write(code)
                }
            },
            Message::CodeHighlighted(key, lines) => {
                self.highlights.finish(key, lines);
                Task::none()
            }
            Message::CopyText(text, label) => {
                self.show_toast(label);
                clipboard::write(text)
            }
            Message::ToggleTool(id) => {
                if let Some(s) = self.active_session_mut() {
                    s.toggle_tool(id);
                }
                Task::none()
            }
            Message::ToggleReasoning(id) => {
                if let Some(s) = self.active_session_mut() {
                    s.toggle_reasoning(id);
                }
                Task::none()
            }
            Message::ToggleInlineRewind(id) => {
                if self.forms.inline_rewind_item == Some(id) {
                    self.forms.inline_rewind_item = None;
                } else {
                    self.forms.inline_rewind_item = Some(id);
                    self.send_active_op(Op::ListRewindPoints);
                }
                Task::none()
            }
            Message::OpenDiff(path) => {
                self.forms.diff_edit_index = self
                    .active_session()
                    .and_then(|s| s.edited_files.iter().find(|f| f.path == path))
                    .map(|f| f.edits.len().saturating_sub(1))
                    .unwrap_or(0);
                self.active_modal = Some(ModalKind::Diff { path });
                unfocus_widgets()
            }
            Message::OpenTaskRunForCall(call_id) => {
                self.forms.tasks_selected = self
                    .active_session()
                    .and_then(|s| s.find_agent_for_call(&call_id).map(|(idx, _)| idx));
                self.active_modal = Some(ModalKind::Tasks);
                unfocus_widgets()
            }
            Message::UndoLastEdit => {
                if let Some(s) = self.active_session_mut() {
                    s.pending_restore = Some(PendingRestore::Undo);
                    s.restore_conflicts.clear();
                }
                self.send_active_op(Op::Undo {
                    checkpoint: None,
                    force: false,
                });
                Task::none()
            }
            Message::ForceRetryRestore => {
                let pending = self.active_session_mut().and_then(|s| {
                    s.restore_conflicts.clear();
                    s.pending_restore.take()
                });
                match pending {
                    Some(PendingRestore::Undo) => {
                        self.send_active_op(Op::Undo {
                            checkpoint: None,
                            force: true,
                        });
                    }
                    Some(PendingRestore::Rewind {
                        back,
                        conversation,
                        files,
                    }) => {
                        self.send_active_op(Op::Rewind {
                            back,
                            conversation,
                            files,
                            force: true,
                        });
                    }
                    None => {}
                }
                self.focus_composer_if_ready()
            }
            Message::DismissRestoreConflict => {
                if let Some(s) = self.active_session_mut() {
                    s.restore_conflicts.clear();
                    s.pending_restore = None;
                }
                self.focus_composer_if_ready()
            }
            Message::RevealFile(path, open_file) => {
                if let Some(tab) = self.active_tab
                    && let Some(handle) = &self.bridge
                {
                    handle.reveal_path(tab, path, open_file);
                }
                Task::none()
            }

            // Decision plates
            Message::ApproveOnce => self.answer_approval(ApprovalDecision::AllowOnce),
            Message::ApproveSession => self.answer_approval(ApprovalDecision::AllowSession),
            Message::ApproveAlways(scope) => {
                self.answer_approval(ApprovalDecision::AlwaysAllow { scope })
            }
            Message::ApproveRedactAndSend => self.answer_approval(ApprovalDecision::RedactAndSend),
            Message::DenyApproval => self.answer_approval(ApprovalDecision::Deny),
            Message::ToggleApprovalFeedback => {
                self.forms.approval_feedback_open = !self.forms.approval_feedback_open;
                if self.forms.approval_feedback_open {
                    operation::focus(views::plates::APPROVAL_FEEDBACK_ID)
                } else {
                    Task::none()
                }
            }
            Message::ApprovalFeedbackChanged(val) => {
                self.forms.approval_feedback = val;
                Task::none()
            }
            Message::SubmitApprovalFeedback => {
                let fb = self.forms.approval_feedback.trim().to_owned();
                if fb.is_empty() {
                    self.answer_approval(ApprovalDecision::Deny)
                } else {
                    self.answer_approval(ApprovalDecision::DenyWithFeedback { feedback: fb })
                }
            }
            Message::ToggleApprovalSave => {
                self.forms.approval_save_open = !self.forms.approval_save_open;
                Task::none()
            }
            Message::SetApprovalSaveScope(scope) => {
                self.forms.approval_save_scope = Some(scope);
                Task::none()
            }
            Message::SelectQuestionOption(qi, oi) => {
                self.forms.question_picked.insert(qi, oi);
                Task::none()
            }
            Message::QuestionTextChanged(qi, val) => {
                self.forms.question_text.insert(qi, val);
                Task::none()
            }
            Message::SubmitQuestions(stop_asking) => {
                let pending = self.active_session_mut().and_then(|s| s.questions.take());
                if let Some(pending) = pending {
                    let answers: Vec<Answer> = pending
                        .questions
                        .iter()
                        .enumerate()
                        .map(|(qi, _)| {
                            if stop_asking {
                                return Answer::Skipped;
                            }
                            if let Some(txt) = self
                                .forms
                                .question_text
                                .get(&qi)
                                .map(|s| s.trim())
                                .filter(|s| !s.is_empty())
                            {
                                Answer::Text {
                                    text: txt.to_owned(),
                                }
                            } else if let Some(&idx) = self.forms.question_picked.get(&qi) {
                                Answer::Picked { index: idx }
                            } else {
                                Answer::Skipped
                            }
                        })
                        .collect();
                    self.forms.reset_questions();
                    self.send_active_op(Op::AnswerQuestions {
                        call_id: pending.call_id,
                        answers,
                        stop_asking,
                    });
                }
                self.focus_composer_if_ready()
            }
            Message::ContinueStepLimit(proceed) => {
                let prompt = self.active_session_mut().and_then(|s| s.step_limit.take());
                if let Some(prompt) = prompt {
                    self.send_active_op(Op::ContinueTurn {
                        turn: prompt.turn,
                        proceed,
                    });
                }
                self.focus_composer_if_ready()
            }
            Message::TrustProject(decision) => {
                if self.active_modal == Some(ModalKind::Trust) {
                    self.active_modal = None;
                }
                self.send_active_op(Op::TrustProject { decision });
                Task::none()
            }
            Message::DeferProjectTrust => {
                if let Some(s) = self.active_session_mut() {
                    s.trust = None;
                }
                self.focus_composer_if_ready()
            }

            // Setup / Providers
            Message::ToggleSetup(open) => {
                self.close_hook_setup();
                self.active_modal = None;
                if let Some(s) = self.active_session_mut() {
                    s.setup_open = open;
                }
                if open {
                    self.send_active_op(Op::ListServices);
                    self.send_active_op(Op::ListModels);
                    self.send_active_op(Op::ListProviderConnections);
                    unfocus_widgets()
                } else {
                    self.focus_composer_if_ready()
                }
            }
            Message::DetectServers => {
                if let Some(s) = self.active_session_mut() {
                    s.setup_working = true;
                }
                self.send_active_op(Op::DetectServers);
                Task::none()
            }
            Message::AddDetectedServer {
                id,
                base_url,
                api,
                model,
            } => {
                if let Some(s) = self.active_session_mut() {
                    s.setup_working = true;
                }
                self.send_active_op(Op::AddProvider {
                    id,
                    base_url,
                    api,
                    model,
                });
                Task::none()
            }
            Message::ServiceKeyChanged(id, val) => {
                self.forms.service_keys.insert(id, val);
                Task::none()
            }
            Message::SaveServiceKey(id) => {
                if let Some(raw) = self.forms.service_keys.remove(&id) {
                    let trimmed = raw.trim().to_owned();
                    if !trimmed.is_empty() {
                        if let Some(s) = self.active_session_mut() {
                            s.setup_working = true;
                        }
                        self.send_active_op(Op::SetProviderKey {
                            id,
                            key: SecretText(trimmed),
                        });
                        if matches!(self.active_modal, Some(ModalKind::ProviderKey { .. })) {
                            self.active_modal = None;
                        }
                    }
                }
                Task::none()
            }
            Message::StartSignIn(id) => {
                if let Some(s) = self.active_session_mut() {
                    s.signing_in = Some(crate::session::SignInState {
                        id: id.clone(),
                        url: None,
                    });
                    s.sign_in_error = None;
                }
                self.send_active_op(Op::SignIn { id: Some(id) });
                Task::none()
            }
            Message::CancelSignIn => {
                if let Some(s) = self.active_session_mut() {
                    s.signing_in = None;
                }
                self.send_active_op(Op::SignIn { id: None });
                Task::none()
            }
            Message::CustomUrlChanged(val) => {
                self.forms.custom_url = val;
                Task::none()
            }
            Message::CustomKeyChanged(val) => {
                self.forms.custom_key = val;
                Task::none()
            }
            Message::AddCustomServer => {
                let url = self.forms.custom_url.trim().to_owned();
                let key = self.forms.custom_key.trim().to_owned();
                if !url.is_empty() {
                    self.forms.custom_url.clear();
                    self.forms.custom_key.clear();
                    if let Some(s) = self.active_session_mut() {
                        s.setup_working = true;
                    }
                    self.send_active_op(Op::AddServer {
                        base_url: url,
                        key: (!key.is_empty()).then_some(SecretText(key)),
                    });
                }
                Task::none()
            }
            Message::ToggleSetupAdvanced => {
                self.forms.setup_advanced_open = !self.forms.setup_advanced_open;
                if self.forms.setup_advanced_open {
                    self.send_active_op(Op::ListProviderConnections);
                    if self.forms.advanced_conn_provider.is_empty()
                        && let Some(first) = self
                            .active_session()
                            .and_then(|s| s.provider_connections.first())
                            .cloned()
                    {
                        self.forms.advanced_conn_provider = first.id;
                        self.forms.advanced_conn_http = Some(first.http_version);
                        self.forms.advanced_conn_no_proxy = first.no_proxy;
                    }
                }
                Task::none()
            }
            Message::ToggleSetupEnvironment => {
                self.forms.setup_env_open = !self.forms.setup_env_open;
                Task::none()
            }
            Message::SelectAdvancedProvider(id) => {
                self.forms.advanced_conn_provider = id.clone();
                if let Some(conn) = self
                    .active_session()
                    .and_then(|s| s.provider_connections.iter().find(|c| c.id == id))
                    .cloned()
                {
                    self.forms.advanced_conn_http = Some(conn.http_version);
                    self.forms.advanced_conn_no_proxy = conn.no_proxy;
                }
                Task::none()
            }
            Message::SetAdvancedHttpVersion(ver) => {
                self.forms.advanced_conn_http = Some(ver);
                Task::none()
            }
            Message::ToggleAdvancedNoProxy(val) => {
                self.forms.advanced_conn_no_proxy = val;
                Task::none()
            }
            Message::SaveProviderConnection => {
                let id = self.forms.advanced_conn_provider.trim().to_owned();
                if !id.is_empty() {
                    self.send_active_op(Op::SaveProviderConnection {
                        id,
                        http_version: Some(self.forms.advanced_http()),
                        no_proxy: Some(self.forms.advanced_conn_no_proxy),
                    });
                }
                Task::none()
            }
            Message::OpenExternalUrl(url) => {
                if let Err(e) = bridge::open_external_url(&url) {
                    self.show_toast(e);
                }
                Task::none()
            }

            // Context rail & modals
            Message::ToggleContextDrawer => {
                let need_fetch = if let Some(s) = self.active_session_mut() {
                    s.context_drawer_open = !s.context_drawer_open;
                    s.context_drawer_open && s.context_report.is_none()
                } else {
                    false
                };
                if need_fetch {
                    self.send_active_op(Op::GetContext);
                }
                Task::none()
            }
            Message::ToggleMcpDrawer => {
                if let Some(s) = self.active_session_mut() {
                    s.mcp_drawer_open = !s.mcp_drawer_open;
                }
                Task::none()
            }
            Message::HoverRailSpark(idx) => {
                self.forms.rail_spark_hover = idx;
                Task::none()
            }
            Message::HoverStatsSpark(idx) => {
                self.forms.stats_spark_hover = idx;
                Task::none()
            }
            Message::CompactContext => {
                self.send_active_op(Op::Compact { focus: None });
                Task::none()
            }
            Message::PruneContext(indices) => {
                self.send_active_op(Op::PruneContext { indices });
                self.send_active_op(Op::GetContext);
                Task::none()
            }
            Message::OpenModal(modal) => self.open_modal(modal),
            Message::CloseModal => {
                if let Some(ModalKind::ProviderKey { id }) = &self.active_modal {
                    self.forms.service_keys.remove(id);
                }
                if self.active_modal == Some(ModalKind::Tour)
                    && self.active_session().is_some_and(|s| {
                        s.tour.as_ref().is_none_or(|r| {
                            matches!(r.status, quack_protocol::TourStatus::Generating)
                        })
                    })
                {
                    self.send_active_op(Op::CancelTour);
                }
                self.close_hook_setup();
                self.forms.reset_mcp();
                self.active_modal = None;
                self.forms.stats_spark_hover = None;
                self.forms.memory_confirm_delete = false;
                self.forms.review_comment_anchor = None;
                self.forms.review_confirm_revert_file = None;
                self.forms.tour_ask_open = false;
                self.focus_composer_if_ready()
            }
            Message::ModelSearchChanged(val) => {
                self.forms.model_search = val;
                Task::none()
            }
            Message::SetModelWriteScope(scope) => {
                self.forms.model_write_scope = Some(scope);
                Task::none()
            }
            Message::SelectModel { provider, model } => {
                self.send_active_op(Op::SetModel {
                    provider: ProviderId::from(provider),
                    model: ModelId::from(model),
                });
                self.active_modal = None;
                self.focus_composer_if_ready()
            }
            Message::SaveModelRole { key, value, scope } => {
                self.send_active_op(Op::SaveSetting {
                    key,
                    value: format!("\"{value}\""),
                    scope,
                });
                Task::none()
            }
            Message::SaveModelBothRoles { value, scope } => {
                for key in ["model.default", "model.small"] {
                    self.send_active_op(Op::SaveSetting {
                        key: key.to_owned(),
                        value: format!("\"{value}\""),
                        scope,
                    });
                }
                Task::none()
            }
            Message::ClearModelRole { key, scope } => {
                self.send_active_op(Op::SaveSetting {
                    key,
                    value: "\"\"".to_owned(),
                    scope,
                });
                Task::none()
            }
            Message::ProbeToolCalling => {
                self.send_active_op(Op::ProbeToolCalling);
                Task::none()
            }
            Message::PaletteQueryChanged(val) => {
                self.forms.palette_query = val;
                self.forms.palette_selected = 0;
                operation::snap_to(
                    views::modals::PALETTE_RESULTS_ID,
                    scrollable::RelativeOffset::START,
                )
            }
            Message::PaletteSubmit => {
                let entries = self.palette_entries();
                let idx = self
                    .forms
                    .palette_selected
                    .min(entries.len().saturating_sub(1));
                if let Some(entry) = entries.into_iter().nth(idx) {
                    self.update(Message::RunPaletteAction(entry.action))
                } else {
                    Task::none()
                }
            }
            Message::RunPaletteAction(action) => {
                self.active_modal = None;
                self.forms.palette_query.clear();
                self.forms.palette_selected = 0;
                let task = self.execute_palette_action(action);
                Task::batch([task, self.focus_composer_if_ready()])
            }
            Message::CheckUpdates => {
                self.forms.update_banner_dismissed = false;
                self.send_active_op(Op::CheckUpdates);
                self.show_toast("Checking for updates…".to_owned());
                Task::none()
            }
            Message::SetEgressTab(tab) => {
                self.forms.egress_tab = tab;
                if tab == crate::messages::EgressTab::Ledger {
                    self.send_active_op(Op::ListEgress);
                }
                Task::none()
            }
            Message::RefreshEgress => {
                self.send_active_op(Op::ListEgress);
                Task::none()
            }
            Message::ToggleOffline => {
                let next = self
                    .active_session()
                    .and_then(|s| s.info.as_ref())
                    .is_some_and(|i| !i.egress.offline);
                self.send_active_op(Op::SaveSetting {
                    key: "network.offline".to_owned(),
                    value: next.to_string(),
                    scope: self.forms.settings_scope(),
                });
                self.send_active_op(Op::ReloadConfig);
                Task::none()
            }
            Message::SetSecretGuard(mode) => {
                self.send_active_op(Op::SaveSetting {
                    key: "network.secret_guard".to_owned(),
                    value: format!("\"{mode}\""),
                    scope: self.forms.settings_scope(),
                });
                self.send_active_op(Op::ReloadConfig);
                Task::none()
            }
            Message::ToggleSecretGuardLocal(next) => {
                self.send_active_op(Op::SaveSetting {
                    key: "network.secret_guard_local".to_owned(),
                    value: next.to_string(),
                    scope: self.forms.settings_scope(),
                });
                self.send_active_op(Op::ReloadConfig);
                Task::none()
            }
            Message::RemoveSecretAllowlist(fp) => {
                if let Some(info) = self.active_session().and_then(|s| s.info.as_ref()) {
                    let remaining: Vec<String> = info
                        .egress
                        .secret_allowlist
                        .iter()
                        .filter(|item| *item != &fp)
                        .cloned()
                        .collect();
                    self.send_active_op(Op::SaveSetting {
                        key: "network.secret_allowlist".to_owned(),
                        value: format_toml_string_array(&remaining),
                        scope: self.forms.settings_scope(),
                    });
                    self.send_active_op(Op::ReloadConfig);
                }
                Task::none()
            }
            Message::SetStatsTab(tab) => {
                self.forms.stats_tab = tab;
                self.forms.stats_spark_hover = None;
                Task::none()
            }
            Message::SetDiffMode(mode) => {
                self.forms.diff_mode = mode;
                Task::none()
            }
            Message::SelectDiffEdit(idx) => {
                self.forms.diff_edit_index = idx;
                operation::snap_to(
                    views::modals::DIFF_SCROLL_ID,
                    scrollable::RelativeOffset::START,
                )
            }
            Message::JumpToDiffHunk(index) => scroll_to_child(
                views::modals::DIFF_SCROLL_ID,
                views::modals::diff_hunk_id(index),
                false,
            ),
            Message::MemoryFilterChanged(val) => {
                self.forms.memory_filter = val;
                Task::none()
            }
            Message::SetMemoryScopeFilter(filter) => {
                self.forms.memory_scope_filter = filter;
                Task::none()
            }
            Message::SetMemoryEditorTab(tab) => {
                self.forms.memory_editor_tab = tab;
                if tab == MemoryEditorTab::Preview {
                    self.forms.memory_preview =
                        crate::widgets::markdown::Markdown::parse(&self.forms.memory_body.text());
                    let jobs = self
                        .highlights
                        .scan_markdown(&self.forms.memory_preview, false);
                    return self.spawn_highlight_jobs(jobs);
                }
                Task::none()
            }
            Message::MemorySelect(idx) => {
                if let Some(note) = self
                    .active_session()
                    .and_then(|s| s.memory_notes.get(idx))
                    .cloned()
                {
                    let (kind, body) = parse_memory_note_body(&note.text);
                    self.forms.memory_selected = Some(idx);
                    self.forms.memory_creating = false;
                    self.forms.memory_confirm_delete = false;
                    self.forms.memory_editor_tab = MemoryEditorTab::Write;
                    self.forms.memory_scope = note.scope.clone();
                    self.forms.memory_kind = kind;
                    self.forms.memory_name = note.name.clone();
                    self.forms.memory_description = note.description;
                    self.forms.memory_body = text_editor::Content::with_text(&body);
                    self.forms.memory_prev_scope = Some(note.scope);
                    self.forms.memory_prev_name = Some(note.name);
                }
                Task::none()
            }
            Message::MemoryNew => {
                self.forms.memory_selected = None;
                self.forms.memory_creating = true;
                self.forms.memory_confirm_delete = false;
                self.forms.memory_editor_tab = MemoryEditorTab::Write;
                self.forms.memory_scope = "project".to_owned();
                self.forms.memory_kind = "project".to_owned();
                self.forms.memory_name.clear();
                self.forms.memory_description.clear();
                self.forms.memory_body = text_editor::Content::new();
                self.forms.memory_prev_scope = None;
                self.forms.memory_prev_name = None;
                Task::none()
            }
            Message::MemoryFieldChanged(field, val) => {
                match field {
                    MemoryField::Scope => self.forms.memory_scope = val,
                    MemoryField::Kind => self.forms.memory_kind = val,
                    MemoryField::Name => self.forms.memory_name = val,
                    MemoryField::Description => self.forms.memory_description = val,
                }
                Task::none()
            }
            Message::MemoryBodyAction(action) => {
                self.forms.memory_body.perform(action);
                Task::none()
            }
            Message::MemorySave => {
                let scope = if self.forms.memory_scope == "global" {
                    "global".to_owned()
                } else {
                    "project".to_owned()
                };
                let kind = if self.forms.memory_kind.is_empty() {
                    "project".to_owned()
                } else {
                    self.forms.memory_kind.clone()
                };
                let body = self.forms.memory_body.text();
                self.send_active_op(Op::SaveMemory {
                    scope: scope.clone(),
                    name: self.forms.memory_name.trim().to_owned(),
                    description: self.forms.memory_description.trim().to_owned(),
                    kind,
                    body,
                    previous_scope: self.forms.memory_prev_scope.clone(),
                    previous_name: self.forms.memory_prev_name.clone(),
                });
                self.forms.memory_prev_scope = Some(scope);
                self.forms.memory_prev_name = Some(self.forms.memory_name.trim().to_owned());
                self.forms.memory_creating = false;
                self.forms.memory_confirm_delete = false;
                self.show_toast("Saved memory note".to_owned());
                Task::none()
            }
            Message::MemoryRequestDelete => {
                self.forms.memory_confirm_delete = true;
                Task::none()
            }
            Message::MemoryCancelDelete => {
                self.forms.memory_confirm_delete = false;
                Task::none()
            }
            Message::MemoryDelete { scope, name } => {
                self.send_active_op(Op::DeleteMemory { scope, name });
                self.forms.memory_selected = None;
                self.forms.memory_creating = false;
                self.forms.memory_confirm_delete = false;
                self.forms.memory_prev_scope = None;
                self.forms.memory_prev_name = None;
                Task::none()
            }
            Message::SetSettingsSection(section) => {
                self.forms.settings_section = section;
                self.forms.settings_query.clear();
                Task::none()
            }
            Message::SettingsQueryChanged(val) => {
                self.forms.settings_query = val;
                Task::none()
            }
            Message::SettingsScopeChanged(scope) => {
                self.forms.settings_scope = Some(scope);
                Task::none()
            }
            Message::SettingsToggleBool { key, next } => self.update(Message::SettingsSaveValue {
                key,
                value: next.to_string(),
            }),
            Message::SettingsDraftChanged(key, val) => {
                self.forms.settings_drafts.insert(key, val);
                Task::none()
            }
            Message::SettingsSaveRow(key) => {
                if let Some(mut value) = self.forms.settings_drafts.get(&key).cloned() {
                    if self.setting_control(&key).is_some_and(|control| {
                        matches!(control, SettingControl::Text(_) | SettingControl::Folder(_))
                    }) {
                        value = toml::Value::String(value).to_string();
                    }
                    return self.update(Message::SettingsSaveValue { key, value });
                }
                Task::none()
            }
            Message::SettingsSaveValue { key, value } => {
                self.forms.settings_drafts.remove(&key);
                let reload = matches!(key.as_str(), "updates.check" | "catalog.refresh");
                self.send_active_op(Op::SaveSetting {
                    key,
                    value,
                    scope: self.forms.settings_scope(),
                });
                if reload {
                    self.send_active_op(Op::ReloadConfig);
                }
                Task::none()
            }
            Message::SettingsBrowse { key, path } => {
                let Some(tab) = self.active_tab else {
                    return Task::none();
                };
                let expanded = quack_config::expand_home(&path, &|k| std::env::var_os(k));
                let directory = expanded.is_dir().then_some(expanded);
                Task::perform(
                    desktop::dialog::pick_folder("Choose a folder", directory),
                    move |result| Message::SettingsFolderPicked(tab, key.clone(), result),
                )
            }
            Message::SettingsFolderPicked(tab, key, result) => {
                match result {
                    Ok(Some(path)) if self.active_tab == Some(tab) => {
                        self.forms
                            .settings_drafts
                            .insert(key, path.to_string_lossy().into_owned());
                    }
                    Ok(_) => {}
                    Err(err) => self.show_error_toast(err),
                }
                Task::none()
            }
            Message::SettingsListAdd(key) => {
                if let Some(SettingControl::List(list)) = self.setting_control(&key)
                    && let Some(item) = self.forms.settings_drafts.get(&key).map(|item| item.trim())
                    && !item.is_empty()
                {
                    let mut list = list.clone();
                    list.push(item.to_owned());
                    return self.update(Message::SettingsSaveValue {
                        key,
                        value: format_toml_string_array(&list),
                    });
                }
                Task::none()
            }
            Message::SettingsListRemove { key, item } => {
                if let Some(SettingControl::List(list)) = self.setting_control(&key) {
                    let remaining: Vec<_> = list
                        .iter()
                        .filter(|value| **value != item)
                        .cloned()
                        .collect();
                    return self.update(Message::SettingsSaveValue {
                        key,
                        value: format_toml_string_array(&remaining),
                    });
                }
                Task::none()
            }
            Message::ToggleBundle { id, enable } => {
                if let Some(info) = self.active_session().and_then(|s| s.info.as_ref()) {
                    let mut disabled = info.bundles_disabled.clone();
                    if enable {
                        disabled.retain(|b| b != &id);
                    } else if !disabled.contains(&id) {
                        disabled.push(id);
                    }
                    let scope = self.forms.settings_scope();
                    self.send_active_op(Op::SaveSetting {
                        key: "bundles.disabled".to_owned(),
                        value: format_toml_string_array(&disabled),
                        scope,
                    });
                    self.send_active_op(Op::ReloadConfig);
                }
                Task::none()
            }
            Message::ReloadConfig => {
                self.send_active_op(Op::ReloadConfig);
                Task::none()
            }
            Message::RestartMcp(id) => {
                self.send_active_op(Op::RestartMcp { id });
                Task::none()
            }
            Message::ToggleMcp { id, enable } => {
                if enable {
                    self.send_active_op(Op::EnableMcp { id });
                } else {
                    self.send_active_op(Op::DisableMcp { id });
                }
                Task::none()
            }
            Message::McpLogin(id) => {
                if let Some(session) = self.active_session_mut() {
                    session.signing_in = Some(crate::session::SignInState {
                        id: format!("mcp:{id}"),
                        url: None,
                    });
                    session.sign_in_error = None;
                }
                self.send_active_op(Op::McpLogin { id: Some(id) });
                Task::none()
            }
            Message::McpLogout(id) => {
                self.send_active_op(Op::McpLogout { id });
                Task::none()
            }
            Message::CancelMcpLogin => {
                if let Some(session) = self.active_session_mut() {
                    session.signing_in = None;
                }
                self.send_active_op(Op::McpLogin { id: None });
                Task::none()
            }
            Message::ToggleMcpLog(id) => {
                if !self.forms.expanded_mcp_logs.remove(&id) {
                    self.forms.expanded_mcp_logs.insert(id);
                }
                Task::none()
            }
            Message::ToggleMcpCaps(id) => {
                if !self.forms.expanded_mcp_caps.remove(&id) {
                    self.forms.expanded_mcp_caps.insert(id);
                }
                Task::none()
            }
            Message::ToggleAddMcpForm => {
                let show = !self.forms.show_add_mcp;
                self.forms.reset_mcp();
                self.forms.show_add_mcp = show;
                Task::none()
            }
            Message::EditMcp(id) => {
                if let (Some(tab), Some(handle)) = (self.active_tab, &self.bridge) {
                    self.forms.reset_mcp();
                    self.forms.mcp_edit_loading = Some(id.clone());
                    handle.send(bridge::BridgeCommand::EditMcp { tab, id });
                }
                Task::none()
            }
            Message::McpFormId(v) => {
                self.forms.mcp_id = v;
                Task::none()
            }
            Message::McpFormDesc(v) => {
                self.forms.mcp_desc = v;
                Task::none()
            }
            Message::McpFormHttp(v) => {
                self.forms.mcp_http = v;
                Task::none()
            }
            Message::McpFormCmd(v) => {
                self.forms.mcp_cmd = v;
                Task::none()
            }
            Message::McpFormArgs(v) => {
                self.forms.mcp_args = v;
                Task::none()
            }
            Message::McpFormCwd(v) => {
                self.forms.mcp_cwd = v;
                Task::none()
            }
            Message::McpFormSandbox(v) => {
                self.forms.mcp_sandbox = v;
                Task::none()
            }
            Message::McpFormUrl(v) => {
                self.forms.mcp_url = v;
                Task::none()
            }
            Message::McpBindingAdd(is_header) => {
                let rows = if is_header {
                    &mut self.forms.mcp_header_rows
                } else {
                    &mut self.forms.mcp_env_rows
                };
                rows.push(McpBindingRow::default());
                Task::none()
            }
            Message::McpBindingRemove(is_header, idx) => {
                let rows = if is_header {
                    &mut self.forms.mcp_header_rows
                } else {
                    &mut self.forms.mcp_env_rows
                };
                if idx < rows.len() {
                    rows.remove(idx);
                }
                Task::none()
            }
            Message::McpBindingKey(is_header, idx, val) => {
                let rows = if is_header {
                    &mut self.forms.mcp_header_rows
                } else {
                    &mut self.forms.mcp_env_rows
                };
                if let Some(row) = rows.get_mut(idx) {
                    row.key = val;
                }
                Task::none()
            }
            Message::McpBindingCycleKind(is_header, idx) => {
                let rows = if is_header {
                    &mut self.forms.mcp_header_rows
                } else {
                    &mut self.forms.mcp_env_rows
                };
                if let Some(row) = rows.get_mut(idx) {
                    row.kind = row.kind.cycle();
                    row.value.clear();
                    row.format.clear();
                }
                Task::none()
            }
            Message::McpBindingValue(is_header, idx, val) => {
                let rows = if is_header {
                    &mut self.forms.mcp_header_rows
                } else {
                    &mut self.forms.mcp_env_rows
                };
                if let Some(row) = rows.get_mut(idx) {
                    row.value = val;
                }
                Task::none()
            }
            Message::McpBindingFormat(is_header, idx, val) => {
                let rows = if is_header {
                    &mut self.forms.mcp_header_rows
                } else {
                    &mut self.forms.mcp_env_rows
                };
                if let Some(row) = rows.get_mut(idx) {
                    row.format = val;
                }
                Task::none()
            }
            Message::SaveCustomMcp => {
                if self.forms.mcp_saving {
                    return Task::none();
                }
                let id = self.forms.mcp_id.trim().to_owned();
                let is_http = self.forms.mcp_http;
                let url = if is_http {
                    self.forms.mcp_url.trim().to_owned()
                } else {
                    String::new()
                };
                let command = if is_http {
                    String::new()
                } else {
                    self.forms.mcp_cmd.trim().to_owned()
                };
                let raw_args = self.forms.mcp_args.trim();
                let args: Vec<String> = if is_http {
                    Vec::new()
                } else if raw_args.starts_with('[') {
                    match serde_json::from_str(raw_args) {
                        Ok(args) => args,
                        Err(_) => {
                            self.forms.mcp_error = Some("Enter arguments as a JSON list of strings or separate simple arguments with spaces.".to_owned());
                            return Task::none();
                        }
                    }
                } else {
                    raw_args.split_whitespace().map(str::to_owned).collect()
                };
                let cwd = if is_http {
                    String::new()
                } else {
                    self.forms.mcp_cwd.trim().to_owned()
                };
                let sandbox = if is_http {
                    None
                } else {
                    self.forms.mcp_sandbox
                };
                let mut env = BTreeMap::new();
                if !is_http {
                    for row in &self.forms.mcp_env_rows {
                        if let Some((k, v)) = row.to_secret_value() {
                            env.insert(k, v);
                        }
                    }
                }
                let mut headers = BTreeMap::new();
                if is_http {
                    for row in &self.forms.mcp_header_rows {
                        if let Some((k, v)) = row.to_secret_value() {
                            headers.insert(k, v);
                        }
                    }
                }
                if !id.is_empty() && (!url.is_empty() || !command.is_empty()) {
                    let scope = self
                        .forms
                        .mcp_edit_scope
                        .unwrap_or(self.forms.settings_scope());
                    self.send_active_op(Op::SaveMcpServer {
                        id,
                        scope,
                        edit_existing: self.forms.mcp_edit_scope.is_some(),
                        description: self.forms.mcp_desc.trim().to_owned(),
                        command,
                        args,
                        cwd,
                        url,
                        sandbox,
                        env,
                        headers,
                    });
                    self.forms.mcp_error = None;
                    self.forms.mcp_saving = true;
                }
                Task::none()
            }
            Message::EnableHook {
                id,
                replace_payload,
            } => {
                self.send_active_op(Op::EnableHook {
                    id,
                    replace_payload,
                });
                Task::none()
            }
            Message::DisableHook(id) => {
                if let Some(info) = self.active_session().and_then(|s| s.info.as_ref()) {
                    let mut disabled = info.hooks_disabled.clone();
                    if !disabled.contains(&id) {
                        disabled.push(id.clone());
                    }
                    let scope = self.forms.settings_scope();
                    self.send_active_op(Op::SaveSetting {
                        key: "hooks.disabled".to_owned(),
                        value: format_toml_string_array(&disabled),
                        scope,
                    });
                    self.send_active_op(Op::ReloadConfig);
                    self.show_toast(format!("Disabled hook {id}"));
                }
                Task::none()
            }
            Message::OpenHookSetup(id) => {
                self.close_hook_setup();
                let request = self.forms.hook_setup.begin_inspect(id.clone());
                self.send_active_op(Op::InspectHookSetup { id, request });
                self.active_modal = Some(ModalKind::HookSetup);
                unfocus_widgets()
            }
            Message::HookSetupAddPreset(preset_id) => {
                self.forms.hook_setup.add_from_preset(&preset_id);
                Task::none()
            }
            Message::HookSetupSelectConn(idx) => {
                if idx < self.forms.hook_setup.connections.len() {
                    self.forms.hook_setup.selected_conn = Some(idx);
                    self.forms.hook_setup.check_result = None;
                    if let Some(scope_field) = self
                        .forms
                        .hook_setup
                        .info
                        .as_ref()
                        .map(|i| i.descriptor.scope_field.as_str())
                        && let Some(v) = self.forms.hook_setup.connections[idx]
                            .values
                            .get(scope_field)
                    {
                        self.forms.hook_setup.sample_url = v.clone();
                    }
                }
                Task::none()
            }
            Message::HookSetupRemoveConn => {
                self.forms.hook_setup.remove_selected();
                Task::none()
            }
            Message::HookSetupToggleConnEnabled(enabled) => {
                if let Some(idx) = self.forms.hook_setup.selected_conn
                    && let Some(conn) = self.forms.hook_setup.connections.get_mut(idx)
                {
                    conn.enabled = enabled;
                }
                Task::none()
            }
            Message::HookSetupFieldChanged(field_id, val) => {
                self.forms.hook_setup.update_field_value(&field_id, val);
                Task::none()
            }
            Message::HookSetupSecretMode(field_id, mode) => {
                if let Some(idx) = self.forms.hook_setup.selected_conn
                    && let Some(conn) = self.forms.hook_setup.connections.get_mut(idx)
                {
                    let entry = conn.credentials.entry(field_id).or_default();
                    if entry.mode != mode {
                        entry.mode = mode;
                        entry.value.clear();
                    }
                }
                Task::none()
            }
            Message::HookSetupSecretValue(field_id, val) => {
                if let Some(idx) = self.forms.hook_setup.selected_conn
                    && let Some(conn) = self.forms.hook_setup.connections.get_mut(idx)
                {
                    conn.credentials.entry(field_id).or_default().value = val;
                }
                Task::none()
            }
            Message::HookSetupToggleAdvanced => {
                self.forms.hook_setup.show_advanced = !self.forms.hook_setup.show_advanced;
                Task::none()
            }
            Message::HookSetupSampleUrl(url) => {
                self.forms.hook_setup.sample_url = url;
                Task::none()
            }
            Message::HookSetupCheck => {
                if let Some(idx) = self.forms.hook_setup.selected_conn
                    && let Some(conn) = self.forms.hook_setup.connections.get(idx).cloned()
                    && let Some(info) = &self.forms.hook_setup.info
                {
                    let id = info.id.clone();
                    let revision = info.revision.clone();
                    let url = self.forms.hook_setup.sample_url.trim().to_owned();
                    let request = self.forms.hook_setup.next_request();
                    self.forms.hook_setup.checking_request = Some(request);
                    self.forms.hook_setup.check_result = None;
                    self.forms.hook_setup.error = None;
                    self.send_active_op(Op::CheckHookSetup {
                        id,
                        request,
                        revision,
                        connection: conn.to_protocol_draft(),
                        url,
                    });
                }
                Task::none()
            }
            Message::HookSetupCancelCheck => {
                if let Some(request) = self.forms.hook_setup.checking_request.take() {
                    self.send_active_op(Op::CancelHookCheck { request });
                }
                Task::none()
            }
            Message::HookSetupSave(enable) => {
                if let Some(info) = &self.forms.hook_setup.info {
                    let id = info.id.clone();
                    let revision = info.revision.clone();
                    let connections = self.forms.hook_setup.build_drafts();
                    let request = self.forms.hook_setup.next_request();
                    self.forms.hook_setup.active_request = Some(request);
                    self.forms.hook_setup.saving = true;
                    self.forms.hook_setup.error = None;
                    self.forms.hook_setup.note = None;
                    self.send_active_op(Op::SaveHookSetup {
                        id,
                        request,
                        revision,
                        connections,
                        enable,
                        replace_payload: None,
                    });
                }
                Task::none()
            }
            Message::HookSetupBackToSettings => {
                self.close_hook_setup();
                self.forms.settings_section = SettingsSection::Extensions;
                self.open_modal(ModalKind::Settings)
            }
            Message::SelectTaskRun(idx) => {
                self.forms.tasks_selected = Some(idx);
                Task::none()
            }
            Message::ToggleAgentStep(id) => {
                if !self.forms.expanded_agent_steps.remove(&id) {
                    self.forms.expanded_agent_steps.insert(id);
                }
                Task::none()
            }
            Message::SelectProfile(id) => {
                self.send_active_op(Op::SetProfile { id });
                self.send_active_op(Op::ListProfiles);
                Task::none()
            }
            Message::SaveDefaultProfile(id) => {
                self.send_active_op(Op::SaveSetting {
                    key: "model.profile".to_owned(),
                    value: format!("\"{id}\""),
                    scope: self.forms.settings_scope(),
                });
                Task::none()
            }
            Message::ToggleProfilePrompt(id) => {
                if self.forms.expanded_profile_prompt.as_ref() == Some(&id) {
                    self.forms.expanded_profile_prompt = None;
                } else {
                    self.forms.expanded_profile_prompt = Some(id);
                }
                Task::none()
            }
            Message::ToggleInstructionExpanded(path) => {
                if !self.forms.expanded_instructions.remove(&path) {
                    self.forms.expanded_instructions.insert(path);
                }
                Task::none()
            }
            Message::SetDiagSeverity(severity) => {
                self.forms.diag_severity = severity;
                Task::none()
            }
            Message::ToggleLspLog(id) => {
                if !self.forms.expanded_lsp_logs.remove(&id) {
                    self.forms.expanded_lsp_logs.insert(id);
                }
                Task::none()
            }
            Message::RewindTo {
                back,
                conversation,
                files,
                force,
            } => {
                self.active_modal = None;
                self.forms.inline_rewind_item = None;
                if let Some(s) = self.active_session_mut() {
                    s.restore_conflicts.clear();
                    s.pending_restore = if files && !force {
                        Some(PendingRestore::Rewind {
                            back,
                            conversation,
                            files,
                        })
                    } else {
                        None
                    };
                }
                self.send_active_op(Op::Rewind {
                    back,
                    conversation,
                    files,
                    force,
                });
                self.focus_composer_if_ready()
            }
            Message::ImportCompat { kind, path, save } => {
                if let Some(s) = self.active_session_mut() {
                    s.compat_importing = Some(path.clone());
                }
                self.send_active_op(Op::ImportCompat { kind, path, save });
                Task::none()
            }
            Message::InitInstructions => {
                self.active_modal = None;
                self.send_active_op(Op::InitInstructions);
                self.focus_composer_if_ready()
            }
            Message::RunDoctor => {
                self.send_active_op(Op::RunDoctor);
                Task::none()
            }
            Message::RefreshDiagnostics => {
                self.send_active_op(Op::ListLsp);
                self.send_active_op(Op::ListLspDiagnostics { server_id: None });
                Task::none()
            }

            Message::OpenDiffReview { scope, path } => {
                self.forms.review_selected_path = path;
                self.forms.review_comment_anchor = None;
                self.forms.review_comment_draft.clear();
                self.forms.review_confirm_revert_file = None;
                if let Some(s) = self.active_session_mut() {
                    s.net_diff_scope = scope;
                    s.net_diff_loading = true;
                }
                self.active_modal = Some(ModalKind::DiffReview);
                self.send_active_op(Op::GetNetDiff { scope });
                Task::none()
            }

            Message::SetDiffReviewScope(scope) => {
                self.forms.review_selected_path = None;
                self.forms.review_confirm_revert_file = None;
                self.forms.review_comment_anchor = None;
                if let Some(s) = self.active_session_mut() {
                    s.net_diff_scope = scope;
                    s.net_diff_loading = true;
                }
                self.send_active_op(Op::GetNetDiff { scope });
                Task::none()
            }

            Message::SelectDiffReviewFile(path) => {
                self.forms.review_selected_path = Some(path);
                self.forms.review_confirm_revert_file = None;
                Task::none()
            }

            Message::ToggleFileReviewed(path) => {
                if let Some(s) = self.active_session_mut()
                    && !s.reviewed_files.remove(&path)
                {
                    s.reviewed_files.insert(path);
                }
                Task::none()
            }

            Message::RejectDiffHunk {
                path,
                hunk_id,
                expected_disk_hash,
            } => {
                let scope = self
                    .active_session()
                    .map_or(quack_protocol::DiffScope::LastTurn, |s| s.net_diff_scope);
                self.send_active_op(Op::RejectHunk {
                    scope,
                    path,
                    hunk_id,
                    expected_disk_hash,
                });
                Task::none()
            }

            Message::RequestRevertDiffFile(path) => {
                self.forms.review_confirm_revert_file = Some(path);
                Task::none()
            }

            Message::ConfirmRevertDiffFile {
                path,
                expected_disk_hash,
            } => {
                self.forms.review_confirm_revert_file = None;
                let scope = self
                    .active_session()
                    .map_or(quack_protocol::DiffScope::LastTurn, |s| s.net_diff_scope);
                self.send_active_op(Op::RevertDiffFile {
                    scope,
                    path,
                    expected_disk_hash,
                });
                Task::none()
            }

            Message::CancelRevertDiffFile => {
                self.forms.review_confirm_revert_file = None;
                Task::none()
            }

            Message::StartReviewComment {
                path,
                line_label,
                snippet,
                editing_id,
                initial,
            } => {
                self.forms.review_comment_anchor = Some(crate::messages::ReviewCommentAnchor {
                    path,
                    line_label,
                    snippet,
                    editing_id,
                });
                self.forms.review_comment_draft = initial;
                operation::focus(views::modals::REVIEW_COMMENT_INPUT_ID)
            }

            Message::ReviewCommentDraftChanged(v) => {
                self.forms.review_comment_draft = v;
                Task::none()
            }

            Message::SaveReviewComment => {
                let body = self.forms.review_comment_draft.trim().to_owned();
                let anchor = self.forms.review_comment_anchor.take();
                self.forms.review_comment_draft.clear();
                if let (Some(anchor), Some(s)) = (anchor, self.active_session_mut())
                    && !body.is_empty()
                {
                    if let Some(edit_id) = anchor.editing_id {
                        if let Some(c) = s.review_comments.iter_mut().find(|c| c.id == edit_id) {
                            c.body = body;
                        }
                    } else {
                        let id = s.next_review_comment_id;
                        s.next_review_comment_id += 1;
                        s.review_comments.push(crate::messages::ReviewCommentItem {
                            id,
                            path: anchor.path,
                            line_label: anchor.line_label,
                            snippet: anchor.snippet,
                            body,
                        });
                    }
                }
                Task::none()
            }

            Message::CancelReviewComment => {
                self.forms.review_comment_anchor = None;
                self.forms.review_comment_draft.clear();
                Task::none()
            }

            Message::DeleteReviewComment(id) => {
                if let Some(s) = self.active_session_mut() {
                    s.review_comments.retain(|c| c.id != id);
                }
                Task::none()
            }

            Message::ClearReviewComments => {
                if let Some(s) = self.active_session_mut() {
                    s.review_comments.clear();
                }
                Task::none()
            }

            Message::SubmitReviewComments => {
                let comments = self
                    .active_session_mut()
                    .map(|s| std::mem::take(&mut s.review_comments))
                    .unwrap_or_default();
                if comments.is_empty() {
                    return Task::none();
                }
                self.active_modal = None;
                self.forms.review_comment_anchor = None;
                self.forms.review_comment_draft.clear();
                let mut prompt =
                    String::from("Please address these review comments on the current changes:\n");
                for c in &comments {
                    if c.snippet.is_empty() {
                        prompt.push_str(&format!("\n- `{}:{}`:\n", c.path, c.line_label));
                    } else {
                        prompt.push_str(&format!(
                            "\n- `{}:{}` (`{}`):\n",
                            c.path,
                            c.line_label,
                            c.snippet.replace('`', "'")
                        ));
                    }
                    for line in c.body.lines() {
                        prompt.push_str("  ");
                        prompt.push_str(line);
                        prompt.push('\n');
                    }
                }
                self.send_user_text_turn(prompt)
            }

            Message::OpenTour { scope, regenerate } => {
                self.forms.tour_step = 0;
                self.forms.tour_ask_open = false;
                self.forms.tour_ask_draft.clear();
                self.active_modal = Some(ModalKind::Tour);
                self.send_active_op(Op::StartTour { scope, regenerate });
                Task::none()
            }

            Message::CancelTour => {
                self.send_active_op(Op::CancelTour);
                if self.active_modal == Some(ModalKind::Tour) {
                    self.active_modal = None;
                }
                self.focus_composer_if_ready()
            }

            Message::SelectTourStep(idx) => {
                self.forms.tour_step = idx;
                self.forms.tour_ask_open = false;
                Task::none()
            }

            Message::StepTour(delta) => {
                let len = self
                    .active_session()
                    .and_then(|s| s.tour.as_ref())
                    .map_or(0, |r| r.steps.len());
                if len > 0 {
                    self.forms.tour_step = self
                        .forms
                        .tour_step
                        .saturating_add_signed(delta)
                        .min(len - 1);
                    self.forms.tour_ask_open = false;
                }
                Task::none()
            }

            Message::OpenTourStepInDiff { file } => {
                let scope = self
                    .active_session()
                    .and_then(|s| s.tour.as_ref())
                    .map_or(quack_protocol::DiffScope::LastTurn, |r| r.scope);
                self.update(Message::OpenDiffReview {
                    scope,
                    path: Some(file),
                })
            }

            Message::ToggleTourAsk => {
                self.forms.tour_ask_open = !self.forms.tour_ask_open;
                if self.forms.tour_ask_open {
                    operation::focus(views::modals::TOUR_ASK_INPUT_ID)
                } else {
                    Task::none()
                }
            }

            Message::TourAskDraftChanged(v) => {
                self.forms.tour_ask_draft = v;
                Task::none()
            }

            Message::SubmitTourAsk => {
                let question = self.forms.tour_ask_draft.trim().to_owned();
                if question.is_empty() {
                    return Task::none();
                }
                let step_info = self
                    .active_session()
                    .and_then(|s| s.tour.as_ref())
                    .and_then(|r| {
                        r.steps
                            .get(self.forms.tour_step.min(r.steps.len().saturating_sub(1)))
                    })
                    .map(|step| {
                        let lines = match (step.start_line, step.end_line) {
                            (Some(s), Some(e)) if e > s => format!("L{s}-L{e}"),
                            (Some(s), _) => format!("L{s}"),
                            _ => String::new(),
                        };
                        (step.file.clone(), lines, step.title.clone())
                    });
                self.forms.tour_ask_open = false;
                self.forms.tour_ask_draft.clear();
                self.active_modal = None;
                let prompt = if let Some((file, lines, title)) = step_info {
                    let anchor = if file.is_empty() {
                        format!("walkthrough step \"{title}\"")
                    } else if lines.is_empty() {
                        format!("`{file}` (walkthrough step \"{title}\")")
                    } else {
                        format!("`{file}:{lines}` (walkthrough step \"{title}\")")
                    };
                    format!("Question about {anchor}:\n\n{question}")
                } else {
                    question
                };
                self.send_user_text_turn(prompt)
            }

            Message::Noop => Task::none(),
        }
    }

    pub fn view(&self) -> Element<'_, Message> {
        let theme = self.theme();
        let t = Tokens::from_theme(&theme);

        let Some(active) = self.active_session() else {
            return views::welcome::view(
                &self.recent,
                &self.forms.manual_path,
                self.opening,
                self.open_error.as_deref(),
                self.theme_pref,
                self.pond_phase,
                &theme,
            );
        };

        let compact_left = self.window_width <= 960.0;
        let compact_right = self.window_width <= 1180.0;
        let show_right_slot = active.trust.is_none() && !active.setup_open;
        let right_open_desktop = show_right_slot && !compact_right && !self.context_rail_collapsed;
        let right_open_any = show_right_slot
            && if compact_right {
                self.context_drawer_open
            } else {
                !self.context_rail_collapsed
            };
        let attention_count = summarize_jobs(&self.sessions).attention;
        let awaiting = active.awaiting_decision();

        // Main center column: header + waterline, then either trust/setup OR transcript + composer.
        let header = views::header::view(
            active,
            &self.forms,
            compact_left,
            right_open_any,
            attention_count,
            self.theme_pref,
            &theme,
        );

        let main_surface: Element<'_, Message> = if let Some(trust) = &active.trust {
            views::plates::trust_gate(trust, &theme)
        } else if active.setup_open {
            views::plates::setup_panel(active, &self.forms, &theme)
        } else {
            let chat_pane = column![
                views::transcript::view(
                    active,
                    &self.forms,
                    &self.highlights,
                    self.now,
                    self.pond_phase,
                    &theme
                ),
                views::composer::view(active, &self.forms, self.now, &theme),
            ]
            .width(Fill)
            .height(Fill);

            // Keep `chat_pane` at child index 0 of a stable `Row` so toggling or
            // collapsing the context rail never recreates the composer `TextEditor`.
            let mut surface = row![chat_pane].width(Fill).height(Fill);
            if right_open_desktop {
                surface = surface.push(views::context_rail::view(
                    active,
                    &self.forms,
                    self.river_phase,
                    &theme,
                ));
            }
            surface.into()
        };

        let workspace_pane = container(column![header, main_surface].width(Fill).height(Fill))
            .width(Fill)
            .height(Fill)
            .style(theme::paper);

        // Keep `workspace_pane` at child index 1 of a stable `Row` so resizing
        // across `compact_left` never drops composer or header input focus.
        let left_slot: Element<'_, Message> = if compact_left {
            container(column![]).height(Fill).into()
        } else {
            views::left_rail::view(
                active,
                &self.sessions,
                &self.recent,
                &self.collapsed_projects,
                self.rail_tab,
                self.job_filter,
                self.opening,
                self.river_phase,
                &theme,
            )
        };
        let base_layout: Element<'_, Message> = row![left_slot, workspace_pane]
            .width(Fill)
            .height(Fill)
            .into();

        let mut layers = stack![base_layout];

        // Narrow-window left drawer overlay.
        if compact_left && self.left_drawer_open {
            let drawer = opaque(
                mouse_area(
                    container(
                        row![
                            mouse_area(views::left_rail::view(
                                active,
                                &self.sessions,
                                &self.recent,
                                &self.collapsed_projects,
                                self.rail_tab,
                                self.job_filter,
                                self.opening,
                                self.river_phase,
                                &theme,
                            ))
                            .on_press(Message::Noop),
                            space::horizontal(),
                        ]
                        .width(Fill)
                        .height(Fill),
                    )
                    .width(Fill)
                    .height(Fill)
                    .style(theme::modal_scrim),
                )
                .on_press(Message::ToggleLeftRail),
            );
            layers = layers.push(drawer);
        }

        // Narrow-window right context drawer overlay.
        if compact_right && self.context_drawer_open && show_right_slot {
            let drawer = opaque(
                mouse_area(
                    container(
                        row![
                            space::horizontal(),
                            mouse_area(views::context_rail::view(
                                active,
                                &self.forms,
                                self.river_phase,
                                &theme,
                            ))
                            .on_press(Message::Noop),
                        ]
                        .width(Fill)
                        .height(Fill),
                    )
                    .width(Fill)
                    .height(Fill)
                    .style(theme::modal_scrim),
                )
                .on_press(Message::ToggleContextRail),
            );
            layers = layers.push(drawer);
        }

        // Decision-Focus Rule (`DESIGN.md`): while a Specimen Plate, Questions Card,
        // or Step Limit Pause is waiting, the rest of the room steps back behind a
        // soft dim wash so one decision owns the room's full-strength ink.
        if awaiting {
            let plate: Element<'_, Message> = if let Some(approval) = &active.approval {
                views::plates::approval_plate(approval, &self.forms, &theme)
            } else if let Some(questions) = &active.questions {
                views::plates::questions_card(questions, &self.forms, &theme)
            } else if let Some(step) = &active.step_limit {
                views::plates::step_limit_plate(step, &theme)
            } else {
                space::horizontal().into()
            };

            let dim = opaque(
                container(
                    scrollable(
                        container(plate)
                            .width(Fill)
                            .align_x(Alignment::Center)
                            .padding([16, 20]),
                    )
                    .width(Fill)
                    .height(Length::Shrink)
                    .style(theme::scrollable_paper),
                )
                .width(Fill)
                .height(Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center)
                .padding([20, 16])
                .style(move |_th: &Theme| container::Style {
                    background: Some(Background::Color(Color {
                        a: if t.is_dark { 0.56 } else { 0.36 },
                        ..t.scrim
                    })),
                    ..Default::default()
                }),
            );
            layers = layers.push(dim);
        }

        // Centered modal overlay (when not waiting on a decision plate).
        if !awaiting && let Some(modal) = &self.active_modal {
            layers = layers.push(views::modals::view(
                modal,
                active,
                &self.sessions,
                &self.forms,
                &self.highlights,
                self.theme_pref,
                self.ui_scale,
                &theme,
            ));
        }

        // Floating toast pill (copy confirmation, theme change, etc.).
        if let Some((msg, _)) = &self.toast {
            let pill = container(
                container(
                    text(msg)
                        .font(fonts::UI_SEMIBOLD)
                        .size(14)
                        .color(t.cloth_ink),
                )
                .padding([7, 14])
                .style(move |_th: &Theme| container::Style {
                    background: Some(Background::Color(t.cloth_deep)),
                    text_color: Some(t.cloth_ink),
                    border: Border {
                        color: t.pond_border(),
                        width: 1.0,
                        radius: iced::border::Radius::from(999.0),
                    },
                    shadow: t.card_shadow(),
                    ..Default::default()
                }),
            )
            .width(Fill)
            .height(Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::End)
            .padding(24);
            layers = layers.push(pill);
        }

        layers.into()
    }

    // -----------------------------------------------------------------------
    // Internal helpers
    // -----------------------------------------------------------------------

    fn active_session(&self) -> Option<&SessionState> {
        let tab = self.active_tab?;
        self.sessions.iter().find(|s| s.tab == tab)
    }

    fn active_session_mut(&mut self) -> Option<&mut SessionState> {
        let tab = self.active_tab?;
        self.sessions.iter_mut().find(|s| s.tab == tab)
    }

    fn setting_control(&self, key: &str) -> Option<&SettingControl> {
        self.active_session()?
            .info
            .as_ref()?
            .settings
            .iter()
            .find(|row| row.key == key)
            .map(|row| &row.control)
    }

    fn composer_accepts_focus(&self) -> bool {
        if self.active_modal.is_some()
            || self.forms.renaming_title
            || self.left_drawer_open
            || self.context_drawer_open
        {
            return false;
        }
        let Some(session) = self.active_session() else {
            return false;
        };
        !session.closed
            && !session.starting
            && !session.setup_open
            && session.trust.is_none()
            && !session.awaiting_decision()
    }

    fn show_welcome_art(&self) -> bool {
        self.active_session()
            .is_none_or(|s| s.items.is_empty() && s.trust.is_none() && !s.setup_open && !s.closed)
    }

    fn focus_composer_if_ready(&self) -> Task<Message> {
        if self.composer_accepts_focus() {
            focus_composer()
        } else {
            Task::none()
        }
    }

    fn show_toast(&mut self, message: String) {
        self.toast = Some((message, Instant::now() + Duration::from_secs(2)));
    }

    fn show_error_toast(&mut self, message: String) {
        self.toast = Some((message, Instant::now() + Duration::from_secs(5)));
    }

    fn spawn_highlight_jobs(&self, jobs: Vec<HighlightJob>) -> Task<Message> {
        if jobs.is_empty() {
            return Task::none();
        }
        let grammars = self.highlights.grammars();
        Task::batch(jobs.into_iter().map(move |job| {
            let grammars = grammars.clone();
            let key = job.key;
            Task::perform(
                async move {
                    tokio::task::spawn_blocking(move || {
                        highlight_to_lines(&grammars, job.lang, &job.code)
                    })
                    .await
                    .ok()
                    .flatten()
                },
                move |lines| Message::CodeHighlighted(key, lines),
            )
        }))
    }

    fn open_workspace(&mut self, cwd: PathBuf, resume: Resume, focus: bool) -> Task<Message> {
        self.opening = true;
        self.open_error = None;
        if let Some(handle) = &self.bridge {
            handle.open_folder(cwd, resume, focus);
        }
        Task::none()
    }

    fn send_active_op(&self, op: Op) {
        if let Some(tab) = self.active_tab {
            self.send_tab_op(tab, op);
        }
    }

    fn send_tab_op(&self, tab: TabId, op: Op) {
        if let Some(handle) = &self.bridge {
            handle.send_op(tab, op);
        }
    }

    fn persist_open_tabs(&self) {
        let Some(handle) = &self.bridge else {
            return;
        };
        let tabs: Vec<SavedTab> = self
            .sessions
            .iter()
            .filter(|s| !s.closed)
            .map(|s| SavedTab {
                path: s.cwd.clone(),
                session_id: s.session_id.clone(),
                active: self.active_tab == Some(s.tab),
            })
            .collect();
        handle.save_open_tabs(tabs);
    }

    fn handle_bridge_event(&mut self, event: BridgeEvent) -> Task<Message> {
        match event {
            BridgeEvent::Ready {
                handle,
                recent,
                startup,
            } => {
                self.recent = recent;
                self.bridge = Some(handle);
                self.open_launch_targets(startup.targets);
                Task::none()
            }
            BridgeEvent::LaunchForwarded(targets) => {
                if self.closing_window.is_some() {
                    return Task::none();
                }
                self.open_launch_targets(targets);
                window::oldest()
                    .and_then(|id| window::minimize(id, false).chain(window::gain_focus(id)))
            }
            BridgeEvent::RecentFolders(folders) => {
                self.recent = folders;
                Task::none()
            }
            BridgeEvent::TabOpened { tab, cwd, focus } => {
                self.opening = false;
                self.open_error = None;
                if let Some(existing) = self.sessions.iter_mut().find(|s| s.tab == tab) {
                    existing.cwd = cwd;
                } else {
                    let mut session = SessionState::new(tab, cwd);
                    session
                        .model_speeds
                        .clone_from(&self.preferences.model_speeds);
                    self.sessions.push(session);
                }
                if (focus || self.active_tab.is_none()) && self.active_tab != Some(tab) {
                    self.activate_tab(Some(tab));
                }
                self.persist_open_tabs();
                self.refresh_tab_inspectors(tab);
                if self.active_tab == Some(tab) {
                    self.focus_composer_if_ready()
                } else {
                    Task::none()
                }
            }
            BridgeEvent::TabOpenFailed {
                cwd,
                error,
                resume_id,
                focus,
            } => {
                self.opening = false;
                match error {
                    OpenError::AlreadyOpen { tab } => {
                        self.open_error = None;
                        if let Some(id) = resume_id {
                            let session = self.sessions.iter_mut().find(|s| s.tab == tab);
                            if session.is_none_or(|s| {
                                if s.session_id.as_deref() == Some(id.0.as_str()) {
                                    return false;
                                }
                                s.switching = true;
                                true
                            }) {
                                self.send_tab_op(tab, Op::ResumeSession { id });
                            }
                        }
                        if focus {
                            if self.sessions.iter().any(|s| s.tab == tab) {
                                self.update(Message::SelectTab(tab))
                            } else {
                                self.activate_tab(Some(tab));
                                Task::none()
                            }
                        } else {
                            Task::none()
                        }
                    }
                    other => {
                        let msg = format!("{cwd}: {other}");
                        if let Some(s) = self.active_session_mut() {
                            s.action_error = Some(msg.clone());
                        }
                        self.open_error = Some(msg);
                        Task::none()
                    }
                }
            }
            BridgeEvent::TabMessage(msg) => {
                let tab = msg.tab;
                if self.closing_tabs.contains(&tab) {
                    if matches!(msg.payload, Payload::Closed { .. }) {
                        self.closing_tabs.remove(&tab);
                    }
                    return Task::none();
                }
                if !self.sessions.iter().any(|s| s.tab == tab) {
                    if let Payload::Info { info } = &msg.payload {
                        let mut session = SessionState::new(tab, info.cwd.clone());
                        session
                            .model_speeds
                            .clone_from(&self.preferences.model_speeds);
                        self.sessions.push(session);
                        if self.active_tab.is_none() {
                            self.active_tab = Some(tab);
                        }
                    } else {
                        return Task::none();
                    }
                }
                let is_active = self.active_tab == Some(tab);
                let (
                    was_awaiting,
                    was_setup_open,
                    was_trust,
                    was_starting,
                    outcome,
                    now_awaiting,
                    now_setup_open,
                    now_trust,
                    now_starting,
                ) = {
                    let session = self
                        .sessions
                        .iter_mut()
                        .find(|s| s.tab == tab)
                        .expect("session created above");
                    let was_awaiting = session.awaiting_decision();
                    let was_setup_open = session.setup_open;
                    let was_trust = session.trust.is_some();
                    let was_starting = session.starting;
                    let outcome = session.apply_payload(msg.payload);
                    (
                        was_awaiting,
                        was_setup_open,
                        was_trust,
                        was_starting,
                        outcome,
                        session.awaiting_decision(),
                        session.setup_open,
                        session.trust.is_some(),
                        session.starting,
                    )
                };

                let mut tasks = Vec::new();
                if let Some(theme_str) = outcome.theme_from_config
                    && self.preferences.theme.is_none()
                {
                    self.theme_pref = ThemePreference::from_config(&theme_str);
                }
                if let Some(sample) = outcome.model_speed_sample
                    && sample.is_finite()
                    && sample > 0.0
                    && let Some(model) = self
                        .sessions
                        .iter()
                        .find(|s| s.tab == tab)
                        .and_then(|s| s.current_model.clone())
                {
                    let average = self
                        .preferences
                        .model_speeds
                        .entry(model.clone())
                        .or_insert(sample);
                    *average = 0.75 * *average + 0.25 * sample;
                    for session in &mut self.sessions {
                        session.model_speeds.insert(model.clone(), *average);
                    }
                }
                if outcome.refresh_inspectors {
                    self.refresh_tab_inspectors(tab);
                    self.persist_open_tabs();
                }
                if outcome.refresh_mcp {
                    self.send_tab_op(tab, Op::ListMcp);
                }
                if is_active && self.forms.mcp_saving {
                    if outcome.mcp_saved.as_deref() == Some(self.forms.mcp_id.trim()) {
                        self.forms.reset_mcp();
                        self.show_toast("Saved MCP server".to_owned());
                    } else if let Some(error) = outcome.error {
                        self.forms.mcp_error = Some(error);
                        self.forms.mcp_saving = false;
                    }
                }
                if let Some(sig) = outcome.hook_event
                    && is_active
                {
                    match sig {
                        HookSetupSignal::Loaded { request, info } => {
                            if self.forms.hook_setup.active_request == Some(request) {
                                self.forms.hook_setup.load_info(*info, None);
                            }
                        }
                        HookSetupSignal::Saved {
                            request,
                            info,
                            note,
                        } => {
                            if self.forms.hook_setup.active_request == Some(request) {
                                self.forms.hook_setup.load_info(*info, note);
                                self.show_toast("Saved hook configuration".to_owned());
                            }
                        }
                        HookSetupSignal::Pending { request } => {
                            if self.forms.hook_setup.active_request == Some(request) {
                                self.forms.hook_setup.note = Some(
                                    "Waiting for active turn to finish before reloading hook…"
                                        .to_owned(),
                                );
                            }
                        }
                        HookSetupSignal::Failed { request, message } => {
                            if self.forms.hook_setup.active_request == Some(request)
                                || self.forms.hook_setup.checking_request == Some(request)
                            {
                                self.forms.hook_setup.loading = false;
                                self.forms.hook_setup.saving = false;
                                self.forms.hook_setup.checking_request = None;
                                self.forms.hook_setup.error = Some(message);
                            }
                        }
                        HookSetupSignal::CheckResult {
                            request,
                            status,
                            message,
                        } => {
                            if self.forms.hook_setup.checking_request == Some(request) {
                                self.forms.hook_setup.checking_request = None;
                                self.forms.hook_setup.check_result = Some((status, message));
                            }
                        }
                    }
                }
                if let Some(url) = outcome.open_url {
                    let _ = bridge::open_external_url(&url);
                }
                if let Some((path, session_id)) = outcome.open_worktree
                    && let Some(handle) = &self.bridge
                {
                    handle.open_folder(PathBuf::from(path), Resume::Id(session_id), true);
                }
                if let Some(title) = outcome.attention
                    && (!is_active || !self.window_focused)
                    && let Some(session) = self.sessions.iter().find(|s| s.tab == tab)
                {
                    let project = project_name(&session.cwd);
                    let body = if session.title.trim().is_empty() {
                        project
                    } else {
                        format!("{} · {project}", session.title)
                    };
                    tasks.push(window::oldest().and_then(|id| {
                        window::request_user_attention(
                            id,
                            Some(window::UserAttention::Informational),
                        )
                    }));
                    tasks.push(Task::perform(
                        async move { desktop::notify(title, &body).await },
                        |_| Message::Noop,
                    ));
                }
                if outcome.markdown_changed
                    && let Some(session) = self.sessions.iter().find(|s| s.tab == tab)
                {
                    let mut jobs = Vec::new();
                    for item in &session.items {
                        if let TranscriptItem::Assistant {
                            markdown,
                            streaming,
                            ..
                        } = item
                        {
                            jobs.extend(self.highlights.scan_markdown(markdown, *streaming));
                        }
                    }
                    for run in &session.agents {
                        jobs.extend(
                            self.highlights
                                .scan_markdown(&run.markdown, run.ok.is_none()),
                        );
                    }
                    tasks.push(self.spawn_highlight_jobs(jobs));
                }
                if is_active {
                    if outcome.model_switched_with_efforts {
                        self.forms.thinking_picker_open = true;
                    }
                    let is_pinned = self
                        .sessions
                        .iter()
                        .find(|s| s.tab == tab)
                        .is_none_or(|s| s.transcript_pinned);
                    if outcome.scroll_to_end && is_pinned {
                        tasks.push(snap_transcript_end());
                    }
                    if (!was_awaiting && now_awaiting)
                        || (!was_trust && now_trust)
                        || (!was_setup_open && now_setup_open)
                    {
                        tasks.push(unfocus_widgets());
                    } else if (was_awaiting && !now_awaiting)
                        || (was_setup_open && !now_setup_open)
                        || (was_trust && !now_trust)
                        || (was_starting && !now_starting)
                        || outcome.focus_composer
                    {
                        tasks.push(self.focus_composer_if_ready());
                    }
                }
                Task::batch(tasks)
            }
            BridgeEvent::OpError { tab, message } => {
                if let Some(s) = self.sessions.iter_mut().find(|s| s.tab == tab) {
                    s.action_error = Some(message);
                    s.turn_pending = false;
                }
                Task::none()
            }
            BridgeEvent::FilesListed { tab, files } => {
                if let Some(s) = self.sessions.iter_mut().find(|s| s.tab == tab) {
                    s.workspace_files = files;
                }
                Task::none()
            }
            BridgeEvent::SymbolsListed { tab, path, symbols } => {
                if let Some(s) = self.sessions.iter_mut().find(|s| s.tab == tab) {
                    s.symbol_target_path = Some(path);
                    s.symbol_cache = symbols;
                }
                Task::none()
            }
            BridgeEvent::ImagePasted { tab, result } => match result {
                Ok(Some(path)) => self.update(Message::AttachPath(tab, PathBuf::from(path))),
                Ok(None) => Task::none(),
                Err(err) => {
                    if let Some(session) = self.sessions.iter_mut().find(|s| s.tab == tab) {
                        session.action_error = Some(format!("Could not paste image · {err}"));
                    }
                    Task::none()
                }
            },
            BridgeEvent::McpEditorLoaded { tab, id, result } => {
                if self.active_tab == Some(tab)
                    && self.active_modal == Some(ModalKind::Settings)
                    && self.forms.mcp_edit_loading.as_ref() == Some(&id)
                {
                    self.forms.mcp_edit_loading = None;
                    match result {
                        Ok(editor) => {
                            self.forms.show_add_mcp = true;
                            self.forms.mcp_edit_scope = Some(editor.scope);
                            self.forms.mcp_id = id;
                            self.forms.mcp_desc = editor.description;
                            self.forms.mcp_http = !editor.url.is_empty();
                            self.forms.mcp_cmd = editor.command;
                            self.forms.mcp_args = editor.args;
                            self.forms.mcp_cwd = editor.cwd;
                            self.forms.mcp_sandbox = editor.sandbox;
                            self.forms.mcp_url = editor.url;
                            self.forms.mcp_env_rows = editor.env;
                            self.forms.mcp_header_rows = editor.headers;
                        }
                        Err(err) => self.forms.mcp_error = Some(err),
                    }
                }
                Task::none()
            }
            BridgeEvent::ShutdownFinished => {
                if let Some(id) = self.closing_window.take() {
                    window::close(id)
                } else {
                    iced::exit()
                }
            }
        }
    }

    fn open_launch_targets(&mut self, targets: Vec<LaunchTarget>) {
        if let Some(handle) = &self.bridge {
            self.opening |= !targets.is_empty();
            for target in targets {
                let resume = match target.resume {
                    Some(id) => Resume::Id(id),
                    None if target.continue_latest => Resume::Latest,
                    None => Resume::New,
                };
                handle.open_folder(PathBuf::from(target.path), resume, target.focus);
            }
        }
    }

    fn close_hook_setup(&mut self) {
        if let Some(request) = self.forms.hook_setup.checking_request.take() {
            self.send_active_op(Op::CancelHookCheck { request });
        }
        let request_seq = self.forms.hook_setup.request_seq;
        self.forms.hook_setup = crate::hooks_ui::HookSetupState {
            request_seq,
            ..Default::default()
        };
    }

    fn activate_tab(&mut self, tab: Option<TabId>) {
        self.close_hook_setup();
        self.forms.reset_mcp();
        self.forms.service_keys.clear();
        self.forms.settings_drafts.clear();
        self.forms.renaming_title = false;
        self.forms.approvals_picker_open = false;
        self.forms.thinking_picker_open = false;
        self.forms.tasks_selected = None;
        self.forms.suggestion_index = 0;
        self.forms.suggestions_dismissed_for = None;
        self.forms.inline_rewind_item = None;
        self.left_drawer_open = false;
        self.active_tab = tab;
        self.active_modal = None;
    }

    fn refresh_tab_inspectors(&self, tab: TabId) {
        self.send_tab_op(tab, Op::ListSessions);
        self.send_tab_op(tab, Op::ListModels);
        self.send_tab_op(tab, Op::GetContext);
        self.send_tab_op(tab, Op::GetStats);
        self.send_tab_op(tab, Op::ListLsp);
        self.send_tab_op(tab, Op::ListMcp);
        self.send_tab_op(tab, Op::ListMemory);
        self.send_tab_op(tab, Op::ListEgress);
        if let Some(handle) = &self.bridge {
            handle.list_files(tab, 3000);
        }
    }

    fn open_modal(&mut self, modal: ModalKind) -> Task<Message> {
        if self.active_modal == Some(ModalKind::HookSetup) {
            self.close_hook_setup();
        }
        let focus_task = match &modal {
            ModalKind::ProviderKey { .. } => operation::focus(views::modals::PROVIDER_KEY_ID),
            ModalKind::Models => {
                self.forms.model_search.clear();
                self.send_active_op(Op::ListModels);
                operation::focus(views::modals::MODELS_SEARCH_ID)
            }
            ModalKind::Context => {
                self.send_active_op(Op::GetContext);
                unfocus_widgets()
            }
            ModalKind::Egress => {
                self.send_active_op(Op::ListEgress);
                unfocus_widgets()
            }
            ModalKind::Stats => {
                self.send_active_op(Op::GetStats);
                unfocus_widgets()
            }
            ModalKind::Palette | ModalKind::Skills => {
                self.forms.palette_query.clear();
                self.forms.palette_selected = 0;
                operation::focus(views::modals::PALETTE_SEARCH_ID)
            }
            ModalKind::Memory => {
                self.send_active_op(Op::ListMemory);
                unfocus_widgets()
            }
            ModalKind::Settings => {
                self.send_active_op(Op::ListMcp);
                unfocus_widgets()
            }
            ModalKind::Diagnostics => {
                self.send_active_op(Op::ListLsp);
                self.send_active_op(Op::ListLspDiagnostics { server_id: None });
                unfocus_widgets()
            }
            ModalKind::Doctor => {
                self.send_active_op(Op::RunDoctor);
                unfocus_widgets()
            }
            ModalKind::Instructions => {
                self.send_active_op(Op::ListInstructions);
                unfocus_widgets()
            }
            ModalKind::Profiles => {
                self.send_active_op(Op::ListProfiles);
                unfocus_widgets()
            }
            ModalKind::Rewind => {
                self.send_active_op(Op::ListRewindPoints);
                unfocus_widgets()
            }
            ModalKind::Tasks => {
                if self.forms.tasks_selected.is_none()
                    && let Some(s) = self.active_session()
                    && !s.agents.is_empty()
                {
                    self.forms.tasks_selected = Some(s.agents.len() - 1);
                }
                unfocus_widgets()
            }
            ModalKind::Diff { .. }
            | ModalKind::DiffReview
            | ModalKind::Tour
            | ModalKind::Compat
            | ModalKind::Keys
            | ModalKind::HookSetup
            | ModalKind::Trust => unfocus_widgets(),
        };
        self.active_modal = Some(modal);
        focus_task
    }

    fn answer_approval(&mut self, decision: ApprovalDecision) -> Task<Message> {
        let pending = self.active_session_mut().and_then(|s| s.approval.take());
        self.forms.reset_approval();
        if let Some(pending) = pending {
            self.send_active_op(Op::ApprovalResponse {
                call_id: pending.call_id,
                decision,
            });
        }
        self.focus_composer_if_ready()
    }

    fn submit_active_prompt(&mut self) -> Task<Message> {
        let Some(session) = self.active_session_mut() else {
            return Task::none();
        };
        if session.closed
            || session.starting
            || session.trust.is_some()
            || session.awaiting_decision()
        {
            return Task::none();
        }
        let raw = session.draft.text();
        let trimmed = raw.trim().to_owned();
        if trimmed.is_empty()
            && session.attached_files.is_empty()
            && session.attached_images.is_empty()
        {
            return Task::none();
        }

        // Intercept client-side built-in slash commands before sending a model turn.
        if trimmed.starts_with('/')
            && session.attached_files.is_empty()
            && session.attached_images.is_empty()
            && let Some(task) = self.try_handle_slash_command(&trimmed)
        {
            if let Some(s) = self.active_session_mut() {
                s.draft = text_editor::Content::new();
                s.history_cursor = None;
            }
            return Task::batch([task, self.focus_composer_if_ready()]);
        }

        let Some(session) = self.active_session_mut() else {
            return Task::none();
        };
        if session.is_busy()
            && session.attached_files.is_empty()
            && session.attached_images.is_empty()
            && (session.steer_mode || trimmed.starts_with('!'))
        {
            return self.submit_active_steer();
        }
        if session.current_model.is_none() {
            session.setup_open = true;
            return unfocus_widgets();
        }

        let files = std::mem::take(&mut session.attached_files);
        let images = std::mem::take(&mut session.attached_images);
        session.draft = text_editor::Content::new();
        session.history_cursor = None;
        session.stashed_draft = None;

        let mut items: Vec<InputItem> = Vec::new();
        for f in &files {
            items.push(InputItem::File { path: f.clone() });
        }
        for img in &images {
            items.push(InputItem::Image { path: img.clone() });
        }
        if !trimmed.is_empty() {
            items.push(InputItem::Text {
                text: trimmed.clone(),
            });
        }
        session.submit_user_message(trimmed, files, images);
        let pinned = session.transcript_pinned;

        self.send_active_op(Op::UserTurn {
            items,
            overrides: TurnOverrides::default(),
        });
        let scroll = if pinned {
            snap_transcript_end()
        } else {
            Task::none()
        };
        Task::batch([scroll, self.focus_composer_if_ready()])
    }

    fn submit_active_steer(&mut self) -> Task<Message> {
        let Some(session) = self.active_session_mut() else {
            return Task::none();
        };
        if session.closed
            || session.starting
            || session.trust.is_some()
            || session.awaiting_decision()
        {
            return Task::none();
        }
        let raw = session.draft.text();
        let trimmed = raw.trim();
        let body = trimmed
            .strip_prefix('!')
            .map_or(trimmed, str::trim_start)
            .trim()
            .to_owned();
        if body.is_empty() {
            if trimmed == "!" {
                self.show_toast("Type a note after '!' to steer the active turn".to_owned());
            }
            return self.focus_composer_if_ready();
        }
        if !session.is_busy() {
            session.steer_mode = false;
            return self.submit_active_prompt();
        }
        session.draft = text_editor::Content::new();
        session.history_cursor = None;
        session.stashed_draft = None;
        session.steer_mode = false;
        let pinned = session.transcript_pinned;
        self.send_active_op(Op::Steer { text: body });
        let scroll = if pinned {
            snap_transcript_end()
        } else {
            Task::none()
        };
        Task::batch([scroll, self.focus_composer_if_ready()])
    }

    fn accept_active_suggestion(&mut self, submit_if_complete: bool) -> Task<Message> {
        let Some(session) = self.active_session() else {
            return Task::none();
        };
        let draft = session.draft.text();
        let dismissed = self.forms.suggestions_dismissed_for.as_deref() == Some(draft.as_str());
        let items = if dismissed {
            Vec::new()
        } else {
            composer_suggestions(&draft, session)
        };
        if items.is_empty() {
            return if submit_if_complete {
                self.submit_active_prompt()
            } else {
                Task::none()
            };
        }
        let idx = self.forms.suggestion_index.min(items.len() - 1);
        let picked = items[idx].clone();
        self.forms.suggestion_index = 0;
        self.forms.suggestions_dismissed_for = None;

        match picked {
            ComposerSuggestion::Slash {
                command,
                append_space,
                builtin,
                ..
            } => {
                if submit_if_complete && builtin && !append_space {
                    if let Some(s) = self.active_session_mut() {
                        s.set_draft_text(&command);
                    }
                    self.submit_active_prompt()
                } else {
                    if let Some(s) = self.active_session_mut() {
                        s.set_draft_text(&format!("{command} "));
                    }
                    self.focus_composer_if_ready()
                }
            }
            ComposerSuggestion::File { path } => self.update(Message::InsertMention(path)),
            ComposerSuggestion::Symbol { path, symbol, .. } => {
                self.update(Message::InsertSymbolMention { path, symbol })
            }
        }
    }

    fn send_user_text_turn(&mut self, text: String) -> Task<Message> {
        let Some(session) = self.active_session_mut() else {
            return Task::none();
        };
        if session.current_model.is_none() {
            session.setup_open = true;
            return unfocus_widgets();
        }
        session.submit_user_message(text.clone(), Vec::new(), Vec::new());
        let pinned = session.transcript_pinned;
        self.send_active_op(Op::UserTurn {
            items: vec![InputItem::Text { text }],
            overrides: TurnOverrides::default(),
        });
        let scroll = if pinned {
            snap_transcript_end()
        } else {
            Task::none()
        };
        Task::batch([scroll, self.focus_composer_if_ready()])
    }

    fn try_handle_slash_command(&mut self, input: &str) -> Option<Task<Message>> {
        let mut parts = input.splitn(2, char::is_whitespace);
        let cmd = parts.next()?.trim().to_ascii_lowercase();
        let arg = parts.next().map(str::trim).unwrap_or("");
        match cmd.as_str() {
            "/models" | "/model" => {
                if let Some((provider, model)) = arg.split_once('/')
                    && !provider.is_empty()
                    && !model.is_empty()
                {
                    self.send_active_op(Op::SetModel {
                        provider: ProviderId::from(provider.to_owned()),
                        model: ModelId::from(model.to_owned()),
                    });
                    self.show_toast(format!("Switched model to {provider}/{model}"));
                    return Some(Task::none());
                }
                let task = self.open_modal(ModalKind::Models);
                if !arg.is_empty() {
                    self.forms.model_search = arg.to_owned();
                }
                Some(task)
            }
            "/context" | "/ctx" => Some(self.open_modal(ModalKind::Context)),
            "/compact" | "/summarize" | "/summary" => {
                let focus = (!arg.is_empty()).then(|| arg.to_owned());
                self.send_active_op(Op::Compact { focus });
                Some(Task::none())
            }
            "/diff" | "/changes" => {
                let scope = match arg.to_ascii_lowercase().as_str() {
                    "session" | "all" => quack_protocol::DiffScope::Session,
                    _ => quack_protocol::DiffScope::LastTurn,
                };
                Some(self.update(Message::OpenDiffReview { scope, path: None }))
            }
            "/tour" | "/walkthrough" => {
                let mut scope = quack_protocol::DiffScope::LastTurn;
                let mut regenerate = false;
                for word in arg.split_whitespace() {
                    match word.to_ascii_lowercase().as_str() {
                        "session" | "all" => scope = quack_protocol::DiffScope::Session,
                        "--fresh" | "fresh" | "--regenerate" => regenerate = true,
                        _ => {}
                    }
                }
                Some(self.update(Message::OpenTour { scope, regenerate }))
            }
            "/steer" | "/whisper" => {
                if arg.is_empty() {
                    self.show_toast(
                        "Usage: /steer <message> (or start with '!' while running)".to_owned(),
                    );
                } else {
                    let is_busy = self.active_session().is_some_and(|s| s.is_busy());
                    if is_busy {
                        self.send_active_op(Op::Steer {
                            text: arg.to_owned(),
                        });
                    } else if let Some(s) = self.active_session_mut() {
                        let text = arg.to_owned();
                        s.submit_user_message(text.clone(), Vec::new(), Vec::new());
                        self.send_active_op(Op::UserTurn {
                            items: vec![InputItem::Text { text }],
                            overrides: TurnOverrides::default(),
                        });
                    }
                }
                Some(Task::none())
            }
            "/prune" => Some(self.update(Message::PruneContext(None))),
            "/probe" => {
                let task = self.open_modal(ModalKind::Models);
                self.send_active_op(Op::ProbeToolCalling);
                Some(task)
            }
            "/stats" | "/usage" | "/cost" => Some(self.open_modal(ModalKind::Stats)),
            "/egress" | "/shield" | "/network" => Some(self.open_modal(ModalKind::Egress)),
            "/memory" => Some(self.open_modal(ModalKind::Memory)),
            "/settings" | "/config" => {
                if !arg.is_empty() {
                    self.forms.settings_section = match arg.to_ascii_lowercase().as_str() {
                        "paths" | "storage" => SettingsSection::Paths,
                        "models" | "model" | "setup" => SettingsSection::Models,
                        "agent" | "context" | "tools" => SettingsSection::Agent,
                        "network" | "telemetry" | "egress" => SettingsSection::Network,
                        "security" | "sandbox" | "permissions" | "bundles" => {
                            SettingsSection::Security
                        }
                        "extensions" | "mcp" | "hooks" => SettingsSection::Extensions,
                        "interface" | "ui" | "toml" => SettingsSection::Interface,
                        _ => self.forms.settings_section,
                    };
                }
                Some(self.open_modal(ModalKind::Settings))
            }
            "/mcp" | "/hooks" => {
                self.forms.settings_section = SettingsSection::Extensions;
                Some(self.open_modal(ModalKind::Settings))
            }
            "/bundles" => {
                self.forms.settings_section = SettingsSection::Security;
                Some(self.open_modal(ModalKind::Settings))
            }
            "/scope" => {
                let next = match arg.to_ascii_lowercase().as_str() {
                    "project" | ".quack" => WriteScope::Project,
                    "user" | "global" => WriteScope::User,
                    _ => match self.forms.settings_scope() {
                        WriteScope::User => WriteScope::Project,
                        _ => WriteScope::User,
                    },
                };
                self.forms.settings_scope = Some(next);
                self.forms.model_write_scope = Some(next);
                let lbl = if next == WriteScope::Project {
                    "Project (.quack/)"
                } else {
                    "User config"
                };
                self.show_toast(format!("Save scope: {lbl}"));
                Some(Task::none())
            }
            "/key" if !arg.is_empty() => {
                Some(self.open_modal(ModalKind::ProviderKey { id: arg.to_owned() }))
            }
            "/providers" | "/setup" | "/key" => Some(self.update(Message::ToggleSetup(true))),
            "/doctor" => Some(self.open_modal(ModalKind::Doctor)),
            "/diagnostics" | "/diag" | "/lsp" => Some(self.open_modal(ModalKind::Diagnostics)),
            "/tasks" | "/subagents" => Some(self.open_modal(ModalKind::Tasks)),
            "/profiles" | "/profile" => {
                if !arg.is_empty() {
                    self.send_active_op(Op::SetProfile { id: arg.to_owned() });
                    self.send_active_op(Op::ListProfiles);
                    self.show_toast(format!("Profile: {arg}"));
                    return Some(Task::none());
                }
                Some(self.open_modal(ModalKind::Profiles))
            }
            "/instructions" | "/agents" => Some(self.open_modal(ModalKind::Instructions)),
            "/init" => Some(self.update(Message::InitInstructions)),
            "/rewind" => {
                if arg.is_empty() {
                    return Some(self.open_modal(ModalKind::Rewind));
                }
                let mut back: Option<u32> = None;
                let mut conversation = true;
                let mut files = true;
                let mut force = false;
                for tok in arg.split_whitespace() {
                    match tok.to_ascii_lowercase().as_str() {
                        "--force" | "-f" => force = true,
                        "conversation" | "chat" => {
                            conversation = true;
                            files = false;
                        }
                        "files" => {
                            conversation = false;
                            files = true;
                        }
                        "both" => {
                            conversation = true;
                            files = true;
                        }
                        other => {
                            if let Ok(n) = other.parse::<u32>()
                                && n >= 1
                                && back.is_none()
                            {
                                back = Some(n);
                            } else {
                                self.show_toast(
                                    "Usage: /rewind [n] [both|conversation|files] [--force]"
                                        .to_owned(),
                                );
                                return Some(Task::none());
                            }
                        }
                    }
                }
                let back = back.unwrap_or(1);
                Some(self.update(Message::RewindTo {
                    back,
                    conversation,
                    files,
                    force,
                }))
            }
            "/compat" => Some(self.open_modal(ModalKind::Compat)),
            "/skills" => Some(self.open_modal(ModalKind::Skills)),
            "/commands" => {
                let task = self.open_modal(ModalKind::Palette);
                self.forms.palette_query = "/".to_owned();
                Some(task)
            }
            "/sandbox" => match arg.to_ascii_lowercase().as_str() {
                "" => Some(self.update(Message::ToggleSandbox)),
                "on" | "true" => {
                    self.send_active_op(Op::SetSandbox { off: false });
                    Some(Task::none())
                }
                "off" | "false" => {
                    self.send_active_op(Op::SetSandbox { off: true });
                    Some(Task::none())
                }
                _ => {
                    self.show_toast("Usage: /sandbox [on|off]".to_owned());
                    Some(Task::none())
                }
            },
            "/yolo" => {
                let explicit = match arg.to_ascii_lowercase().as_str() {
                    "on" => Some(true),
                    "off" => Some(false),
                    _ => None,
                };
                Some(self.update(Message::ToggleYolo(explicit)))
            }
            "/copy" => {
                let last = self
                    .active_session()
                    .and_then(|s| s.last_assistant_text())
                    .map(str::to_owned);
                let Some(reply) = last else {
                    self.show_toast("No assistant reply to copy yet".to_owned());
                    return Some(Task::none());
                };
                if arg.eq_ignore_ascii_case("code") {
                    if let Some(code) = extract_last_code_block(&reply) {
                        self.show_toast("Copied last code block".to_owned());
                        Some(clipboard::write(code))
                    } else {
                        self.show_toast("No code block in last reply".to_owned());
                        Some(Task::none())
                    }
                } else {
                    self.show_toast("Copied last reply".to_owned());
                    Some(clipboard::write(reply))
                }
            }
            "/plan" => {
                let lower = arg.to_ascii_lowercase();
                match lower.as_str() {
                    "" => {
                        self.send_active_op(Op::SetWorkMode {
                            mode: WorkMode::Plan,
                        });
                        Some(Task::none())
                    }
                    "off" | "exit" => {
                        self.send_active_op(Op::SetWorkMode {
                            mode: WorkMode::Edit,
                        });
                        Some(Task::none())
                    }
                    "accept" | "go" => Some(self.update(Message::AcceptPlan(false))),
                    "accept fresh" | "accept clean" | "fresh" => {
                        Some(self.update(Message::AcceptPlan(true)))
                    }
                    _ => {
                        self.send_active_op(Op::SetWorkMode {
                            mode: WorkMode::Plan,
                        });
                        Some(self.send_user_text_turn(arg.to_owned()))
                    }
                }
            }
            "/edit" => {
                self.send_active_op(Op::SetWorkMode {
                    mode: WorkMode::Edit,
                });
                if arg.is_empty() {
                    Some(Task::none())
                } else {
                    Some(self.send_user_text_turn(arg.to_owned()))
                }
            }
            "/permissions" | "/mode" | "/approvals" => {
                let lower = arg.to_ascii_lowercase();
                if lower.is_empty() {
                    let next = match self.active_session().map(|s| s.approvals) {
                        Some(ApprovalPolicy::Ask) => ApprovalPolicy::Allow,
                        _ => ApprovalPolicy::Ask,
                    };
                    return Some(self.update(Message::SetApprovalPolicy(next)));
                }
                match lower.as_str() {
                    "plan" => {
                        self.send_active_op(Op::SetWorkMode {
                            mode: WorkMode::Plan,
                        });
                        Some(Task::none())
                    }
                    "edit" => {
                        self.send_active_op(Op::SetWorkMode {
                            mode: WorkMode::Edit,
                        });
                        Some(Task::none())
                    }
                    "allow" | "full-auto" => {
                        Some(self.update(Message::SetApprovalPolicy(ApprovalPolicy::Allow)))
                    }
                    "yolo" => Some(self.update(Message::SetApprovalPolicy(ApprovalPolicy::Yolo))),
                    "auto-edit" => {
                        Some(self.update(Message::SetApprovalPolicy(ApprovalPolicy::AutoEdit)))
                    }
                    "read-only" => {
                        Some(self.update(Message::SetApprovalPolicy(ApprovalPolicy::ReadOnly)))
                    }
                    "ask" => Some(self.update(Message::SetApprovalPolicy(ApprovalPolicy::Ask))),
                    _ => {
                        self.show_toast(format!("Unknown approval policy: {arg}"));
                        Some(Task::none())
                    }
                }
            }
            "/new" | "/clear" => {
                if self.active_session().is_some_and(SessionState::is_busy) {
                    self.show_toast("Wait for the active turn or press Esc first".to_owned());
                    return Some(Task::none());
                }
                self.send_active_op(Op::NewSession);
                self.send_active_op(Op::ListSessions);
                Some(Task::none())
            }
            "/resume" | "/sessions" | "/session" => {
                if !arg.is_empty() {
                    return Some(
                        self.update(Message::ResumeSession(quack_protocol::SessionId(
                            arg.to_owned(),
                        ))),
                    );
                }
                self.send_active_op(Op::ListSessions);
                self.rail_tab = RailTab::Projects;
                if self.window_width <= 960.0 {
                    self.left_drawer_open = true;
                }
                self.show_toast("Refreshed saved jobs in left rail".to_owned());
                Some(Task::none())
            }
            "/fork" => {
                let mut toks = arg.split_whitespace();
                if toks.next() == Some("--worktree") {
                    let rest = toks.collect::<Vec<_>>().join(" ");
                    let name = (!rest.is_empty()).then_some(rest);
                    self.send_active_op(Op::ForkWorktree { name });
                    self.send_active_op(Op::ListSessions);
                    return Some(Task::none());
                }
                self.send_active_op(Op::ForkSession {
                    title: (!arg.is_empty()).then(|| arg.to_owned()),
                });
                self.send_active_op(Op::ListSessions);
                Some(Task::none())
            }
            "/worktree" | "/wt" => {
                let name = (!arg.is_empty()).then(|| arg.to_owned());
                self.send_active_op(Op::ForkWorktree { name });
                Some(Task::none())
            }
            "/title" => {
                if arg.is_empty() {
                    Some(self.update(Message::StartRename))
                } else {
                    self.send_active_op(Op::SetTitle {
                        title: arg.to_owned(),
                    });
                    self.show_toast(format!("Renamed job to {arg}"));
                    Some(Task::none())
                }
            }
            "/undo" => match arg {
                "" => Some(self.update(Message::UndoLastEdit)),
                "--force" | "-f" => {
                    if let Some(s) = self.active_session_mut() {
                        s.pending_restore = None;
                        s.restore_conflicts.clear();
                    }
                    self.send_active_op(Op::Undo {
                        checkpoint: None,
                        force: true,
                    });
                    Some(Task::none())
                }
                _ => {
                    self.show_toast("Usage: /undo [--force]".to_owned());
                    Some(Task::none())
                }
            },
            "/reload" => {
                self.send_active_op(Op::ReloadConfig);
                Some(Task::none())
            }
            "/trust" => {
                let lower = arg.to_ascii_lowercase();
                match lower.as_str() {
                    "" => Some(self.open_modal(ModalKind::Trust)),
                    "later" => Some(self.update(Message::DeferProjectTrust)),
                    "trusted" | "settings-only" | "ignored" => {
                        Some(self.update(Message::TrustProject(lower)))
                    }
                    _ => {
                        self.show_toast(
                            "Usage: /trust trusted | settings-only | ignored".to_owned(),
                        );
                        Some(Task::none())
                    }
                }
            }
            "/export" => {
                let (first, rest) = arg.split_once(char::is_whitespace).unwrap_or((arg, ""));
                let unquote = |value: &str| {
                    let value = value.trim();
                    value
                        .strip_prefix('"')
                        .and_then(|v| v.strip_suffix('"'))
                        .unwrap_or(value)
                        .to_owned()
                };
                let (format, path) = match first.to_ascii_lowercase().as_str() {
                    "json" => (ExportFormat::Json, unquote(rest)),
                    "md" | "markdown" => (ExportFormat::Markdown, unquote(rest)),
                    _ => {
                        let path = unquote(arg);
                        let format = if path.to_ascii_lowercase().ends_with(".json") {
                            ExportFormat::Json
                        } else {
                            ExportFormat::Markdown
                        };
                        (format, path)
                    }
                };
                if !path.is_empty() {
                    self.send_active_op(Op::Export {
                        format,
                        path: Some(path),
                    });
                    Some(Task::none())
                } else {
                    Some(self.update(Message::ExportSession(format)))
                }
            }
            "/theme" => {
                self.theme_pref = match arg.to_ascii_lowercase().as_str() {
                    "light" | "day" => ThemePreference::Light,
                    "dark" | "night" => ThemePreference::Dark,
                    "auto" | "system" => ThemePreference::System,
                    _ => self.theme_pref.cycle(),
                };
                self.preferences.theme = Some(self.theme_pref);
                self.show_toast(format!("Theme: {}", self.theme_pref.label()));
                Some(Task::none())
            }
            "/thinking" | "/think" | "/reasoning" => {
                let lower = arg.to_ascii_lowercase();
                if lower.is_empty() {
                    let has_efforts = self
                        .active_session()
                        .is_some_and(|s| !s.reasoning_efforts.is_empty());
                    if has_efforts {
                        return Some(self.update(Message::ToggleThinkingPicker));
                    }
                    return Some(self.update(Message::CycleShowReasoning));
                }
                match lower.as_str() {
                    "hide" | "hidden" | "off" => {
                        if let Some(s) = self.active_session_mut() {
                            s.show_reasoning = crate::session::ShowReasoningMode::Hidden;
                        }
                        self.show_toast("Field thoughts: hidden".to_owned());
                    }
                    "show" | "expanded" | "on" => {
                        if let Some(s) = self.active_session_mut() {
                            s.show_reasoning = crate::session::ShowReasoningMode::Expanded;
                        }
                        self.show_toast("Field thoughts: expanded".to_owned());
                    }
                    "collapsed" => {
                        if let Some(s) = self.active_session_mut() {
                            s.show_reasoning = crate::session::ShowReasoningMode::Collapsed;
                        }
                        self.show_toast("Field thoughts: collapsed".to_owned());
                    }
                    "default" => {
                        return Some(self.update(Message::SetReasoningEffort(None)));
                    }
                    _ => {
                        let effort = lower
                            .strip_prefix("level ")
                            .map(str::trim)
                            .unwrap_or(&lower)
                            .to_owned();
                        if !effort.is_empty() {
                            return Some(self.update(Message::SetReasoningEffort(Some(effort))));
                        }
                    }
                }
                Some(Task::none())
            }
            "/update" => Some(self.update(Message::CheckUpdates)),
            "/keys" => Some(self.open_modal(ModalKind::Keys)),
            "/help" | "/?" => Some(self.open_modal(ModalKind::Palette)),
            "/quit" | "/exit" => {
                Some(window::oldest().and_then(|id| Task::done(Message::WindowCloseRequested(id))))
            }
            _ => None,
        }
    }

    fn execute_palette_action(&mut self, action: PaletteAction) -> Task<Message> {
        match action {
            PaletteAction::OpenModal(m) => self.open_modal(m),
            PaletteAction::OpenSetup => self.update(Message::ToggleSetup(true)),
            PaletteAction::NewJob => self.update(Message::NewJob),
            PaletteAction::ForkSession => self.update(Message::ForkSession),
            PaletteAction::ForkWorktree => self.update(Message::ForkWorktree),
            PaletteAction::TryAnotherModel => self.update(Message::TryAnotherModel),
            PaletteAction::CompactContext => self.update(Message::CompactContext),
            PaletteAction::PruneContext => self.update(Message::PruneContext(None)),
            PaletteAction::ProbeToolCalling => {
                let task = self.open_modal(ModalKind::Models);
                self.send_active_op(Op::ProbeToolCalling);
                task
            }
            PaletteAction::CheckUpdates => self.update(Message::CheckUpdates),
            PaletteAction::InitInstructions => self.update(Message::InitInstructions),
            PaletteAction::OpenDiffReview => self.update(Message::OpenDiffReview {
                scope: quack_protocol::DiffScope::LastTurn,
                path: None,
            }),
            PaletteAction::OpenTour => self.update(Message::OpenTour {
                scope: quack_protocol::DiffScope::LastTurn,
                regenerate: false,
            }),
            PaletteAction::UndoLast => self.update(Message::UndoLastEdit),
            PaletteAction::ToggleWorkMode => {
                let next = match self.active_session().map(|s| s.work_mode) {
                    Some(WorkMode::Plan) => WorkMode::Edit,
                    _ => WorkMode::Plan,
                };
                self.update(Message::SetWorkMode(next))
            }
            PaletteAction::ToggleApprovalPolicy => {
                let next = match self.active_session().map(|s| s.approvals) {
                    Some(ApprovalPolicy::Ask) => ApprovalPolicy::Allow,
                    _ => ApprovalPolicy::Ask,
                };
                self.update(Message::SetApprovalPolicy(next))
            }
            PaletteAction::ToggleYolo => self.update(Message::ToggleYolo(None)),
            PaletteAction::ToggleSandbox => self.update(Message::ToggleSandbox),
            PaletteAction::CycleTheme => self.update(Message::CycleTheme),
            PaletteAction::CycleReasoning => self.update(Message::CycleShowReasoning),
            PaletteAction::ReloadConfig => self.update(Message::ReloadConfig),
            PaletteAction::ExportMarkdown => {
                self.update(Message::ExportSession(ExportFormat::Markdown))
            }
            PaletteAction::ExportJson => self.update(Message::ExportSession(ExportFormat::Json)),
            PaletteAction::CopyLastReply => {
                if let Some(reply) = self
                    .active_session()
                    .and_then(|s| s.last_assistant_text())
                    .map(str::to_owned)
                {
                    self.show_toast("Copied last reply".to_owned());
                    clipboard::write(reply)
                } else {
                    self.show_toast("No assistant reply to copy yet".to_owned());
                    Task::none()
                }
            }
            PaletteAction::CopyLastCode => {
                if let Some(code) = self
                    .active_session()
                    .and_then(|s| s.last_assistant_text())
                    .and_then(extract_last_code_block)
                {
                    self.show_toast("Copied last code block".to_owned());
                    clipboard::write(code)
                } else {
                    self.show_toast("No code block in last reply".to_owned());
                    Task::none()
                }
            }
            PaletteAction::ZoomIn => self.update(Message::AdjustUiScale(0.05)),
            PaletteAction::ZoomOut => self.update(Message::AdjustUiScale(-0.05)),
            PaletteAction::ResetZoom => self.update(Message::ResetUiScale),
            PaletteAction::OpenFolder => self.update(Message::PickFolder),
            PaletteAction::SwitchTab(tab) => self.update(Message::SelectTab(tab)),
            PaletteAction::InsertComposerText(text) => {
                if let Some(s) = self.active_session_mut() {
                    s.set_draft_text(&text);
                }
                self.focus_composer_if_ready()
            }
            PaletteAction::RunSlash(raw) => {
                if let Some(task) = self.try_handle_slash_command(&raw) {
                    task
                } else {
                    self.send_user_text_turn(raw)
                }
            }
        }
    }

    fn palette_entries(&self) -> Vec<PaletteEntry> {
        let skills_only = match self.active_modal {
            Some(ModalKind::Palette) => false,
            Some(ModalKind::Skills) => true,
            _ => return Vec::new(),
        };
        self.active_session().map_or_else(Vec::new, |active| {
            palette_entries(
                active,
                &self.sessions,
                &self.forms.palette_query,
                skills_only,
            )
        })
    }

    fn handle_key(&mut self, key: keyboard::Key, modifiers: keyboard::Modifiers) -> Task<Message> {
        // Palette keyboard navigation (Up / Down).
        if matches!(
            self.active_modal,
            Some(ModalKind::Palette | ModalKind::Skills)
        ) && !modifiers.command()
            && !modifiers.alt()
            && !modifiers.control()
        {
            match &key {
                keyboard::Key::Named(
                    direction @ (keyboard::key::Named::ArrowDown | keyboard::key::Named::ArrowUp),
                ) => {
                    let len = self.palette_entries().len();
                    if len == 0 {
                        return Task::none();
                    }
                    let cur = self.forms.palette_selected.min(len - 1);
                    self.forms.palette_selected = if *direction == keyboard::key::Named::ArrowDown {
                        (cur + 1) % len
                    } else {
                        (cur + len - 1) % len
                    };
                    return scroll_to_child(
                        views::modals::PALETTE_RESULTS_ID,
                        views::modals::palette_row_id(self.forms.palette_selected),
                        true,
                    );
                }
                _ => {}
            }
        }

        // Ctrl/Cmd + = / - / 0 adjusts UI text scale.
        if modifiers.command() {
            match &key {
                keyboard::Key::Character(c) if c == "=" || c == "+" => {
                    return self.update(Message::AdjustUiScale(0.05));
                }
                keyboard::Key::Character(c) if c == "-" || c == "_" => {
                    return self.update(Message::AdjustUiScale(-0.05));
                }
                keyboard::Key::Character(c) if c == "0" => {
                    return self.update(Message::ResetUiScale);
                }
                _ => {}
            }
        }
        // Ctrl/Cmd+K toggles the Command Palette anywhere in a workspace.
        if modifiers.command()
            && matches!(&key, keyboard::Key::Character(c) if c.eq_ignore_ascii_case("k"))
        {
            if self.active_session().is_some_and(|s| s.trust.is_none()) {
                if self.active_modal == Some(ModalKind::Palette) {
                    return self.update(Message::CloseModal);
                } else {
                    return self.open_modal(ModalKind::Palette);
                }
            }
            return Task::none();
        }

        // Ctrl/Cmd+D opens/toggles the Net-Diff PR Review modal.
        if modifiers.command()
            && !modifiers.shift()
            && matches!(&key, keyboard::Key::Character(c) if c.eq_ignore_ascii_case("d"))
        {
            if self
                .active_session()
                .is_some_and(|s| s.trust.is_none() && !s.awaiting_decision())
            {
                if self.active_modal == Some(ModalKind::DiffReview) {
                    return self.update(Message::CloseModal);
                }
                return self.update(Message::OpenDiffReview {
                    scope: quack_protocol::DiffScope::LastTurn,
                    path: None,
                });
            }
            return Task::none();
        }

        // Shift+Tab toggles Plan / Edit mode (TUI parity).
        if modifiers.shift() && key == keyboard::Key::Named(keyboard::key::Named::Tab) {
            if let Some(s) = self.active_session()
                && s.trust.is_none()
                && !s.awaiting_decision()
            {
                let next = match s.work_mode {
                    WorkMode::Edit => WorkMode::Plan,
                    WorkMode::Plan => WorkMode::Edit,
                };
                self.send_active_op(Op::SetWorkMode { mode: next });
            }
            return Task::none();
        }

        // Ctrl+Y toggles Ask / Allow approvals (TUI parity).
        if modifiers.control()
            && !modifiers.shift()
            && matches!(&key, keyboard::Key::Character(c) if c.eq_ignore_ascii_case("y"))
        {
            if let Some(s) = self.active_session()
                && s.trust.is_none()
                && !s.awaiting_decision()
            {
                let next = match s.approvals {
                    ApprovalPolicy::Ask => ApprovalPolicy::Allow,
                    _ => ApprovalPolicy::Ask,
                };
                return self.update(Message::SetApprovalPolicy(next));
            }
            return Task::none();
        }

        // Ctrl+T cycles Field Thoughts visibility (TUI parity).
        if modifiers.control()
            && !modifiers.shift()
            && matches!(&key, keyboard::Key::Character(c) if c.eq_ignore_ascii_case("t"))
        {
            return self.update(Message::CycleShowReasoning);
        }

        // Alt+Up / Alt+Down steps through prompt history.
        if modifiers.alt() {
            if key == keyboard::Key::Named(keyboard::key::Named::ArrowUp) {
                return self.update(Message::HistoryStep(true));
            }
            if key == keyboard::Key::Named(keyboard::key::Named::ArrowDown) {
                return self.update(Message::HistoryStep(false));
            }
        }

        // Specimen Plate keyboard shortcuts (Enter approves, Esc denies).
        if let Some(s) = self.active_session()
            && let Some(approval) = &s.approval
            && !self.forms.approval_feedback_open
        {
            if key == keyboard::Key::Named(keyboard::key::Named::Enter) {
                return if matches!(
                    approval.request,
                    quack_protocol::ApprovalRequest::EgressSecrets { .. }
                ) {
                    self.update(Message::ApproveRedactAndSend)
                } else {
                    self.update(Message::ApproveOnce)
                };
            }
            if key == keyboard::Key::Named(keyboard::key::Named::Escape) {
                return self.update(Message::DenyApproval);
            }
        }

        // Escape dismisses modals, inline rename, thinking picker, interrupts active turn,
        // or double-Escape (`Esc Esc` within 500ms) opens Rewind, as in the TUI.
        if key == keyboard::Key::Named(keyboard::key::Named::Escape) {
            if self.forms.renaming_title {
                self.forms.renaming_title = false;
                self.last_esc_at = None;
                return self.focus_composer_if_ready();
            }
            if self.active_modal.is_some() {
                self.last_esc_at = None;
                return self.update(Message::CloseModal);
            }
            if self.forms.approvals_picker_open {
                self.forms.approvals_picker_open = false;
                self.last_esc_at = None;
                return self.focus_composer_if_ready();
            }
            if self.forms.thinking_picker_open {
                self.forms.thinking_picker_open = false;
                self.last_esc_at = None;
                return self.focus_composer_if_ready();
            }
            if self.forms.inline_rewind_item.is_some() {
                self.forms.inline_rewind_item = None;
                self.last_esc_at = None;
                return self.focus_composer_if_ready();
            }
            if self.active_session().is_some_and(SessionState::is_busy) {
                self.last_esc_at = None;
                return self.update(Message::InterruptTurn);
            }
            let now = Instant::now();
            if let Some(prev) = self.last_esc_at
                && now.duration_since(prev) <= Duration::from_millis(500)
            {
                self.last_esc_at = None;
                if self
                    .active_session()
                    .is_some_and(|s| s.trust.is_none() && !s.items.is_empty())
                {
                    return self.open_modal(ModalKind::Rewind);
                }
                return Task::none();
            }
            self.last_esc_at = Some(now);
        }

        Task::none()
    }
}

fn snap_transcript_end() -> Task<Message> {
    operation::snap_to(
        views::transcript::TRANSCRIPT_SCROLL_ID,
        scrollable::RelativeOffset::END,
    )
}

struct ScrollToChild {
    scroll_id: iced::advanced::widget::Id,
    child_id: iced::advanced::widget::Id,
    viewport: Option<(f32, f32, f32)>,
    offset: Option<f32>,
    keep_visible: bool,
}

fn scroll_to_child(scroll_id: &'static str, child_id: String, keep_visible: bool) -> Task<Message> {
    iced::advanced::widget::operate(ScrollToChild {
        scroll_id: scroll_id.into(),
        child_id: child_id.into(),
        viewport: None,
        offset: None,
        keep_visible,
    })
    .then(move |y| operation::scroll_to(scroll_id, scrollable::AbsoluteOffset { x: 0.0, y }))
}

impl iced::advanced::widget::Operation<f32> for ScrollToChild {
    fn traverse(
        &mut self,
        operate: &mut dyn FnMut(&mut dyn iced::advanced::widget::Operation<f32>),
    ) {
        if self.offset.is_none() {
            operate(self);
        }
    }

    fn scrollable(
        &mut self,
        id: Option<&iced::advanced::widget::Id>,
        viewport: iced::Rectangle,
        content: iced::Rectangle,
        translation: iced::Vector,
        _: &mut dyn iced::advanced::widget::operation::Scrollable,
    ) {
        if id == Some(&self.scroll_id) {
            self.viewport = Some((content.y, translation.y, viewport.height));
        }
    }

    fn container(&mut self, id: Option<&iced::advanced::widget::Id>, bounds: iced::Rectangle) {
        if id == Some(&self.child_id)
            && let Some((top, current, height)) = self.viewport
        {
            let start = (bounds.y - top).max(0.0);
            let end = start + bounds.height;
            self.offset = if !self.keep_visible || start < current {
                Some(start)
            } else if end > current + height {
                Some(end - height)
            } else {
                None
            };
        }
    }

    fn finish(&self) -> iced::advanced::widget::operation::Outcome<f32> {
        use iced::advanced::widget::operation::Outcome;
        self.offset.map_or(Outcome::None, Outcome::Some)
    }
}

fn focus_composer() -> Task<Message> {
    operation::focus(views::composer::COMPOSER_EDITOR_ID)
}

fn unfocus_widgets() -> Task<Message> {
    iced::advanced::widget::operate(iced::advanced::widget::operation::focusable::unfocus::<()>())
        .discard()
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::advanced::text::Renderer as TextRenderer;
    use iced::advanced::text::highlighter::PlainText;
    use iced::advanced::widget::operation::Focusable;
    use iced::advanced::widget::tree::{Tag, Tree};
    use iced::widget::text_input;
    use quack_protocol::{
        ApprovalRequest, CallId, DetectedServer, Event, ModelInfo, ProviderModels, Question,
        ServiceInfo, SessionId, SessionInfo, ToolCallInfo, ToolResultSummary, TurnId, Usage,
    };

    use crate::{TabMessage, WorkspaceSymbol};

    type TextInputState = text_input::State<<iced::Renderer as TextRenderer>::Paragraph>;

    fn find_editor_state(tree: &mut Tree) -> Option<&mut text_editor::State<PlainText>> {
        if tree.tag == Tag::of::<text_editor::State<PlainText>>() {
            return Some(tree.state.downcast_mut::<text_editor::State<PlainText>>());
        }
        for child in &mut tree.children {
            if let Some(found) = find_editor_state(child) {
                return Some(found);
            }
        }
        None
    }

    fn collect_text_inputs<'a>(tree: &'a mut Tree, out: &mut Vec<&'a mut TextInputState>) {
        if tree.tag == Tag::of::<TextInputState>() {
            out.push(tree.state.downcast_mut::<TextInputState>());
        }
        for child in &mut tree.children {
            collect_text_inputs(child, out);
        }
    }

    fn is_editor_focused(tree: &mut Tree) -> bool {
        find_editor_state(tree).is_some_and(|s| s.is_focused())
    }

    fn focus_editor(tree: &mut Tree) {
        find_editor_state(tree)
            .expect("composer TextEditor must exist in tree")
            .focus();
    }

    fn app_with_ready_session() -> QuackApp {
        let (mut app, _) = QuackApp::boot();
        let _ = app.update(Message::Bridge(BridgeEvent::TabOpened {
            tab: 1,
            cwd: "/tmp/demo".into(),
            focus: true,
        }));
        let _ = app.update(Message::Bridge(BridgeEvent::TabMessage(TabMessage {
            tab: 1,
            payload: Payload::Event {
                event: Box::new(Event::SessionConfigured {
                    session: Box::new(SessionInfo {
                        id: SessionId::from("s1"),
                        cwd: "/tmp/demo".into(),
                        model: Some("mock/tiny".into()),
                        profile: "generic".into(),
                        reasoning_effort: None,
                        reasoning_efforts: vec!["low".into(), "high".into()],
                    }),
                }),
            },
        })));
        let _ = app.update(Message::Bridge(BridgeEvent::TabMessage(TabMessage {
            tab: 1,
            payload: Payload::Event {
                event: Box::new(Event::StartupComplete),
            },
        })));
        app
    }

    fn send_event(app: &mut QuackApp, event: Event) {
        let _ = app.update(Message::Bridge(BridgeEvent::TabMessage(TabMessage {
            tab: 1,
            payload: Payload::Event {
                event: Box::new(event),
            },
        })));
    }

    fn assert_focus_survives(label: &str, app: &mut QuackApp, tree: &mut Tree) {
        tree.diff(app.view().as_widget());
        assert!(
            is_editor_focused(tree),
            "composer TextEditor lost focus after: {label}"
        );
    }

    #[test]
    fn skills_command_browses_the_catalog_outside_the_context_rail() {
        use quack_protocol::SkillInfo;

        let mut app = app_with_ready_session();
        app.context_rail_collapsed = true;
        send_event(
            &mut app,
            Event::Skills {
                skills: ["format-code", "write-notes"]
                    .into_iter()
                    .map(|name| SkillInfo {
                        name: name.into(),
                        description: "Project helper".into(),
                        source: String::new(),
                        dir: String::new(),
                    })
                    .collect(),
            },
        );
        send_event(
            &mut app,
            Event::LoadedSkills {
                skills: vec!["format-code".into(), "removed-skill".into()],
            },
        );

        assert!(app.try_handle_slash_command("/skills").is_some());
        assert_eq!(app.active_modal, Some(ModalKind::Skills));
        assert!(app.context_rail_collapsed && !app.context_drawer_open);
        let _ = app.update(Message::PaletteQueryChanged("/compact".into()));
        assert!(app.palette_entries().is_empty());
        let _ = app.update(Message::PaletteQueryChanged("project helper".into()));
        assert_eq!(
            app.palette_entries()
                .into_iter()
                .map(|entry| entry.title)
                .collect::<Vec<_>>(),
            ["/format-code", "/write-notes"]
        );

        let _ = app.handle_key(
            keyboard::Key::Named(keyboard::key::Named::ArrowDown),
            keyboard::Modifiers::empty(),
        );
        let _ = app.update(Message::PaletteSubmit);
        assert_eq!(app.active_modal, None);
        let session = app.active_session().expect("session");
        assert_eq!(session.draft.text(), "/write-notes ");
        assert_eq!(session.loaded_skills, ["format-code", "removed-skill"]);
    }

    #[test]
    fn mcp_usage_is_scoped_to_each_tab_and_restored_after_resume() {
        use quack_protocol::{McpServerInfo, McpServerState};

        let mut app = app_with_ready_session();
        let _ = app.update(Message::Bridge(BridgeEvent::TabOpened {
            tab: 2,
            cwd: "/tmp/other".into(),
            focus: false,
        }));
        let server = |id: &str| McpServerInfo {
            id: id.into(),
            transport: "http".into(),
            target: String::new(),
            description: String::new(),
            state: McpServerState::Ready,
            error: String::new(),
            tools: Vec::new(),
            prompts: Vec::new(),
            resources: Vec::new(),
            deferred: false,
            tool_tokens: 0,
            log: Vec::new(),
        };
        send_event(
            &mut app,
            Event::McpServers {
                servers: vec![server("available"), server("used-server")],
            },
        );
        send_event(
            &mut app,
            Event::McpUsage {
                servers: vec!["removed-server".into(), "used-server".into()],
            },
        );
        let visible = |app: &QuackApp| {
            app.sessions
                .iter()
                .find(|s| s.tab == 1)
                .expect("tab")
                .visible_mcp_servers()
                .map(|(id, used)| (id.to_owned(), used))
                .collect::<Vec<_>>()
        };
        let used = [
            ("removed-server".to_owned(), true),
            ("used-server".to_owned(), true),
        ];
        assert_eq!(visible(&app), used);
        assert!(
            app.sessions
                .iter()
                .find(|s| s.tab == 2)
                .expect("other tab")
                .used_mcp_servers
                .is_empty()
        );
        let _ = app.update(Message::ToggleMcpDrawer);
        assert_eq!(
            visible(&app),
            [
                used[0].clone(),
                used[1].clone(),
                ("available".into(), false)
            ]
        );

        let session = |id: &str| {
            Box::new(SessionInfo {
                id: SessionId::from(id),
                cwd: "/tmp/demo".into(),
                model: Some("mock/tiny".into()),
                profile: "generic".into(),
                reasoning_effort: None,
                reasoning_efforts: Vec::new(),
            })
        };
        send_event(
            &mut app,
            Event::SessionConfigured {
                session: session("new"),
            },
        );
        assert!(visible(&app).is_empty());
        let _ = app.update(Message::ToggleMcpDrawer);
        assert_eq!(
            visible(&app),
            [("available".into(), false), ("used-server".into(), false)]
        );
        send_event(
            &mut app,
            Event::SessionResumed {
                session: session("s1"),
                items: Box::new([]),
            },
        );
        send_event(
            &mut app,
            Event::McpUsage {
                servers: vec!["removed-server".into(), "used-server".into()],
            },
        );
        assert_eq!(visible(&app), used);
    }

    #[test]
    fn composer_keeps_focus_across_responses_banners_and_layout_changes() {
        let mut app = app_with_ready_session();
        let mut tree = Tree::new(app.view().as_widget());
        focus_editor(&mut tree);
        assert!(is_editor_focused(&mut tree));

        // 1. Typing while a full streaming response arrives (empty transcript -> populated).
        let _ = app.update(Message::DraftAction(text_editor::Action::Edit(
            text_editor::Edit::Insert('h'),
        )));
        assert_focus_survives("typing plain char", &mut app, &mut tree);

        let stream_events: Vec<(&str, Event)> = vec![
            ("TurnStarted", Event::TurnStarted { turn: TurnId(1) }),
            (
                "TurnQueued",
                Event::TurnQueued {
                    waiting_for: "lock".into(),
                },
            ),
            (
                "ReasoningDelta1",
                Event::ReasoningDelta {
                    text: "think".into(),
                },
            ),
            (
                "ReasoningDelta2",
                Event::ReasoningDelta {
                    text: " more".into(),
                },
            ),
            (
                "AssistantDelta1",
                Event::AssistantDelta {
                    text: "Hello ".into(),
                },
            ),
            (
                "AssistantDelta2",
                Event::AssistantDelta {
                    text: "```rust\nfn main() {}\n```".into(),
                },
            ),
            (
                "AssistantRewrite",
                Event::AssistantRewrite {
                    text: "Hello world!".into(),
                },
            ),
            (
                "ToolCallBegin",
                Event::ToolCallBegin {
                    call: ToolCallInfo {
                        call_id: CallId::from("c1"),
                        name: "edit".into(),
                        summary: "edit foo.rs".into(),
                    },
                },
            ),
            (
                "ToolCallOutputDelta",
                Event::ToolCallOutputDelta {
                    call_id: CallId::from("c1"),
                    chunk: "ok".into(),
                },
            ),
            (
                "ToolCallEnd",
                Event::ToolCallEnd {
                    call_id: CallId::from("c1"),
                    result: ToolResultSummary {
                        ok: true,
                        summary: "edited".into(),
                        detail: Some("--- a/x.rs\n+++ b/x.rs\n@@ -1 +1 @@\n-a\n+b\n".into()),
                    },
                },
            ),
            (
                "ContextUpdate",
                Event::ContextUpdate {
                    used: 500,
                    budget: 1000,
                    window: Some(2000),
                    cache_hit_percent: Some(50),
                    threshold: Some(800),
                    cache_hit_tokens: None,
                },
            ),
            (
                "Speed",
                Event::Speed {
                    ttft_ms: 120,
                    tokens_per_sec: Some(42.0),
                },
            ),
            (
                "SessionTitle",
                Event::SessionTitle {
                    title: Some("Demo".into()),
                },
            ),
            (
                "Plan",
                Event::Plan {
                    checklist: "[~] Step 1\n[ ] Step 2".into(),
                },
            ),
            (
                "Diagnostics",
                Event::Diagnostics {
                    errors: 1,
                    warnings: 2,
                },
            ),
            (
                "Notice",
                Event::Notice {
                    message: "note".into(),
                },
            ),
            (
                "Warning",
                Event::Warning {
                    message: "warn".into(),
                },
            ),
            (
                "TurnComplete",
                Event::TurnComplete {
                    turn: TurnId(1),
                    usage: Usage {
                        prompt_tokens: 100,
                        completion_tokens: 20,
                        cached_prompt_tokens: Some(50),
                        ..Usage::default()
                    },
                    diff_summary: None,
                },
            ),
            (
                "Stats",
                Event::Stats {
                    report: Box::new(quack_protocol::StatsReport::default()),
                },
            ),
            (
                "SessionList",
                Event::SessionList {
                    sessions: Vec::new(),
                },
            ),
            (
                "ModelCatalog",
                Event::ModelCatalog {
                    providers: Vec::new(),
                    current: Some("mock/tiny".into()),
                },
            ),
        ];

        for (label, ev) in stream_events {
            send_event(&mut app, ev);
            assert_focus_survives(label, &mut app, &mut tree);
        }

        // 2. Plan mode turn completing shows the plan-ready banner, then AcceptPlan hides it.
        app.active_session_mut().expect("session").work_mode = WorkMode::Plan;
        send_event(&mut app, Event::TurnStarted { turn: TurnId(2) });
        assert_focus_survives("plan TurnStarted", &mut app, &mut tree);
        send_event(&mut app, Event::PlanSubmitted { turn: TurnId(2) });
        send_event(
            &mut app,
            Event::TurnComplete {
                turn: TurnId(2),
                usage: Usage::default(),
                diff_summary: None,
            },
        );
        assert_focus_survives("plan TurnComplete banner appears", &mut app, &mut tree);
        let _ = app.update(Message::AcceptPlan(false));
        assert_focus_survives("plan banner disappears", &mut app, &mut tree);

        // 3. Slash command suggestions appearing and disappearing as user types.
        app.active_session_mut()
            .expect("session")
            .set_draft_text("");
        let _ = app.update(Message::DraftAction(text_editor::Action::Edit(
            text_editor::Edit::Insert('/'),
        )));
        assert_focus_survives("slash suggestion bar appears", &mut app, &mut tree);
        let _ = app.update(Message::DraftAction(text_editor::Action::Edit(
            text_editor::Edit::Insert(' '),
        )));
        assert_focus_survives("slash suggestion bar disappears", &mut app, &mut tree);

        // 4. Async `@file` and `@file#symbol` suggestion arrivals while typing.
        app.active_session_mut()
            .expect("session")
            .set_draft_text("check @src/main.rs");
        assert_focus_survives("typing @file before FilesListed", &mut app, &mut tree);
        let _ = app.update(Message::Bridge(BridgeEvent::FilesListed {
            tab: 1,
            files: vec!["src/main.rs".into()],
        }));
        assert_focus_survives(
            "FilesListed arrives while typing @file",
            &mut app,
            &mut tree,
        );
        app.active_session_mut()
            .expect("session")
            .set_draft_text("check @src/main.rs#ma");
        let _ = app.update(Message::Bridge(BridgeEvent::SymbolsListed {
            tab: 1,
            path: "src/main.rs".into(),
            symbols: vec![WorkspaceSymbol {
                name: "main".into(),
                kind: "fn".into(),
                start: 1,
                end: 10,
                signature: "fn main()".into(),
            }],
        }));
        assert_focus_survives(
            "SymbolsListed arrives while typing @file#symbol",
            &mut app,
            &mut tree,
        );
        let _ = app.update(Message::DraftAction(text_editor::Action::Edit(
            text_editor::Edit::Insert(' '),
        )));
        assert_focus_survives("@mention suggestion bar disappears", &mut app, &mut tree);

        // 5. Action error banner, thinking picker, and attachment chips appearing/disappearing.
        let _ = app.update(Message::Bridge(BridgeEvent::OpError {
            tab: 1,
            message: "temporary failure".into(),
        }));
        assert_focus_survives("OpError banner appears", &mut app, &mut tree);
        let _ = app.update(Message::DismissActionError);
        assert_focus_survives("OpError banner dismissed", &mut app, &mut tree);

        let _ = app.update(Message::ToggleApprovalsPicker);
        assert_focus_survives("approvals picker opens", &mut app, &mut tree);
        let _ = app.update(Message::ToggleThinkingPicker);
        assert!(!app.forms.approvals_picker_open);
        assert_focus_survives("thinking picker opens", &mut app, &mut tree);
        let _ = app.update(Message::ToggleThinkingPicker);
        assert_focus_survives("thinking picker closes", &mut app, &mut tree);

        let _ = app.update(Message::AttachmentPicked(Ok(Some(PathBuf::from(
            "/tmp/demo/a.rs",
        )))));
        assert_focus_survives("attachment chip appears", &mut app, &mut tree);
        let _ = app.update(Message::RemoveAttachedFile(0));
        assert_focus_survives("attachment chip removed", &mut app, &mut tree);

        // 6. Context rail toggles and window resizes across 1180px and 960px breakpoints.
        let _ = app.update(Message::ToggleContextRail);
        assert_focus_survives("context rail collapsed", &mut app, &mut tree);
        let _ = app.update(Message::ToggleContextRail);
        assert_focus_survives("context rail expanded", &mut app, &mut tree);

        let _ = app.update(Message::WindowResized(iced::Size::new(1100.0, 800.0)));
        assert_focus_survives("resized below 1180px", &mut app, &mut tree);
        let _ = app.update(Message::WindowResized(iced::Size::new(900.0, 800.0)));
        assert_focus_survives("resized below 960px", &mut app, &mut tree);
        let _ = app.update(Message::WindowResized(iced::Size::new(1480.0, 900.0)));
        assert_focus_survives("resized back to 1480px", &mut app, &mut tree);

        // 7. Toast overlay shown and expired.
        let _ = app.update(Message::CycleTheme);
        assert_focus_survives("toast shown", &mut app, &mut tree);
        let _ = app.update(Message::Tick(Instant::now() + Duration::from_secs(5)));
        assert_focus_survives("toast expired", &mut app, &mut tree);
    }

    #[test]
    fn composer_focus_eligibility_respects_overlays_and_gates() {
        let mut app = app_with_ready_session();
        assert!(app.composer_accepts_focus());

        // Busy streaming still allows typing in the composer.
        send_event(&mut app, Event::TurnStarted { turn: TurnId(1) });
        assert!(app.composer_accepts_focus());

        // Decision plates block composer focus.
        send_event(
            &mut app,
            Event::ApprovalRequest {
                call_id: CallId::from("c1"),
                request: ApprovalRequest::Tool {
                    name: "shell".into(),
                    arguments: "ls".into(),
                },
                always: vec![],
            },
        );
        assert!(!app.composer_accepts_focus());
        let _ = app.update(Message::ApproveOnce);
        assert!(app.composer_accepts_focus());

        send_event(
            &mut app,
            Event::Questions {
                call_id: CallId::from("q1"),
                questions: vec![Question {
                    header: "Confirm".into(),
                    question: "Proceed?".into(),
                    options: vec![],
                    recommended: None,
                }],
            },
        );
        assert!(!app.composer_accepts_focus());
        let _ = app.update(Message::SubmitQuestions(false));
        assert!(app.composer_accepts_focus());

        // Modals, inline rename, setup panel, and narrow drawers block composer focus.
        let _ = app.update(Message::OpenModal(ModalKind::Palette));
        assert!(!app.composer_accepts_focus());
        let _ = app.update(Message::CloseModal);
        assert!(app.composer_accepts_focus());

        let _ = app.update(Message::StartRename);
        assert!(!app.composer_accepts_focus());
        let _ = app.update(Message::CancelRename);
        assert!(app.composer_accepts_focus());

        let _ = app.update(Message::ToggleSetup(true));
        assert!(!app.composer_accepts_focus());
        let _ = app.update(Message::ToggleSetup(false));
        assert!(app.composer_accepts_focus());
    }

    #[test]
    fn draft_helpers_move_cursor_to_end() {
        let mut app = app_with_ready_session();
        {
            let s = app.active_session_mut().expect("session");
            s.input_history = vec!["first line\nsecond line".into()];
            s.set_draft_text("check @src");
        }

        let _ = app.update(Message::InsertMention("src/app.rs".into()));
        let s = app.active_session().expect("session");
        assert_eq!(s.draft.text(), "check @src/app.rs ");
        assert_eq!(s.draft.cursor().position.column, "check @src/app.rs ".len());

        let _ = app.update(Message::InsertSlash("/compact".into()));
        let s = app.active_session().expect("session");
        assert_eq!(s.draft.text(), "/compact ");
        assert_eq!(s.draft.cursor().position.column, "/compact ".len());

        let _ = app.update(Message::HistoryStep(true));
        let s = app.active_session().expect("session");
        assert_eq!(s.draft.text(), "first line\nsecond line");
        assert_eq!(s.draft.cursor().position.line, 1);
        assert_eq!(s.draft.cursor().position.column, "second line".len());
    }

    #[test]
    fn secondary_text_inputs_keep_focus_across_dynamic_updates() {
        // 1. Header rename input survives compact_left resize and incoming title/diagnostic events.
        let mut app = app_with_ready_session();
        let _ = app.update(Message::StartRename);
        let mut tree = Tree::new(app.view().as_widget());
        {
            let mut inputs = Vec::new();
            collect_text_inputs(&mut tree, &mut inputs);
            assert_eq!(inputs.len(), 1);
            inputs[0].focus();
        }
        let _ = app.update(Message::WindowResized(iced::Size::new(900.0, 800.0)));
        send_event(
            &mut app,
            Event::Diagnostics {
                errors: 2,
                warnings: 1,
            },
        );
        tree.diff(app.view().as_widget());
        {
            let mut inputs = Vec::new();
            collect_text_inputs(&mut tree, &mut inputs);
            assert!(
                inputs.first().is_some_and(|s| s.is_focused()),
                "header rename text_input lost focus on resize"
            );
        }

        // 2. Approval plate feedback input survives toggling "Always allow…".
        let mut app = app_with_ready_session();
        send_event(
            &mut app,
            Event::ApprovalRequest {
                call_id: CallId::from("c1"),
                request: ApprovalRequest::Tool {
                    name: "shell".into(),
                    arguments: "cargo test".into(),
                },
                always: vec!["shell:cargo test".into()],
            },
        );
        let _ = app.update(Message::ToggleApprovalFeedback);
        let mut tree = Tree::new(app.view().as_widget());
        {
            let mut inputs = Vec::new();
            collect_text_inputs(&mut tree, &mut inputs);
            assert_eq!(inputs.len(), 1);
            inputs[0].focus();
        }
        let _ = app.update(Message::ToggleApprovalSave);
        tree.diff(app.view().as_widget());
        {
            let mut inputs = Vec::new();
            collect_text_inputs(&mut tree, &mut inputs);
            assert!(
                inputs.first().is_some_and(|s| s.is_focused()),
                "approval feedback text_input lost focus when toggling Always allow"
            );
        }

        // 3. Setup panel custom URL input survives ModelCatalog, Services, ServersDetected, and SignInResult.
        let mut app = app_with_ready_session();
        let _ = app.update(Message::ToggleSetup(true));
        let mut tree = Tree::new(app.view().as_widget());
        {
            let mut inputs = Vec::new();
            collect_text_inputs(&mut tree, &mut inputs);
            assert_eq!(inputs.len(), 2, "custom url + custom key inputs");
            inputs[0].focus();
        }
        send_event(
            &mut app,
            Event::ModelCatalog {
                providers: vec![ProviderModels {
                    id: "local".into(),
                    available: true,
                    note: String::new(),
                    models: vec![ModelInfo {
                        id: "llama".into(),
                        alias: None,
                        context_window: None,
                        price: None,
                        reasoning_efforts: vec![],
                    }],
                    bundled: false,
                    key: None,
                }],
                current: Some("local/llama".into()),
            },
        );
        send_event(
            &mut app,
            Event::ServersDetected {
                servers: vec![DetectedServer {
                    id: "ollama".into(),
                    name: "Ollama".into(),
                    base_url: "http://127.0.0.1:11434/v1".into(),
                    api: Some("openai-chat".into()),
                    configured: None,
                    models: vec![],
                    note: String::new(),
                }],
            },
        );
        send_event(
            &mut app,
            Event::Services {
                services: vec![ServiceInfo {
                    id: "svc".into(),
                    name: "Hosted".into(),
                    group: "hosted".into(),
                    base_url: "https://example.test/v1".into(),
                    env: Some("SVC_KEY".into()),
                    ready: false,
                    subscription: false,
                    key: None,
                }],
            },
        );
        tree.diff(app.view().as_widget());
        {
            let mut inputs = Vec::new();
            collect_text_inputs(&mut tree, &mut inputs);
            // Index 0 is the newly added service API key input; index 1 is custom_url!
            assert_eq!(inputs.len(), 3);
            assert!(
                inputs[1].is_focused(),
                "setup custom_url text_input lost focus when catalog/services arrived"
            );
            // Now focus the service API key input (index 0) and verify SignInResult error preserves it.
            inputs[0].focus();
        }
        send_event(
            &mut app,
            Event::SignInResult {
                id: "svc".into(),
                error: Some("cancelled".into()),
            },
        );
        tree.diff(app.view().as_widget());
        {
            let mut inputs = Vec::new();
            collect_text_inputs(&mut tree, &mut inputs);
            assert!(
                inputs[0].is_focused(),
                "setup service API key text_input lost focus when sign_in_error appeared"
            );
        }
    }

    #[test]
    fn approvals_picker_and_yolo_toggle_preserve_focus_and_restore_previous_policy() {
        let mut app = app_with_ready_session();
        send_event(
            &mut app,
            Event::ModeChanged {
                work_mode: WorkMode::Edit,
                approvals: ApprovalPolicy::Allow,
            },
        );
        let mut tree = Tree::new(app.view().as_widget());
        focus_editor(&mut tree);

        // Open Approvals picker, pick YOLO -> closes picker, records Allow, keeps focus.
        let _ = app.update(Message::ToggleApprovalsPicker);
        assert!(app.forms.approvals_picker_open);
        assert_focus_survives("approvals picker opened", &mut app, &mut tree);

        let _ = app.update(Message::SetApprovalPolicy(ApprovalPolicy::Yolo));
        assert!(!app.forms.approvals_picker_open);
        assert_eq!(
            app.active_session().expect("session").pre_yolo_approvals,
            Some(ApprovalPolicy::Allow)
        );
        send_event(
            &mut app,
            Event::ModeChanged {
                work_mode: WorkMode::Edit,
                approvals: ApprovalPolicy::Yolo,
            },
        );
        assert_focus_survives("switched to YOLO", &mut app, &mut tree);

        // Toggling YOLO off restores the pre-YOLO policy and clears saved state.
        let _ = app.update(Message::ToggleYolo(None));
        assert_eq!(
            app.active_session().expect("session").pre_yolo_approvals,
            None
        );

        // Escape dismisses an open Approvals picker without losing focus.
        let _ = app.update(Message::ToggleApprovalsPicker);
        assert!(app.forms.approvals_picker_open);
        let _ = app.update(Message::KeyPressed(
            keyboard::Key::Named(keyboard::key::Named::Escape),
            keyboard::Modifiers::empty(),
        ));
        assert!(!app.forms.approvals_picker_open);
        assert_focus_survives("Escape dismissed approvals picker", &mut app, &mut tree);
    }

    #[test]
    fn unavailable_file_dialog_surfaces_guidance_on_welcome_and_active_tabs() {
        let (mut welcome_app, _) = QuackApp::boot();
        let _ = welcome_app.update(Message::FolderPicked(Err(
            "No system file dialog is available · install zenity or xdg-desktop-portal-gtk"
                .to_owned(),
        )));
        let err = welcome_app
            .open_error
            .as_deref()
            .expect("welcome error banner");
        assert!(err.contains("zenity"), "{err}");
        assert!(err.contains("enter a folder path above"), "{err}");

        let mut active_app = app_with_ready_session();
        let _ = active_app.update(Message::FolderPicked(Err(
            "No system file dialog is available · install zenity".to_owned(),
        )));
        assert!(
            active_app
                .toast
                .as_ref()
                .is_some_and(|(msg, _)| msg.contains("zenity")),
            "{:?}",
            active_app.toast
        );

        active_app.toast = None;
        let _ = active_app.update(Message::AttachmentPicked(Err(
            "No system file dialog is available · install zenity".to_owned(),
        )));
        assert!(
            active_app
                .toast
                .as_ref()
                .is_some_and(|(msg, _)| msg.contains("zenity")),
            "{:?}",
            active_app.toast
        );
    }
}
