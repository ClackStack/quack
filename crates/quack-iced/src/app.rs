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
use quack_gui::{OpenError, RecentFolder, SavedTab, TabId};
use quack_protocol::{
    Answer, ApprovalDecision, ApprovalPolicy, ExportFormat, InputItem, ModelId, Op, ProviderId,
    SecretText, TurnOverrides, WorkMode, WriteScope,
};

use crate::assets::fonts;
use crate::bridge::{self, BridgeEvent, BridgeHandle};
use crate::domain::{
    extract_last_code_block, format_toml_string_array, parse_memory_note_body, project_name,
    summarize_jobs,
};
use crate::messages::{
    MemoryEditorTab, MemoryField, Message, ModalKind, PaletteAction, RailTab, UiForms,
};
use crate::session::{SessionState, TranscriptItem};
use crate::theme::{self, ThemePreference, Tokens};
use crate::views;
use crate::widgets::markdown::{CodeHighlights, HighlightJob, highlight_to_lines};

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
    collapsed_projects: HashSet<TabId>,
    closing_tabs: HashSet<TabId>,
    window_width: f32,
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
        let app = Self {
            bridge: None,
            sessions: Vec::new(),
            active_tab: None,
            recent: Vec::new(),
            highlights: CodeHighlights::new(),
            rail_tab: RailTab::Projects,
            collapsed_projects: HashSet::new(),
            closing_tabs: HashSet::new(),
            window_width: 1480.0,
            left_drawer_open: false,
            context_rail_collapsed: false,
            context_drawer_open: false,
            theme_pref: ThemePreference::System,
            system_dark: false,
            ui_scale: 1.0,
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
        (app, init_theme)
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
        let resize_sub = window::resize_events().map(|(_id, size)| Message::WindowResized(size));
        let close_sub = window::close_requests().map(Message::WindowCloseRequested);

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
        let tick_sub = if ((self.sessions.is_empty() || any_paddling) && !reduced_motion)
            || self.toast.is_some()
        {
            time::every(Duration::from_millis(60)).map(Message::Tick)
        } else if any_busy {
            time::every(Duration::from_millis(500)).map(Message::Tick)
        } else {
            Subscription::none()
        };

        Subscription::batch([
            bridge_sub, theme_sub, resize_sub, close_sub, keys_sub, tick_sub,
        ])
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
                if had_drawer && !self.left_drawer_open && !self.context_drawer_open {
                    self.focus_composer_if_ready()
                } else {
                    Task::none()
                }
            }

            Message::WindowCloseRequested(id) => {
                if self.closing_window.is_some() {
                    return Task::none();
                }
                self.closing_window = Some(id);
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
                if self.sessions.is_empty() {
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
                self.show_toast(format!("Theme: {}", self.theme_pref.label()));
                Task::none()
            }

            Message::SetTheme(pref) => {
                self.theme_pref = pref;
                Task::none()
            }

            Message::AdjustUiScale(delta) => {
                let next = ((self.ui_scale + delta) * 20.0).round() / 20.0;
                self.ui_scale = next.clamp(0.85, 1.30);
                self.show_toast(format!(
                    "Text scale: {}%",
                    (self.ui_scale * 100.0).round() as u32
                ));
                Task::none()
            }

            Message::ResetUiScale => {
                self.ui_scale = 1.0;
                self.show_toast("Text scale: 100%".to_owned());
                Task::none()
            }

            Message::PickFolder => {
                if self.opening {
                    return Task::none();
                }
                Task::perform(
                    async {
                        rfd::AsyncFileDialog::new()
                            .set_title("Open project folder")
                            .pick_folder()
                            .await
                            .map(|h| h.path().to_path_buf())
                    },
                    Message::FolderPicked,
                )
            }

            Message::FolderPicked(Some(path)) => self.open_workspace(path, Resume::Latest, true),
            Message::FolderPicked(None) => Task::none(),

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
                    self.active_tab = Some(tab);
                    self.active_modal = None;
                    self.forms.renaming_title = false;
                    self.forms.approvals_picker_open = false;
                    self.forms.thinking_picker_open = false;
                    self.left_drawer_open = false;
                    self.persist_open_tabs();
                }
                Task::batch([snap_transcript_end(), self.focus_composer_if_ready()])
            }

            Message::CloseTab(tab) => {
                self.closing_tabs.insert(tab);
                self.collapsed_projects.remove(&tab);
                if let Some(handle) = &self.bridge {
                    handle.close_tab(tab);
                }
                self.sessions.retain(|s| s.tab != tab);
                if self.active_tab == Some(tab) {
                    self.active_tab = self.sessions.first().map(|s| s.tab);
                    self.active_modal = None;
                }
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
                if self.window_width <= 1080.0 {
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
                self.send_active_op(Op::ForkSession);
                self.send_active_op(Op::ListSessions);
                self.focus_composer_if_ready()
            }
            Message::ForkWorktree => {
                self.send_active_op(Op::ForkWorktree { name: None });
                Task::none()
            }
            Message::TryAnotherModel => {
                self.send_active_op(Op::ForkSession);
                self.send_active_op(Op::ListSessions);
                self.show_toast("Forked job — choose another model".to_owned());
                self.open_modal(ModalKind::Models)
            }
            Message::RefreshSessions => {
                self.send_active_op(Op::ListSessions);
                Task::none()
            }
            Message::ExportSession(format) => {
                self.send_active_op(Op::Export { format, path: None });
                Task::none()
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

            // Composer & turns
            Message::DraftAction(action) => {
                if let Some(s) = self.active_session_mut() {
                    let is_edit = action.is_edit();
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

            Message::InterruptTurn => {
                self.send_active_op(Op::Interrupt);
                self.focus_composer_if_ready()
            }

            Message::InterruptTab(tab) => {
                self.send_tab_op(tab, Op::Interrupt);
                Task::none()
            }

            Message::HistoryStep(up) => {
                if let Some(s) = self.active_session_mut() {
                    s.step_history(up);
                }
                self.focus_composer_if_ready()
            }

            Message::PickAttachment => Task::perform(
                async {
                    rfd::AsyncFileDialog::new()
                        .set_title("Attach file or image")
                        .pick_file()
                        .await
                        .map(|h| h.path().to_path_buf())
                },
                Message::AttachmentPicked,
            ),

            Message::AttachmentPicked(Some(path)) => {
                if let Some(s) = self.active_session_mut() {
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
                self.focus_composer_if_ready()
            }
            Message::AttachmentPicked(None) => self.focus_composer_if_ready(),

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
                if let Some(s) = self.active_session_mut() {
                    s.set_draft_text(&format!("{cmd} "));
                }
                self.focus_composer_if_ready()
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
                self.send_active_op(Op::Undo {
                    checkpoint: None,
                    force: false,
                });
                Task::none()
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
                self.send_active_op(Op::TrustProject { decision });
                Task::none()
            }

            // Setup / Providers
            Message::ToggleSetup(open) => {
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
            Message::ToggleSkillsDrawer => {
                if let Some(s) = self.active_session_mut() {
                    s.skills_drawer_open = !s.skills_drawer_open;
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
                self.active_modal = None;
                self.forms.stats_spark_hover = None;
                self.forms.memory_confirm_delete = false;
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
                Task::none()
            }
            Message::RunPaletteAction(action) => {
                self.active_modal = None;
                self.forms.palette_query.clear();
                let task = self.execute_palette_action(action);
                Task::batch([task, self.focus_composer_if_ready()])
            }
            Message::SetEgressTab(tab) => {
                self.forms.egress_tab = tab;
                if tab == crate::messages::EgressTab::Ledger {
                    self.send_active_op(Op::ListEgress);
                }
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
                    scope: WriteScope::User,
                });
                self.send_active_op(Op::ReloadConfig);
                Task::none()
            }
            Message::SetSecretGuard(mode) => {
                self.send_active_op(Op::SaveSetting {
                    key: "network.secret_guard".to_owned(),
                    value: format!("\"{mode}\""),
                    scope: WriteScope::User,
                });
                self.send_active_op(Op::ReloadConfig);
                Task::none()
            }
            Message::ToggleSecretGuardLocal(next) => {
                self.send_active_op(Op::SaveSetting {
                    key: "network.secret_guard_local".to_owned(),
                    value: next.to_string(),
                    scope: WriteScope::User,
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
                        scope: WriteScope::User,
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
                Task::none()
            }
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
            Message::SettingsToggleBool { key, next } => {
                let scope = self.forms.settings_scope();
                self.send_active_op(Op::SaveSetting {
                    key,
                    value: next.to_string(),
                    scope,
                });
                Task::none()
            }
            Message::SettingsDraftChanged(key, val) => {
                self.forms.settings_drafts.insert(key, val);
                Task::none()
            }
            Message::SettingsSaveRow(key) => {
                if let Some(val) = self.forms.settings_drafts.get(&key).cloned() {
                    let scope = self.forms.settings_scope();
                    self.send_active_op(Op::SaveSetting {
                        key,
                        value: val,
                        scope,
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
                self.send_active_op(Op::McpLogin { id: Some(id) });
                Task::none()
            }
            Message::McpLogout(id) => {
                self.send_active_op(Op::McpLogout { id });
                Task::none()
            }
            Message::CancelMcpLogin => {
                self.send_active_op(Op::McpLogin { id: None });
                Task::none()
            }
            Message::ToggleMcpLog(id) => {
                if !self.forms.expanded_mcp_logs.remove(&id) {
                    self.forms.expanded_mcp_logs.insert(id);
                }
                Task::none()
            }
            Message::ToggleAddMcpForm => {
                self.forms.show_add_mcp = !self.forms.show_add_mcp;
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
            Message::McpFormUrl(v) => {
                self.forms.mcp_url = v;
                Task::none()
            }
            Message::SaveCustomMcp => {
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
                let args: Vec<String> = if is_http {
                    Vec::new()
                } else {
                    self.forms
                        .mcp_args
                        .split_whitespace()
                        .map(str::to_owned)
                        .collect()
                };
                if !id.is_empty() && (!url.is_empty() || !command.is_empty()) {
                    let scope = self.forms.settings_scope();
                    self.send_active_op(Op::SaveMcpServer {
                        id,
                        scope,
                        description: self.forms.mcp_desc.trim().to_owned(),
                        command,
                        args,
                        cwd: String::new(),
                        url,
                        sandbox: None,
                        env: BTreeMap::new(),
                        headers: BTreeMap::new(),
                    });
                    self.forms.show_add_mcp = false;
                    self.forms.mcp_id.clear();
                    self.forms.mcp_desc.clear();
                    self.forms.mcp_cmd.clear();
                    self.forms.mcp_args.clear();
                    self.forms.mcp_url.clear();
                    self.show_toast("Saved MCP server".to_owned());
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
            Message::SelectTaskRun(idx) => {
                self.forms.tasks_selected = Some(idx);
                Task::none()
            }
            Message::SelectProfile(id) => {
                self.send_active_op(Op::SetProfile { id });
                self.send_active_op(Op::ListProfiles);
                Task::none()
            }
            Message::RewindTo {
                back,
                conversation,
                files,
            } => {
                self.active_modal = None;
                self.forms.inline_rewind_item = None;
                self.send_active_op(Op::Rewind {
                    back,
                    conversation,
                    files,
                    force: false,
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
                self.send_active_op(Op::ListLspDiagnostics { server_id: None });
                Task::none()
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
                views::transcript::view(active, &self.forms, &self.highlights, self.now, &theme),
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
                for target in startup.targets {
                    let resume = match target.resume {
                        Some(id) => Resume::Id(id),
                        None => Resume::Latest,
                    };
                    handle.open_folder(PathBuf::from(target.path), resume, target.focus);
                    self.opening = true;
                }
                self.bridge = Some(handle);
                Task::none()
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
                    self.sessions.push(SessionState::new(tab, cwd));
                }
                if focus || self.active_tab.is_none() {
                    self.active_tab = Some(tab);
                }
                self.persist_open_tabs();
                self.refresh_tab_inspectors(tab);
                if self.active_tab == Some(tab) {
                    self.focus_composer_if_ready()
                } else {
                    Task::none()
                }
            }
            BridgeEvent::TabOpenFailed { cwd, error } => {
                self.opening = false;
                match error {
                    OpenError::AlreadyOpen { tab } => {
                        self.active_tab = Some(tab);
                        self.open_error = None;
                        self.focus_composer_if_ready()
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
                    if matches!(msg.payload, quack_gui::Payload::Closed { .. }) {
                        self.closing_tabs.remove(&tab);
                    }
                    return Task::none();
                }
                if !self.sessions.iter().any(|s| s.tab == tab) {
                    if let quack_gui::Payload::Info { info } = &msg.payload {
                        self.sessions.push(SessionState::new(tab, info.cwd.clone()));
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
                    && self.theme_pref == ThemePreference::System
                {
                    let parsed = ThemePreference::from_config(&theme_str);
                    if parsed != ThemePreference::System {
                        self.theme_pref = parsed;
                    }
                }
                if outcome.refresh_inspectors {
                    self.refresh_tab_inspectors(tab);
                    self.persist_open_tabs();
                }
                if let Some(url) = outcome.open_url {
                    let _ = bridge::open_external_url(&url);
                }
                if let Some((path, session_id)) = outcome.open_worktree
                    && let Some(handle) = &self.bridge
                {
                    handle.open_folder(PathBuf::from(path), Resume::Id(session_id), true);
                }
                if outcome.request_attention {
                    tasks.push(window::oldest().and_then(|id| {
                        window::request_user_attention(
                            id,
                            Some(window::UserAttention::Informational),
                        )
                    }));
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
                    tasks.push(self.spawn_highlight_jobs(jobs));
                }
                if is_active {
                    if outcome.scroll_to_end {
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
            BridgeEvent::ShutdownFinished => {
                if let Some(id) = self.closing_window.take() {
                    window::close(id)
                } else {
                    iced::exit()
                }
            }
        }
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
        let focus_task = match &modal {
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
            ModalKind::Palette => {
                self.forms.palette_query.clear();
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
            ModalKind::Diff { .. } | ModalKind::Compat => unfocus_widgets(),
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
        if session.closed || session.starting || session.is_busy() || session.trust.is_some() {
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
        session.push_user_message(trimmed, files, images);

        self.send_active_op(Op::UserTurn {
            items,
            overrides: TurnOverrides::default(),
        });
        Task::batch([snap_transcript_end(), self.focus_composer_if_ready()])
    }

    fn try_handle_slash_command(&mut self, input: &str) -> Option<Task<Message>> {
        let mut parts = input.splitn(2, char::is_whitespace);
        let cmd = parts.next()?.trim().to_ascii_lowercase();
        let arg = parts.next().map(str::trim).unwrap_or("");
        match cmd.as_str() {
            "/models" | "/model" => Some(self.open_modal(ModalKind::Models)),
            "/context" => Some(self.open_modal(ModalKind::Context)),
            "/compact" => {
                let focus = (!arg.is_empty()).then(|| arg.to_owned());
                self.send_active_op(Op::Compact { focus });
                Some(Task::none())
            }
            "/stats" => Some(self.open_modal(ModalKind::Stats)),
            "/egress" => Some(self.open_modal(ModalKind::Egress)),
            "/memory" => Some(self.open_modal(ModalKind::Memory)),
            "/settings" => Some(self.open_modal(ModalKind::Settings)),
            "/doctor" => Some(self.open_modal(ModalKind::Doctor)),
            "/diagnostics" | "/lsp" => Some(self.open_modal(ModalKind::Diagnostics)),
            "/tasks" => Some(self.open_modal(ModalKind::Tasks)),
            "/profiles" => Some(self.open_modal(ModalKind::Profiles)),
            "/instructions" => Some(self.open_modal(ModalKind::Instructions)),
            "/rewind" => Some(self.open_modal(ModalKind::Rewind)),
            "/compat" => Some(self.open_modal(ModalKind::Compat)),
            "/sandbox" => Some(self.update(Message::ToggleSandbox)),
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
                self.send_active_op(Op::SetWorkMode {
                    mode: WorkMode::Plan,
                });
                Some(Task::none())
            }
            "/edit" => {
                self.send_active_op(Op::SetWorkMode {
                    mode: WorkMode::Edit,
                });
                Some(Task::none())
            }
            "/permissions" => {
                let policy = match arg.to_ascii_lowercase().as_str() {
                    "allow" | "full-auto" => ApprovalPolicy::Allow,
                    "yolo" => ApprovalPolicy::Yolo,
                    "auto-edit" => ApprovalPolicy::AutoEdit,
                    "read-only" => ApprovalPolicy::ReadOnly,
                    _ => ApprovalPolicy::Ask,
                };
                Some(self.update(Message::SetApprovalPolicy(policy)))
            }
            "/new" => {
                self.send_active_op(Op::NewSession);
                self.send_active_op(Op::ListSessions);
                Some(Task::none())
            }
            "/fork" => {
                self.send_active_op(Op::ForkSession);
                Some(Task::none())
            }
            "/worktree" => {
                let name = (!arg.is_empty()).then(|| arg.to_owned());
                self.send_active_op(Op::ForkWorktree { name });
                Some(Task::none())
            }
            "/undo" => {
                self.send_active_op(Op::Undo {
                    checkpoint: None,
                    force: false,
                });
                Some(Task::none())
            }
            "/reload" => {
                self.send_active_op(Op::ReloadConfig);
                Some(Task::none())
            }
            "/export" => {
                let format = if arg.eq_ignore_ascii_case("json") {
                    ExportFormat::Json
                } else {
                    ExportFormat::Markdown
                };
                self.send_active_op(Op::Export { format, path: None });
                Some(Task::none())
            }
            "/theme" => {
                self.theme_pref = match arg {
                    "light" | "day" => ThemePreference::Light,
                    "dark" | "night" => ThemePreference::Dark,
                    "auto" | "system" => ThemePreference::System,
                    _ => self.theme_pref.cycle(),
                };
                self.show_toast(format!("Theme: {}", self.theme_pref.label()));
                Some(Task::none())
            }
            "/thinking" => {
                if let Some(s) = self.active_session_mut() {
                    s.show_reasoning = match arg {
                        "hide" | "hidden" => crate::session::ShowReasoningMode::Hidden,
                        "show" | "expanded" => crate::session::ShowReasoningMode::Expanded,
                        "collapsed" => crate::session::ShowReasoningMode::Collapsed,
                        _ => s.show_reasoning.cycle(),
                    };
                }
                Some(Task::none())
            }
            "/help" => Some(self.open_modal(ModalKind::Palette)),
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
        }
    }

    fn handle_key(&mut self, key: keyboard::Key, modifiers: keyboard::Modifiers) -> Task<Message> {
        // Ctrl/Cmd + = / - / 0 adjusts UI text scale (matching Tauri app).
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
                    self.active_modal = None;
                    return self.focus_composer_if_ready();
                } else {
                    return self.open_modal(ModalKind::Palette);
                }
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
        // or double-Escape (`Esc Esc` within 500ms) opens Rewind (TUI/Tauri parity).
        if key == keyboard::Key::Named(keyboard::key::Named::Escape) {
            if self.forms.renaming_title {
                self.forms.renaming_title = false;
                self.last_esc_at = None;
                return self.focus_composer_if_ready();
            }
            if self.active_modal.is_some() {
                self.active_modal = None;
                self.last_esc_at = None;
                return self.focus_composer_if_ready();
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
                self.send_active_op(Op::Interrupt);
                self.last_esc_at = None;
                return self.focus_composer_if_ready();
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
    use quack_gui::{Payload, TabMessage, WorkspaceSymbol};
    use quack_protocol::{
        ApprovalRequest, CallId, DetectedServer, Event, ModelInfo, ProviderModels, Question,
        ServiceInfo, SessionId, SessionInfo, ToolCallInfo, ToolResultSummary, TurnId, Usage,
    };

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

        let _ = app.update(Message::AttachmentPicked(Some(PathBuf::from(
            "/tmp/demo/a.rs",
        ))));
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
}
