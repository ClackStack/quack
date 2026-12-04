//! Centered modal dialogs rendered over a scrim using iced `stack! + opaque`.
//!
//! Covers Models, Context, Egress & Secret Shield, Stats (4 tabs + interactive
//! sparkline), Diff Review (Inline & Side-by-Side), Command Palette (`Ctrl/Cmd+K`),
//! Memory Editor (multi-line + Markdown preview + 2-step delete), Settings
//! (2-column sections, Paths, Bundles, MCP OAuth/logs/custom form, Hooks,
//! Interface zoom/theme), Compat Import, Diagnostics, Tasks (master-detail
//! sub-agent inspector), Doctor, Instructions, Profiles, and Rewind.

use iced::widget::{
    button, center, column, container, mouse_area, opaque, pick_list, row, scrollable, space, text,
    text_editor, text_input, toggler,
};
use iced::{Alignment, Background, Element, Fill, Length, Theme};
use quack_protocol::{
    CheckStatus, CompatKind, ContextZone, DiffHunk as ProtoDiffHunk, DiffLine as ProtoDiffLine,
    DiffLineKind as ProtoDiffLineKind, DiffScope, EgressKind, FileChangeStatus, McpServerState,
    NetFileDiff, NetFileKind, TourRole, TourStatus, TourStep, WriteScope,
};

use crate::AppInfo;
use crate::appinfo::{EgressEndpoint, SettingControl, SettingRowView};
use crate::assets::fonts;
use crate::commands::palette_entries;
use crate::domain::{
    DiffLineKind, SettingsSection, TimeSliceKind, classify_setting_section, compact_tokens,
    compute_spark_details, compute_time_breakdown, format_duration_ms, format_usd,
    split_diff_lines,
};
use crate::hooks_ui::{
    HookSecretMode, HookSetupState, McpBindingKind, field_choices, field_visible, format_key_source,
};
use crate::icons;
use crate::messages::{
    DiagSeverityFilter, DiffViewMode, EgressTab, MemoryEditorTab, MemoryField, MemoryScopeFilter,
    Message, ModalKind, StatsTab, UiForms,
};
use crate::session::SessionState;
use crate::theme::{self, NoticeTone, ThemePreference, Tokens};
use crate::widgets::markdown::CodeHighlights;
use crate::widgets::{
    badge,
    canvas::{context_gauge, meter_bar, usage_sparkline},
    hairline, kbd_chip, kicker, status_dot,
};

pub const MODELS_SEARCH_ID: &str = "quack-models-search";
pub const PALETTE_SEARCH_ID: &str = "quack-palette-search";
pub const PALETTE_RESULTS_ID: &str = "quack-palette-results";
pub const PROVIDER_KEY_ID: &str = "quack-provider-key";
pub const DIFF_SCROLL_ID: &str = "quack-diff";

pub fn diff_hunk_id(index: usize) -> String {
    format!("quack-diff-hunk-{index}")
}

pub fn palette_row_id(index: usize) -> String {
    format!("quack-palette-result-{index}")
}

#[derive(Clone, PartialEq)]
struct HunkChoice {
    index: usize,
    label: String,
}

impl std::fmt::Display for HunkChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} · {}", self.index + 1, self.label)
    }
}

#[allow(clippy::too_many_arguments)]
pub fn view<'a>(
    modal: &'a ModalKind,
    session: &'a SessionState,
    sessions: &'a [SessionState],
    forms: &'a UiForms,
    highlights: &'a CodeHighlights,
    theme_pref: ThemePreference,
    ui_scale: f32,
    theme: &Theme,
) -> Element<'a, Message> {
    let t = Tokens::from_theme(theme);

    let (title, width, body): (&str, f32, Element<'a, Message>) = match modal {
        ModalKind::Models => ("Models & Roles", 760.0, models_body(session, forms, t)),
        ModalKind::Context => ("Context Window", 680.0, context_body(session, t)),
        ModalKind::Egress => (
            "Network Boundary & Secret Shield",
            760.0,
            egress_body(session, forms, t),
        ),
        ModalKind::Stats => (
            "Session Telemetry & Usage",
            760.0,
            stats_body(session, forms, t),
        ),
        ModalKind::Diff { path } => (
            "File Diff Review",
            860.0,
            diff_body(session, path, forms, t),
        ),
        ModalKind::DiffReview => (
            "Review Changes",
            1060.0,
            diff_review_body(session, forms, t),
        ),
        ModalKind::Tour => ("Guided Walkthrough", 1040.0, tour_body(session, forms, t)),
        ModalKind::Palette | ModalKind::Skills => {
            let skills_only = *modal == ModalKind::Skills;
            let title = if skills_only {
                "Skills"
            } else {
                "Command Palette"
            };
            (
                title,
                620.0,
                palette_body(session, sessions, forms, t, skills_only),
            )
        }
        ModalKind::Memory => (
            "Shared Memory Notes",
            820.0,
            memory_body(session, forms, highlights, theme, t),
        ),
        ModalKind::Settings => (
            "Settings",
            880.0,
            settings_body(session, forms, theme_pref, ui_scale, t),
        ),
        ModalKind::Diagnostics => (
            "LSP Diagnostics",
            720.0,
            diagnostics_body(session, forms, t),
        ),
        ModalKind::Tasks => (
            "Sub-Agent Runs",
            820.0,
            tasks_body(session, forms, highlights, theme, t),
        ),
        ModalKind::Doctor => ("Environment Doctor", 680.0, doctor_body(session, t)),
        ModalKind::Instructions => (
            "Loaded Instruction Files",
            700.0,
            instructions_body(session, forms, t),
        ),
        ModalKind::Profiles => ("Model Profiles", 700.0, profiles_body(session, forms, t)),
        ModalKind::Rewind => (
            "Rewind Conversation & Files",
            680.0,
            rewind_body(session, t),
        ),
        ModalKind::Compat => (
            "Compatible Skills & Commands",
            680.0,
            compat_body(session, t),
        ),
        ModalKind::Keys => ("Keyboard Shortcuts", 640.0, keys_body(t)),
        ModalKind::HookSetup => (
            "Configure Hook Connections",
            860.0,
            hook_setup_body(&forms.hook_setup, t),
        ),
        ModalKind::ProviderKey { id } => {
            ("Provider API Key", 500.0, provider_key_body(id, forms, t))
        }
        ModalKind::Trust => ("Workspace Trust", 580.0, trust_body(session, t)),
    };

    let header = row![
        text(title)
            .font(fonts::PROSE_SEMIBOLD)
            .size(21)
            .color(t.ink)
            .width(Fill),
        button(icons::close(15.0, Some(t.ink_2)))
            .padding([5, 7])
            .style(theme::btn_ghost)
            .on_press(Message::CloseModal),
    ]
    .align_y(Alignment::Center);

    let dialog = container(
        column![header, hairline(t.rule_soft), body]
            .spacing(12)
            .width(Fill),
    )
    .padding([16, 20])
    .width(Length::Fixed(width))
    .max_height(
        if matches!(modal, ModalKind::DiffReview | ModalKind::Tour) {
            760
        } else {
            660
        },
    )
    .style(theme::modal_card);

    opaque(
        mouse_area(
            container(center(mouse_area(dialog).on_press(Message::Noop)))
                .width(Fill)
                .height(Fill)
                .padding(24)
                .style(theme::modal_scrim),
        )
        .on_press(Message::CloseModal),
    )
}

fn provider_key_body<'a>(id: &'a str, forms: &'a UiForms, t: Tokens) -> Element<'a, Message> {
    let key = forms
        .service_keys
        .get(id)
        .map(String::as_str)
        .unwrap_or_default();
    let save = Message::SaveServiceKey(id.to_owned());
    column![
        text(id).font(fonts::MONO).size(14).color(t.sky_ink),
        text_input("API key", key)
            .id(PROVIDER_KEY_ID)
            .secure(true)
            .font(fonts::MONO)
            .size(14)
            .padding([6, 10])
            .style(theme::field_input)
            .on_input(move |key| Message::ServiceKeyChanged(id.to_owned(), key))
            .on_submit(save.clone()),
        button(text("Save key").font(fonts::UI_MEDIUM).size(14))
            .padding([5, 10])
            .style(theme::btn_primary)
            .on_press_maybe((!key.trim().is_empty()).then_some(save)),
    ]
    .spacing(8)
    .into()
}

fn trust_body<'a>(session: &'a SessionState, t: Tokens) -> Element<'a, Message> {
    let mut body = column![].spacing(8);
    if let Some(info) = &session.info {
        body = body.push(
            text(&info.paths.project)
                .font(fonts::MONO)
                .size(14)
                .color(t.sky_ink),
        );
        body = body.push(
            text(format!("Project config · {}", info.project_status))
                .font(fonts::UI)
                .size(14)
                .color(t.ink_2),
        );
    }
    body = body.push(
        text("Project files can configure MCP servers, hooks and tool permissions.")
            .font(fonts::UI)
            .size(14)
            .color(t.ink_2),
    );
    let mut decisions = row![].spacing(8);
    for (decision, label) in [
        ("trusted", "Trust project"),
        ("settings-only", "Settings only"),
        ("ignored", "Ignore .quack/"),
    ] {
        decisions = decisions.push(
            button(text(label).font(fonts::UI_MEDIUM).size(14))
                .padding([5, 10])
                .style(theme::btn_default)
                .on_press(Message::TrustProject(decision.to_owned())),
        );
    }
    body.push(decisions).into()
}

// ---------------------------------------------------------------------------
// Models Modal (Role summary + WriteScope + observed tok/s + efforts)
// ---------------------------------------------------------------------------

fn models_body<'a>(
    session: &'a SessionState,
    forms: &'a UiForms,
    t: Tokens,
) -> Element<'a, Message> {
    let q = forms.model_search.trim().to_ascii_lowercase();
    let write_scope = forms.model_scope();

    let default_m = session
        .info
        .as_ref()
        .and_then(|i| i.default_model.as_deref());
    let small_m = session.info.as_ref().and_then(|i| i.small_model.as_deref());
    let planner_m = session
        .info
        .as_ref()
        .and_then(|i| i.planner_model.as_deref());
    let default_locked = session.info.as_ref().is_some_and(|i| i.default_locked);
    let small_locked = session.info.as_ref().is_some_and(|i| i.small_locked);
    let planner_locked = session.info.as_ref().is_some_and(|i| i.planner_locked);

    let roles_strip = container(
        row![
            role_summary_chip(
                "default",
                default_m,
                "model.default",
                default_locked,
                write_scope,
                t,
            ),
            role_summary_chip(
                "small",
                small_m,
                "model.small",
                small_locked,
                write_scope,
                t
            ),
            role_summary_chip(
                "planner",
                planner_m,
                "model.planner",
                planner_locked,
                write_scope,
                t,
            ),
            space::horizontal(),
            text("Save roles to:")
                .font(fonts::UI)
                .size(13)
                .color(t.ink_3),
            button(text("User").font(fonts::UI_MEDIUM).size(12.5))
                .padding([3, 9])
                .style(theme::btn_pill(write_scope == WriteScope::User))
                .on_press(Message::SetModelWriteScope(WriteScope::User)),
            button(text("Project").font(fonts::UI_MEDIUM).size(12.5))
                .padding([3, 9])
                .style(theme::btn_pill(write_scope == WriteScope::Project))
                .on_press(Message::SetModelWriteScope(WriteScope::Project)),
        ]
        .spacing(6)
        .align_y(Alignment::Center)
        .wrap(),
    )
    .padding([7, 10])
    .width(Fill)
    .style(theme::soft_card);

    let mut col = column![
        roles_strip,
        row![
            text_input("Filter providers or models…", &forms.model_search)
                .id(MODELS_SEARCH_ID)
                .font(fonts::UI)
                .size(14.5)
                .padding([7, 10])
                .width(Fill)
                .style(theme::field_input)
                .on_input(Message::ModelSearchChanged),
            button(text("Probe tool calling").font(fonts::UI_MEDIUM).size(13.5))
                .padding([7, 11])
                .style(theme::btn_default)
                .on_press_maybe(session.can_interact().then_some(Message::ProbeToolCalling)),
            button(text("Providers…").font(fonts::UI_MEDIUM).size(13.5))
                .padding([7, 11])
                .style(theme::btn_default)
                .on_press(Message::ToggleSetup(true)),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    ]
    .spacing(10)
    .width(Fill);

    if let Some(probe) = &session.tool_probe {
        let mut pcol = column![
            text(format!(
                "Tool probe for {} · {}",
                probe.model, probe.summary
            ))
            .font(fonts::UI_SEMIBOLD)
            .size(14)
            .color(t.sky_ink),
            text(format!(
                "Configured {} · Recommended {}",
                probe.configured_mode, probe.recommended_mode
            ))
            .font(fonts::MONO)
            .size(13)
            .color(t.ink_2),
        ]
        .spacing(4);
        if let Some(format) = &probe.recommended_text_format {
            pcol = pcol.push(
                text(format!("Recommended text format · {format}"))
                    .font(fonts::MONO)
                    .size(13)
                    .color(t.ink_2),
            );
        }
        for case in &probe.cases {
            pcol = pcol.push(
                text(format!(
                    "{} {} ({}ms) — {}",
                    if case.passed { "✓" } else { "✗" },
                    case.name,
                    case.latency_ms,
                    case.detail
                ))
                .font(fonts::MONO)
                .size(13)
                .color(if case.passed { t.ok } else { t.fail }),
            );
        }
        col = col.push(
            container(pcol)
                .padding([8, 12])
                .width(Fill)
                .style(theme::notice_box(NoticeTone::Sky)),
        );
    }

    let mut list = column![].spacing(10).width(Fill);

    for prov in &session.providers {
        let matching_models: Vec<_> = prov
            .models
            .iter()
            .filter(|m| {
                q.is_empty()
                    || prov.id.to_ascii_lowercase().contains(&q)
                    || m.id.to_ascii_lowercase().contains(&q)
                    || m.alias
                        .as_deref()
                        .is_some_and(|a| a.to_ascii_lowercase().contains(&q))
            })
            .collect();
        if matching_models.is_empty() && !q.is_empty() {
            continue;
        }
        let is_local = session.info.as_ref().is_some_and(|info| {
            info.egress
                .providers
                .iter()
                .any(|e| e.id == prov.id && e.local)
        });

        let mut pcol = column![
            row![
                status_dot(if prov.available { t.ok } else { t.ink_3 }, 7.0),
                text(&prov.id)
                    .font(fonts::PROSE_SEMIBOLD)
                    .size(16)
                    .color(t.ink),
                if is_local {
                    badge("Local / Free", t.ok_soft, t.ok, t.ok, false)
                } else {
                    badge("Hosted", t.bg_soft, t.rule_soft, t.ink_3, false)
                },
                space::horizontal(),
                text(&prov.note).font(fonts::MONO).size(12.5).color(t.ink_3),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        ]
        .spacing(6);

        for m in matching_models {
            let full = format!("{}/{}", prov.id, m.id);
            let is_active = session.current_model.as_deref() == Some(full.as_str());
            let mut tags = row![text(&m.id).font(fonts::MONO_MEDIUM).size(14).color(t.ink)]
                .spacing(6)
                .align_y(Alignment::Center);

            if let Some(win) = m.context_window {
                tags = tags.push(badge(
                    compact_tokens(u64::from(win)),
                    t.bg_soft,
                    t.rule_soft,
                    t.ink_2,
                    true,
                ));
            }
            if let Some(tps) = session.model_speeds.get(&full) {
                tags = tags.push(badge(
                    format!("{tps:.0} tok/s"),
                    t.ok_soft,
                    t.ok,
                    t.ok,
                    true,
                ));
            }
            if is_active {
                tags = tags.push(badge("active", t.duck_soft, t.duck_line, t.duck_ink, false));
            }
            if default_m == Some(full.as_str()) {
                tags = tags.push(badge("default", t.sky_soft, t.sky, t.sky_ink, false));
            }
            if small_m == Some(full.as_str()) {
                tags = tags.push(badge("small", t.bg_soft, t.rule, t.ink_2, false));
            }
            if planner_m == Some(full.as_str()) {
                tags = tags.push(badge("planner", t.bg_soft, t.rule, t.ink_2, false));
            }

            let mut meta_parts = Vec::new();
            if let Some(price) = m.price.as_deref().filter(|s| !s.is_empty()) {
                meta_parts.push(price.to_owned());
            }
            if !m.reasoning_efforts.is_empty() {
                meta_parts.push(format!("thinking: {}", m.reasoning_efforts.join(", ")));
            }
            let meta = meta_parts.join(" · ");

            let pid = prov.id.clone();
            let mid = m.id.clone();
            let full_def = full.clone();
            let full_small = full.clone();
            let full_plan = full.clone();

            let mut info_col = column![tags.wrap()].spacing(2).width(Fill);
            if !meta.is_empty() {
                info_col = info_col.push(text(meta).font(fonts::MONO).size(12).color(t.ink_3));
            }

            let row_box = container(
                row![
                    info_col,
                    row![
                        button(text("Use").font(fonts::UI_SEMIBOLD).size(13))
                            .padding([4, 10])
                            .style(if is_active {
                                theme::btn_default
                            } else {
                                theme::btn_primary
                            })
                            .on_press_maybe(prov.available.then_some(Message::SelectModel {
                                provider: pid,
                                model: mid,
                            })),
                        button(text("Default").font(fonts::UI).size(12.5))
                            .padding([4, 7])
                            .style(theme::btn_ghost)
                            .on_press_maybe((!default_locked).then_some(Message::SaveModelRole {
                                key: "model.default".to_owned(),
                                value: full_def.clone(),
                                scope: write_scope,
                            })),
                        button(text("Small").font(fonts::UI).size(12.5))
                            .padding([4, 7])
                            .style(theme::btn_ghost)
                            .on_press_maybe((!small_locked).then_some(Message::SaveModelRole {
                                key: "model.small".to_owned(),
                                value: full_small,
                                scope: write_scope,
                            })),
                        button(text("Both").font(fonts::UI).size(12.5))
                            .padding([4, 7])
                            .style(theme::btn_ghost)
                            .on_press_maybe((!default_locked && !small_locked).then_some(
                                Message::SaveModelBothRoles {
                                    value: full_def,
                                    scope: write_scope,
                                }
                            )),
                        button(text("Planner").font(fonts::UI).size(12.5))
                            .padding([4, 7])
                            .style(theme::btn_ghost)
                            .on_press_maybe((!planner_locked).then_some(Message::SaveModelRole {
                                key: "model.planner".to_owned(),
                                value: full_plan,
                                scope: write_scope,
                            })),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .padding([7, 10])
            .width(Fill)
            .style(if is_active {
                theme::raised_card
            } else {
                theme::tool_card
            });

            pcol = pcol.push(row_box);
        }

        list = list.push(pcol);
    }

    if session.providers.is_empty() {
        list = list.push(
            text("Loading model catalog…")
                .font(fonts::PROSE_ITALIC)
                .size(15.5)
                .color(t.ink_3),
        );
    }

    col = col.push(
        scrollable(list)
            .height(Length::Fixed(400.0))
            .style(theme::scrollable_paper),
    );
    col.into()
}

fn role_summary_chip<'a>(
    role: &'a str,
    value: Option<&'a str>,
    setting_key: &'static str,
    locked: bool,
    scope: WriteScope,
    t: Tokens,
) -> Element<'a, Message> {
    let display = value
        .map(|v| v.rsplit('/').next().unwrap_or(v))
        .unwrap_or("—");
    let mut r = row![
        text(format!("{role}:"))
            .font(fonts::MONO)
            .size(12)
            .color(t.ink_3),
        text(display)
            .font(fonts::MONO_MEDIUM)
            .size(12.5)
            .color(t.ink),
    ]
    .spacing(4)
    .align_y(Alignment::Center);

    if value.is_some() && !locked {
        r = r.push(
            button(icons::close(10.0, Some(t.ink_3)))
                .padding([1, 3])
                .style(theme::btn_ghost)
                .on_press(Message::ClearModelRole {
                    key: setting_key.to_owned(),
                    scope,
                }),
        );
    }
    container(r).padding([2, 7]).style(theme::tool_card).into()
}

// ---------------------------------------------------------------------------
// Context Modal
// ---------------------------------------------------------------------------

fn context_body<'a>(session: &'a SessionState, t: Tokens) -> Element<'a, Message> {
    let mut col = column![].spacing(12).width(Fill);

    if let Some((fill, threshold, near, used, base)) = session.context_metrics() {
        col = col.push(
            column![
                context_gauge(fill, threshold, near, false, t),
                row![
                    text(format!(
                        "{} / {} tokens ({}%)",
                        compact_tokens(u64::from(used)),
                        compact_tokens(u64::from(base)),
                        (fill * 100.0).round() as u32
                    ))
                    .font(fonts::MONO)
                    .size(13.5)
                    .color(t.ink_2),
                    space::horizontal(),
                    button(text("Prune stale").font(fonts::UI_MEDIUM).size(13.5))
                        .padding([5, 11])
                        .style(theme::btn_default)
                        .on_press_maybe(
                            session
                                .can_interact()
                                .then_some(Message::PruneContext(None))
                        ),
                    button(text("Compact now").font(fonts::UI_SEMIBOLD).size(13.5))
                        .padding([5, 12])
                        .style(theme::btn_primary)
                        .on_press_maybe(session.can_interact().then_some(Message::CompactContext)),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            ]
            .spacing(8),
        );
    }

    let mut list = column![].spacing(8).width(Fill);
    if let Some(report) = &session.context_report {
        list = list.push(
            text(format!(
                "Model: {} · cache strategy: {}",
                report.model, report.strategy
            ))
            .font(fonts::MONO)
            .size(13)
            .color(t.ink_3),
        );

        for (zone, heading) in [
            (ContextZone::CachedPrefix, "CACHED PREFIX (IMMUTABLE)"),
            (ContextZone::SessionContext, "SESSION CONTEXT"),
            (ContextZone::UncachedTail, "UNCACHED TAIL"),
        ] {
            let segs: Vec<_> = report
                .segments
                .iter()
                .filter(|s| s.zone == Some(zone))
                .collect();
            if segs.is_empty() {
                continue;
            }
            list = list.push(kicker(heading, t.sky_ink));
            for seg in segs {
                list = list.push(context_segment_row(seg, t));
            }
        }

        for seg in report.segments.iter().filter(|s| s.zone.is_none()) {
            list = list.push(context_segment_row(seg, t));
        }

        if !report.tail_items.is_empty() {
            list = list.push(space::vertical().height(6));
            list = list.push(kicker("TAIL MESSAGES (TRIM INDIVIDUALLY)", t.ink_3));
            for item in report.tail_items.iter().rev().take(24) {
                let idx = item.index;
                list = list.push(
                    row![
                        badge(&item.role, t.bg_soft, t.rule_soft, t.ink_2, true),
                        text(&item.label)
                            .font(fonts::UI)
                            .size(13.5)
                            .color(t.ink)
                            .width(Fill)
                            .wrapping(text::Wrapping::None),
                        text(compact_tokens(u64::from(item.tokens)))
                            .font(fonts::MONO)
                            .size(13)
                            .color(t.ink_2),
                        if item.prunable && !item.pruned {
                            button(text("Trim").font(fonts::UI_MEDIUM).size(12.5))
                                .padding([3, 8])
                                .style(theme::btn_default)
                                .on_press(Message::PruneContext(Some(vec![idx])))
                                .into()
                        } else if item.pruned {
                            Element::from(
                                text("pruned").font(fonts::MONO).size(12.5).color(t.ink_3),
                            )
                        } else {
                            Element::from(space::horizontal().width(0))
                        },
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                );
            }
        }
    } else {
        list = list.push(
            text("Loading context breakdown…")
                .font(fonts::PROSE_ITALIC)
                .size(15.5)
                .color(t.ink_3),
        );
    }

    col = col.push(
        scrollable(list)
            .height(Length::Fixed(420.0))
            .style(theme::scrollable_paper),
    );
    col.into()
}

fn context_segment_row<'a>(
    seg: &'a quack_protocol::ContextSegment,
    t: Tokens,
) -> Element<'a, Message> {
    container(
        row![
            column![
                text(&seg.name)
                    .font(fonts::UI_SEMIBOLD)
                    .size(14.5)
                    .color(t.ink),
                text(&seg.detail).font(fonts::UI).size(13).color(t.ink_3),
            ]
            .width(Fill),
            text(compact_tokens(u64::from(seg.tokens)))
                .font(fonts::MONO_BOLD)
                .size(14)
                .color(t.ink),
        ]
        .align_y(Alignment::Center),
    )
    .padding([7, 10])
    .width(Fill)
    .style(theme::tool_card)
    .into()
}

// ---------------------------------------------------------------------------
// Egress & Secret Shield Modal
// ---------------------------------------------------------------------------

fn egress_body<'a>(
    session: &'a SessionState,
    forms: &'a UiForms,
    t: Tokens,
) -> Element<'a, Message> {
    let tabs = row![
        button(text("Policy & Shield").font(fonts::UI_SEMIBOLD).size(14))
            .padding([6, 14])
            .style(theme::btn_pill(forms.egress_tab == EgressTab::Policy))
            .on_press(Message::SetEgressTab(EgressTab::Policy)),
        button(
            text(format!("Session Ledger ({})", session.egress_entries.len()))
                .font(fonts::UI_SEMIBOLD)
                .size(14)
        )
        .padding([6, 14])
        .style(theme::btn_pill(forms.egress_tab == EgressTab::Ledger))
        .on_press(Message::SetEgressTab(EgressTab::Ledger)),
        space::horizontal(),
        button(text("Check for updates").font(fonts::UI_MEDIUM).size(13))
            .padding([6, 10])
            .style(theme::btn_default)
            .on_press(Message::CheckUpdates),
    ]
    .spacing(8);

    let body: Element<'a, Message> = match forms.egress_tab {
        EgressTab::Policy => {
            let mut list = column![].spacing(10).width(Fill);
            if let Some(info) = &session.info {
                let eg = &info.egress;
                let sb = &info.sandbox;
                let scope = forms.settings_scope();
                list = list.push(
                    row![
                        text("Save policy to")
                            .font(fonts::UI_MEDIUM)
                            .size(14)
                            .color(t.ink_2),
                        button(text("User").font(fonts::UI).size(13))
                            .padding([4, 9])
                            .style(theme::btn_pill(scope == WriteScope::User))
                            .on_press(Message::SettingsScopeChanged(WriteScope::User)),
                        button(text("Project").font(fonts::UI).size(13))
                            .padding([4, 9])
                            .style(theme::btn_pill(scope == WriteScope::Project))
                            .on_press(Message::SettingsScopeChanged(WriteScope::Project)),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                );

                list = list.push(
                    container(
                        row![
                            column![
                                text("Strict offline mode (network.offline)")
                                    .font(fonts::UI_SEMIBOLD)
                                    .size(14.5)
                                    .color(t.ink),
                                text("Blocks all non-loopback requests at the egress gate.")
                                    .font(fonts::UI)
                                    .size(13.5)
                                    .color(t.ink_3),
                            ]
                            .width(Fill),
                            toggler(eg.offline).on_toggle_maybe(
                                (!eg.offline_locked).then_some(|_| Message::ToggleOffline)
                            ),
                        ]
                        .align_y(Alignment::Center),
                    )
                    .padding([10, 12])
                    .width(Fill)
                    .style(theme::tool_card),
                );

                // Secret Shield controls + scan local toggle + allowlist.
                let mut shield_col = column![
                    text("Pre-egress Secret Shield (network.secret_guard)")
                        .font(fonts::UI_SEMIBOLD)
                        .size(14.5)
                        .color(t.ink),
                    row![
                        for_guard_btn("ask", &eg.secret_guard),
                        for_guard_btn("redact", &eg.secret_guard),
                        for_guard_btn("block", &eg.secret_guard),
                        for_guard_btn("off", &eg.secret_guard),
                    ]
                    .spacing(6),
                    row![
                        column![
                            text("Scan loopback / local traffic (network.secret_guard_local)")
                                .font(fonts::UI_MEDIUM)
                                .size(14)
                                .color(t.ink),
                            text("Also scan prompts sent to localhost model servers.")
                                .font(fonts::UI)
                                .size(13)
                                .color(t.ink_3),
                        ]
                        .width(Fill),
                        toggler(eg.secret_guard_local).on_toggle(Message::ToggleSecretGuardLocal),
                    ]
                    .align_y(Alignment::Center),
                ]
                .spacing(8);

                if !eg.secret_allowlist.is_empty() {
                    shield_col = shield_col.push(hairline(t.rule_soft));
                    shield_col = shield_col.push(kicker("ALLOWLISTED FINGERPRINTS", t.ink_3));
                    for fp in &eg.secret_allowlist {
                        let fp_rm = fp.clone();
                        shield_col = shield_col.push(
                            row![
                                text(fp)
                                    .font(fonts::MONO)
                                    .size(13)
                                    .color(t.ink_2)
                                    .width(Fill),
                                button(text("Revoke").font(fonts::UI_MEDIUM).size(12.5))
                                    .padding([2, 8])
                                    .style(theme::btn_danger)
                                    .on_press(Message::RemoveSecretAllowlist(fp_rm)),
                            ]
                            .spacing(8)
                            .align_y(Alignment::Center),
                        );
                    }
                }

                list = list.push(
                    container(shield_col)
                        .padding([10, 12])
                        .width(Fill)
                        .style(theme::tool_card),
                );

                // Background opt-in checks & transport flags.
                let flags = row![
                    flag_badge("Updates check", eg.updates_check, t),
                    flag_badge("Catalog refresh", eg.catalog_refresh, t),
                    flag_badge("Telemetry", eg.telemetry_enabled, t),
                    flag_badge("HTTP/1.1 only", eg.http1_only, t),
                    flag_badge("Proxy", eg.has_proxy, t),
                ]
                .spacing(6)
                .wrap();
                list = list.push(
                    container(
                        column![kicker("BACKGROUND CHECKS & TRANSPORT", t.ink_3), flags,]
                            .spacing(6),
                    )
                    .padding([10, 12])
                    .width(Fill)
                    .style(theme::tool_card),
                );

                list = list.push(
                    container(
                        column![
                            row![
                                kicker("OS SANDBOX", t.sky_ink),
                                space::horizontal(),
                                button(
                                    text(if session.sandbox_off {
                                        "Enable sandbox"
                                    } else {
                                        "Disable sandbox"
                                    })
                                    .font(fonts::UI)
                                    .size(13)
                                )
                                .padding([4, 9])
                                .style(theme::btn_default)
                                .on_press_maybe(
                                    (!sb.locked && sb.os_supported)
                                        .then_some(Message::ToggleSandbox)
                                ),
                            ]
                            .align_y(Alignment::Center),
                            text(format!("Mode: {} · {}", sb.mode, sb.status_detail))
                                .font(fonts::MONO)
                                .size(13.5)
                                .color(t.ink),
                        ]
                        .spacing(4),
                    )
                    .padding([10, 12])
                    .width(Fill)
                    .style(theme::tool_card),
                );

                list = list.push(kicker("CONFIGURED PROVIDER ENDPOINTS", t.ink_3));
                for ep in &eg.providers {
                    list = list.push(endpoint_row(ep, t));
                }
                if !eg.mcp_remote.is_empty() {
                    list = list.push(kicker("REMOTE MCP ENDPOINTS", t.ink_3));
                    for ep in &eg.mcp_remote {
                        list = list.push(endpoint_row(ep, t));
                    }
                }
                if !eg.egress_allow.is_empty() {
                    list = list.push(kicker("ALLOWED HOSTS", t.ink_3));
                    for host in &eg.egress_allow {
                        list = list.push(text(host).font(fonts::MONO).size(13.5).color(t.ink_2));
                    }
                }
            }
            scrollable(list)
                .height(Length::Fixed(440.0))
                .style(theme::scrollable_paper)
                .into()
        }
        EgressTab::Ledger => {
            let st = session.egress_stats;
            let summary = row![
                stat_tile("Requests", st.total_requests.to_string(), t),
                stat_tile("Local", st.local_requests.to_string(), t),
                stat_tile("Remote", st.remote_requests.to_string(), t),
                stat_tile("Redacted", st.redacted_count.to_string(), t),
                stat_tile("Blocked", st.blocked_count.to_string(), t),
                button(text("Refresh").font(fonts::UI_MEDIUM).size(13))
                    .padding([5, 9])
                    .style(theme::btn_default)
                    .on_press(Message::RefreshEgress),
            ]
            .spacing(8);

            let mut list = column![].spacing(6).width(Fill);
            for entry in session.egress_entries.iter().rev().take(100) {
                let kind_label = match entry.kind {
                    EgressKind::Inference => "inference",
                    EgressKind::Models => "models",
                    EgressKind::McpHttp => "mcp",
                    EgressKind::Auth => "auth",
                    EgressKind::Fetch => "fetch",
                    EgressKind::BlockedRedirect => "blocked redirect",
                    EgressKind::BlockedEgress => "blocked",
                };
                let blocked = entry.blocked_reason.is_some();
                let mut transaction = column![
                    row![
                        badge(
                            kind_label,
                            if blocked { t.fail_soft } else { t.bg_soft },
                            if blocked { t.fail } else { t.rule_soft },
                            if blocked { t.fail } else { t.ink_2 },
                            true,
                        ),
                        text(format!("{}{}", entry.host, entry.path))
                            .font(fonts::MONO)
                            .size(13)
                            .color(t.ink)
                            .width(Fill)
                            .wrapping(text::Wrapping::WordOrGlyph),
                        text(
                            entry
                                .status
                                .map(|s| s.to_string())
                                .unwrap_or_else(|| "—".to_owned())
                        )
                        .font(fonts::MONO)
                        .size(13)
                        .color(t.ink_3),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                    text(format!(
                        "{} · {} · {} B sent · {} B received · {} redactions",
                        quack_store::time::rfc3339(entry.timestamp_ms / 1000),
                        entry.protocol,
                        entry.bytes_sent,
                        entry.bytes_received,
                        entry.redactions,
                    ))
                    .font(fonts::MONO)
                    .size(12)
                    .color(t.ink_3),
                ]
                .spacing(4);
                if let Some(reason) = &entry.blocked_reason {
                    transaction =
                        transaction.push(text(reason).font(fonts::UI).size(13).color(t.fail));
                }
                list = list.push(
                    container(transaction)
                        .padding([6, 10])
                        .width(Fill)
                        .style(theme::tool_card),
                );
            }
            if session.egress_entries.is_empty() {
                list = list.push(
                    text("No outbound network requests recorded in this session yet.")
                        .font(fonts::PROSE_ITALIC)
                        .size(15)
                        .color(t.ink_3),
                );
            }
            column![
                summary,
                scrollable(list)
                    .height(Length::Fixed(370.0))
                    .style(theme::scrollable_paper),
            ]
            .spacing(10)
            .into()
        }
    };

    let mut content = column![tabs].spacing(10).width(Fill);
    if let Some(status) = &session.update_status {
        content = content.push(text(status).font(fonts::UI).size(13).color(t.ink_2));
    }
    content.push(body).into()
}

fn flag_badge<'a>(label: &'a str, on: bool, t: Tokens) -> Element<'a, Message> {
    let text_str = format!("{label}: {}", if on { "on" } else { "off" });
    badge(
        text_str,
        if on { t.duck_soft } else { t.bg_soft },
        if on { t.duck_line } else { t.rule_soft },
        if on { t.duck_ink } else { t.ink_3 },
        true,
    )
}

fn endpoint_row<'a>(ep: &'a EgressEndpoint, t: Tokens) -> Element<'a, Message> {
    row![
        text(&ep.id)
            .font(fonts::MONO_MEDIUM)
            .size(13.5)
            .color(t.ink),
        text(&ep.host)
            .font(fonts::MONO)
            .size(13.5)
            .color(t.ink_2)
            .width(Fill),
        badge(
            if ep.local { "loopback" } else { "remote" },
            if ep.local { t.ok_soft } else { t.sky_soft },
            if ep.local { t.ok } else { t.sky },
            if ep.local { t.ok } else { t.sky_ink },
            true,
        ),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .into()
}

fn for_guard_btn<'a>(mode: &'a str, active: &str) -> Element<'a, Message> {
    button(text(mode).font(fonts::MONO).size(13.5))
        .padding([4, 12])
        .style(theme::btn_pill(active == mode))
        .on_press(Message::SetSecretGuard(mode.to_owned()))
        .into()
}

// ---------------------------------------------------------------------------
// Stats Modal (4 tabs + interactive 3-band sparkline + meter bars)
// ---------------------------------------------------------------------------

fn stats_body<'a>(
    session: &'a SessionState,
    forms: &'a UiForms,
    t: Tokens,
) -> Element<'a, Message> {
    let Some(stats) = &session.stats else {
        return text("No telemetry recorded yet — send a turn to measure usage.")
            .font(fonts::PROSE_ITALIC)
            .size(15.5)
            .color(t.ink_3)
            .into();
    };

    let tabs = row![
        stats_tab_btn("Overview", StatsTab::Overview, forms.stats_tab),
        stats_tab_btn("Tokens & Cost", StatsTab::Tokens, forms.stats_tab),
        stats_tab_btn("Time", StatsTab::Time, forms.stats_tab),
        stats_tab_btn(
            format!("Tools ({})", stats.tools.len()),
            StatsTab::Tools,
            forms.stats_tab,
        ),
    ]
    .spacing(6);

    let cache_pct = if stats.prompt_tokens > 0 && stats.cache_reported > 0 {
        format!(
            "{}%",
            ((stats.cached_tokens * 100) / stats.prompt_tokens).min(100)
        )
    } else {
        "—".to_owned()
    };

    let body: Element<'a, Message> = match forms.stats_tab {
        StatsTab::Overview => {
            let tiles = row![
                stat_tile(
                    "Cost",
                    stats.cost.map(format_usd).unwrap_or_else(|| "—".to_owned()),
                    t,
                ),
                stat_tile("Turns", stats.turns.to_string(), t),
                stat_tile("Requests", stats.requests.to_string(), t),
                stat_tile(
                    "Tokens",
                    compact_tokens(stats.prompt_tokens + stats.completion_tokens),
                    t,
                ),
                stat_tile("Cache hit", cache_pct, t),
                stat_tile(
                    "Speed",
                    stats
                        .tokens_per_sec
                        .map(|s| format!("{s:.0} t/s"))
                        .unwrap_or_else(|| "—".to_owned()),
                    t,
                ),
            ]
            .spacing(8);

            let mut list = column![tiles].spacing(12).width(Fill);
            if let Some(chart) = stats_spark_card(stats, forms.stats_spark_hover, 64.0, t) {
                list = list.push(chart);
            }
            list = list.push(time_breakdown_card(stats, t));

            if !stats.sampling.is_empty() {
                let mut chips = row![].spacing(6);
                for (k, v) in &stats.sampling {
                    chips = chips.push(badge(
                        format!("{k}={v}"),
                        t.bg_soft,
                        t.rule_soft,
                        t.ink_2,
                        true,
                    ));
                }
                list = list.push(
                    container(
                        column![kicker("ACTIVE SAMPLING PARAMETERS", t.ink_3), chips.wrap()]
                            .spacing(6),
                    )
                    .padding([9, 12])
                    .width(Fill)
                    .style(theme::tool_card),
                );
            }

            scrollable(list)
                .height(Length::Fixed(430.0))
                .style(theme::scrollable_paper)
                .into()
        }

        StatsTab::Tokens => {
            let mut list = column![
                row![
                    stat_tile("Prompt billed", compact_tokens(stats.prompt_tokens), t),
                    stat_tile("Cache read", compact_tokens(stats.cached_tokens), t),
                    stat_tile("Cache write", compact_tokens(stats.cache_write_tokens), t),
                    stat_tile("Completion", compact_tokens(stats.completion_tokens), t),
                ]
                .spacing(8),
                row![
                    stat_tile("Reasoning", compact_tokens(stats.reasoning_tokens), t),
                    stat_tile("Cache hit", cache_pct, t),
                    stat_tile("Compactions", stats.compactions.to_string(), t),
                    stat_tile("Pruned items", stats.pruned.to_string(), t),
                ]
                .spacing(8),
            ]
            .spacing(12)
            .width(Fill);

            if let Some(chart) = stats_spark_card(stats, forms.stats_spark_hover, 96.0, t) {
                list = list.push(chart);
            }
            if stats.unpriced > 0 || stats.unreported > 0 {
                list = list.push(
                    text(format!(
                        "{} request(s) had no pricing; {} request(s) omitted usage.",
                        stats.unpriced, stats.unreported
                    ))
                    .font(fonts::MONO)
                    .size(12.5)
                    .color(t.ink_3),
                );
            }
            scrollable(list)
                .height(Length::Fixed(430.0))
                .style(theme::scrollable_paper)
                .into()
        }

        StatsTab::Time => {
            let ttft_str = match stats.ttft_ms {
                Some((med, max)) => format!("{med}ms med · {max}ms max"),
                None => "—".to_owned(),
            };
            let list = column![
                row![
                    stat_tile("Session open", format_duration_ms(stats.open_ms), t),
                    stat_tile("TTFT", ttft_str, t),
                    stat_tile(
                        "Median speed",
                        stats
                            .tokens_per_sec
                            .map(|s| format!("{s:.1} tok/s"))
                            .unwrap_or_else(|| "—".to_owned()),
                        t,
                    ),
                ]
                .spacing(8),
                time_breakdown_card(stats, t),
            ]
            .spacing(12)
            .width(Fill);
            scrollable(list)
                .height(Length::Fixed(430.0))
                .style(theme::scrollable_paper)
                .into()
        }

        StatsTab::Tools => {
            let mut tcol = column![].spacing(8).width(Fill);
            if stats.tools.is_empty() {
                tcol = tcol.push(
                    text("No tool calls recorded in this session yet.")
                        .font(fonts::PROSE_ITALIC)
                        .size(15)
                        .color(t.ink_3),
                );
            } else {
                let max_calls = stats
                    .tools
                    .iter()
                    .map(|tl| tl.calls)
                    .max()
                    .unwrap_or(1)
                    .max(1) as f32;
                for tool in &stats.tools {
                    let frac = (tool.calls as f32 / max_calls).clamp(0.04, 1.0);
                    let fill = if tool.failed > 0 { t.fail } else { t.sky };
                    tcol = tcol.push(
                        container(
                            column![
                                row![
                                    text(&tool.name)
                                        .font(fonts::MONO_MEDIUM)
                                        .size(14)
                                        .color(t.ink)
                                        .width(Fill),
                                    text(format!("{} calls", tool.calls))
                                        .font(fonts::MONO)
                                        .size(13)
                                        .color(t.ink_2),
                                    if tool.failed > 0 {
                                        badge(
                                            format!("{} failed", tool.failed),
                                            t.fail_soft,
                                            t.fail,
                                            t.fail,
                                            true,
                                        )
                                    } else {
                                        Element::from(space::horizontal().width(0))
                                    },
                                    text(format_duration_ms(tool.ms))
                                        .font(fonts::MONO)
                                        .size(13)
                                        .color(t.ink_3),
                                ]
                                .spacing(8)
                                .align_y(Alignment::Center),
                                meter_bar(frac, fill, t.bg_soft, 6.0),
                            ]
                            .spacing(5),
                        )
                        .padding([8, 10])
                        .width(Fill)
                        .style(theme::tool_card),
                    );
                }
            }
            scrollable(tcol)
                .height(Length::Fixed(430.0))
                .style(theme::scrollable_paper)
                .into()
        }
    };

    column![tabs, body].spacing(12).width(Fill).into()
}

fn stats_tab_btn<'a>(
    label: impl Into<String>,
    tab: StatsTab,
    active: StatsTab,
) -> Element<'a, Message> {
    button(text(label.into()).font(fonts::UI_SEMIBOLD).size(13.5))
        .padding([5, 12])
        .style(theme::btn_pill(tab == active))
        .on_press(Message::SetStatsTab(tab))
        .into()
}

fn stats_spark_card<'a>(
    stats: &'a quack_protocol::StatsReport,
    hovered: Option<usize>,
    height: f32,
    t: Tokens,
) -> Option<Element<'a, Message>> {
    let details = compute_spark_details(&stats.history, 44);
    if details.is_empty() {
        return None;
    }
    let bars = details.iter().map(|d| d.geometry).collect();
    let readout = match hovered.and_then(|idx| details.get(idx)) {
        Some(d) => {
            let mut parts = vec![
                format!("Call #{}", d.index),
                format!("{} in", compact_tokens(u64::from(d.prompt))),
                format!("{} out", compact_tokens(u64::from(d.completion))),
            ];
            if let Some(pct) = d.cache_hit_pct {
                parts.push(format!("{pct}% cached"));
            }
            if let Some(cost) = d.cost {
                parts.push(format_usd(cost));
            }
            if let Some(ttft) = d.ttft_ms {
                parts.push(format!("TTFT {ttft}ms"));
            }
            if let Some(tps) = d.tokens_per_sec {
                parts.push(format!("{tps:.0} tok/s"));
            }
            parts.join(" · ")
        }
        None => "Hover any bar to inspect prompt, cache, output, cost, and speed.".to_owned(),
    };

    Some(
        container(
            column![
                row![
                    kicker(
                        format!("PER-REQUEST TOKENS ({})", stats.history.len()),
                        t.ink_3
                    ),
                    space::horizontal(),
                    row![
                        status_dot(t.sky, 7.0),
                        text("cached").font(fonts::MONO).size(12.5).color(t.ink_3),
                        space::horizontal().width(6),
                        status_dot(t.duck, 7.0),
                        text("fresh").font(fonts::MONO).size(12.5).color(t.ink_3),
                        space::horizontal().width(6),
                        status_dot(t.ok, 7.0),
                        text("output").font(fonts::MONO).size(12.5).color(t.ink_3),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center),
                ]
                .align_y(Alignment::Center),
                usage_sparkline(bars, hovered, false, height, t, Message::HoverStatsSpark),
                text(readout)
                    .font(fonts::MONO)
                    .size(12.5)
                    .color(if hovered.is_some() { t.ink } else { t.ink_3 }),
            ]
            .spacing(7),
        )
        .padding([10, 12])
        .width(Fill)
        .style(theme::tool_card)
        .into(),
    )
}

fn time_breakdown_card<'a>(
    stats: &'a quack_protocol::StatsReport,
    t: Tokens,
) -> Element<'a, Message> {
    let slices = compute_time_breakdown(stats);
    let mut col = column![kicker("TIME BREAKDOWN", t.ink_3)].spacing(8);
    for slice in slices {
        let fill = match slice.kind {
            TimeSliceKind::Model => t.sky,
            TimeSliceKind::Tools => t.ok,
            TimeSliceKind::Approval => t.duck,
            TimeSliceKind::Idle => t.rule,
        };
        col = col.push(
            column![
                row![
                    text(slice.label)
                        .font(fonts::UI_MEDIUM)
                        .size(13.5)
                        .color(t.ink)
                        .width(Fill),
                    text(format!("{} ({}%)", format_duration_ms(slice.ms), slice.pct))
                        .font(fonts::MONO)
                        .size(13)
                        .color(t.ink_2),
                ]
                .align_y(Alignment::Center),
                meter_bar(slice.pct as f32 / 100.0, fill, t.bg_soft, 7.0),
            ]
            .spacing(3),
        );
    }
    container(col)
        .padding([10, 12])
        .width(Fill)
        .style(theme::tool_card)
        .into()
}

fn stat_tile<'a>(label: &'a str, value: String, t: Tokens) -> Element<'a, Message> {
    container(
        column![
            text(label).font(fonts::UI_SEMIBOLD).size(12).color(t.ink_3),
            text(value).font(fonts::MONO_BOLD).size(15.5).color(t.ink),
        ]
        .spacing(3),
    )
    .padding([8, 10])
    .width(Fill)
    .style(theme::soft_card)
    .into()
}

// ---------------------------------------------------------------------------
// Diff Review Modal (Inline & Side-by-Side)
// ---------------------------------------------------------------------------

fn diff_body<'a>(
    session: &'a SessionState,
    path: &'a str,
    forms: &'a UiForms,
    t: Tokens,
) -> Element<'a, Message> {
    let Some(file) = session.edited_files.iter().find(|f| f.path == path) else {
        return text("No recorded edits for this file.")
            .font(fonts::PROSE_ITALIC)
            .size(15.5)
            .color(t.ink_3)
            .into();
    };

    let edit_idx = forms
        .diff_edit_index
        .min(file.edits.len().saturating_sub(1));
    let edit = &file.edits[edit_idx];

    let mut top = row![
        text(&file.path)
            .font(fonts::MONO_BOLD)
            .size(14.5)
            .color(t.sky_ink),
        text(format!("+{}", file.adds))
            .font(fonts::MONO)
            .size(13.5)
            .color(t.ok),
        text(format!("−{}", file.dels))
            .font(fonts::MONO)
            .size(13.5)
            .color(t.fail),
        space::horizontal(),
        button(text("Inline").font(fonts::UI_MEDIUM).size(13.5))
            .padding([4, 10])
            .style(theme::btn_pill(forms.diff_mode == DiffViewMode::Inline))
            .on_press(Message::SetDiffMode(DiffViewMode::Inline)),
        button(text("Side by side").font(fonts::UI_MEDIUM).size(13.5))
            .padding([4, 10])
            .style(theme::btn_pill(forms.diff_mode == DiffViewMode::SideBySide))
            .on_press(Message::SetDiffMode(DiffViewMode::SideBySide)),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    if file.edits.len() > 1 {
        for i in 0..file.edits.len() {
            top = top.push(
                button(text(format!("#{}", i + 1)).font(fonts::MONO).size(12.5))
                    .padding([3, 7])
                    .style(theme::btn_pill(i == edit_idx))
                    .on_press(Message::SelectDiffEdit(i)),
            );
        }
    }

    let hunks: Vec<_> = edit
        .sections
        .iter()
        .flat_map(|section| &section.hunks)
        .collect();
    let mut diff_col = column![].spacing(4).width(Fill);
    for (index, hunk) in hunks.iter().enumerate() {
        diff_col = diff_col.push(
            container(text(&hunk.header).font(fonts::MONO).size(13).color(t.ink_3))
                .id(diff_hunk_id(index))
                .padding([4, 8])
                .width(Fill)
                .style(theme::soft_card),
        );
        match forms.diff_mode {
            DiffViewMode::Inline => {
                for line in &hunk.lines {
                    let (sign, bg, fg) = match line.kind {
                        DiffLineKind::Add => ("+", Some(t.add_wash()), t.ok),
                        DiffLineKind::Remove => ("−", Some(t.del_wash()), t.fail),
                        DiffLineKind::Context => (" ", None, t.ink_2),
                    };
                    let lno = line
                        .before
                        .map(|n| format!("{n:>4}"))
                        .unwrap_or_else(|| "    ".to_owned());
                    let rno = line
                        .after
                        .map(|n| format!("{n:>4}"))
                        .unwrap_or_else(|| "    ".to_owned());
                    diff_col = diff_col.push(
                        container(
                            row![
                                text(format!("{lno} {rno}"))
                                    .font(fonts::MONO)
                                    .size(12.5)
                                    .color(t.ink_3),
                                text(sign).font(fonts::MONO_BOLD).size(13.5).color(fg),
                                text(&line.text).font(fonts::MONO).size(13.5).color(fg),
                            ]
                            .spacing(8),
                        )
                        .padding([1, 8])
                        .width(Fill)
                        .style(move |_theme: &Theme| container::Style {
                            background: bg.map(Background::Color),
                            ..Default::default()
                        }),
                    );
                }
            }
            DiffViewMode::SideBySide => {
                for pair in split_diff_lines(&hunk.lines) {
                    let left_cell = diff_half_cell(pair.left.as_ref(), true, t);
                    let right_cell = diff_half_cell(pair.right.as_ref(), false, t);
                    diff_col = diff_col.push(row![left_cell, right_cell].spacing(4).width(Fill));
                }
            }
        }
    }

    let hunk_picker = pick_list(
        hunks
            .iter()
            .enumerate()
            .map(|(index, hunk)| HunkChoice {
                index,
                label: hunk.header.clone(),
            })
            .collect::<Vec<_>>(),
        None::<HunkChoice>,
        |hunk| Message::JumpToDiffHunk(hunk.index),
    )
    .placeholder("Jump to hunk…")
    .font(fonts::MONO)
    .text_size(13);
    column![
        top,
        scrollable(diff_col)
            .id(DIFF_SCROLL_ID)
            .height(Length::Fixed(460.0))
            .style(theme::scrollable_paper),
        row![
            hunk_picker,
            space::horizontal(),
            button(text("Reveal in folder").font(fonts::UI).size(13))
                .padding([4, 8])
                .style(theme::btn_default)
                .on_press(Message::RevealFile(path.to_owned(), false)),
            button(text("Open file").font(fonts::UI).size(13))
                .padding([4, 8])
                .style(theme::btn_default)
                .on_press(Message::RevealFile(path.to_owned(), true)),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    ]
    .spacing(10)
    .width(Fill)
    .into()
}

fn diff_half_cell<'a>(
    line: Option<&crate::domain::DiffLine>,
    is_left: bool,
    t: Tokens,
) -> Element<'a, Message> {
    let Some(line) = line else {
        return container(space::horizontal())
            .width(Fill)
            .padding([1, 6])
            .into();
    };
    let (sign, bg, fg) = match line.kind {
        DiffLineKind::Add => ("+", Some(t.add_wash()), t.ok),
        DiffLineKind::Remove => ("−", Some(t.del_wash()), t.fail),
        DiffLineKind::Context => (" ", None, t.ink_2),
    };
    let num = if is_left { line.before } else { line.after }
        .map(|n| format!("{n:>4}"))
        .unwrap_or_else(|| "    ".to_owned());
    container(
        row![
            text(num).font(fonts::MONO).size(12.5).color(t.ink_3),
            text(sign).font(fonts::MONO_BOLD).size(13).color(fg),
            text(line.text.clone()).font(fonts::MONO).size(13).color(fg),
        ]
        .spacing(6),
    )
    .width(Fill)
    .padding([1, 6])
    .style(move |_theme: &Theme| container::Style {
        background: bg.map(Background::Color),
        ..Default::default()
    })
    .into()
}

// ---------------------------------------------------------------------------
// Net-Diff Local PR Review Modal (Hunk Reject + Inline Comments)
// ---------------------------------------------------------------------------

pub const REVIEW_COMMENT_INPUT_ID: &str = "quack-review-comment-input";

fn proto_line_label(line: &ProtoDiffLine) -> String {
    match (line.new_line, line.old_line) {
        (Some(n), _) => format!("L{n}"),
        (None, Some(o)) => format!("old L{o}"),
        (None, None) => "line".to_owned(),
    }
}

fn proto_hunk_label(hunk: &ProtoDiffHunk) -> String {
    if hunk.new_count == 0 {
        format!("old L{}", hunk.old_start)
    } else if hunk.new_count == 1 {
        format!("L{}", hunk.new_start)
    } else {
        format!(
            "L{}-L{}",
            hunk.new_start,
            hunk.new_start + hunk.new_count - 1
        )
    }
}

fn diff_review_body<'a>(
    session: &'a SessionState,
    forms: &'a UiForms,
    t: Tokens,
) -> Element<'a, Message> {
    let scope = session.net_diff_scope;
    let total_summary = match &session.net_diff {
        Some(r) => format!(
            "{} file{} · +{} −{}",
            r.files.len(),
            if r.files.len() == 1 { "" } else { "s" },
            r.total_adds,
            r.total_dels
        ),
        None => "Loading…".to_owned(),
    };

    let top = row![
        button(text("Last turn").font(fonts::UI_MEDIUM).size(13))
            .padding([4, 10])
            .style(theme::btn_pill(scope == DiffScope::LastTurn))
            .on_press(Message::SetDiffReviewScope(DiffScope::LastTurn)),
        button(text("Whole session").font(fonts::UI_MEDIUM).size(13))
            .padding([4, 10])
            .style(theme::btn_pill(scope == DiffScope::Session))
            .on_press(Message::SetDiffReviewScope(DiffScope::Session)),
        text(total_summary)
            .font(fonts::MONO)
            .size(13)
            .color(t.ink_3),
        space::horizontal(),
        button(text("Walkthrough").font(fonts::UI_MEDIUM).size(13))
            .padding([4, 10])
            .style(theme::btn_default)
            .on_press_maybe(session.can_interact().then_some(Message::OpenTour {
                scope,
                regenerate: false,
            })),
        button(text("Inline").font(fonts::UI_MEDIUM).size(13))
            .padding([4, 10])
            .style(theme::btn_pill(forms.diff_mode == DiffViewMode::Inline))
            .on_press(Message::SetDiffMode(DiffViewMode::Inline)),
        button(text("Side by side").font(fonts::UI_MEDIUM).size(13))
            .padding([4, 10])
            .style(theme::btn_pill(forms.diff_mode == DiffViewMode::SideBySide))
            .on_press(Message::SetDiffMode(DiffViewMode::SideBySide)),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let main_body: Element<'a, Message> = if session.net_diff_loading && session.net_diff.is_none()
    {
        container(
            text("Computing net diff…")
                .font(fonts::PROSE_ITALIC)
                .size(15)
                .color(t.ink_3),
        )
        .padding([24, 8])
        .into()
    } else if let Some(report) = &session.net_diff
        && !report.files.is_empty()
    {
        let selected_file: &NetFileDiff = forms
            .review_selected_path
            .as_deref()
            .and_then(|p| report.files.iter().find(|f| f.path == p))
            .unwrap_or(&report.files[0]);

        let mut file_rail = column![].spacing(4).width(Fill);
        for f in &report.files {
            let active = f.path == selected_file.path;
            let reviewed = session.reviewed_files.contains(&f.path);
            let comment_count = session
                .review_comments
                .iter()
                .filter(|c| c.path == f.path)
                .count();
            let status_color = match f.status {
                FileChangeStatus::Created => t.ok,
                FileChangeStatus::Deleted => t.fail,
                FileChangeStatus::Modified => t.sky_ink,
            };
            let mut meta = row![
                text(format!("+{}", f.adds))
                    .font(fonts::MONO)
                    .size(11.5)
                    .color(t.ok),
                text(format!("−{}", f.dels))
                    .font(fonts::MONO)
                    .size(11.5)
                    .color(t.fail),
            ]
            .spacing(6)
            .align_y(Alignment::Center);
            if comment_count > 0 {
                meta = meta.push(badge(
                    format!(
                        "{comment_count} note{}",
                        if comment_count == 1 { "" } else { "s" }
                    ),
                    t.beak_soft,
                    t.beak,
                    t.beak_ink,
                    true,
                ));
            }
            if f.externally_modified {
                meta = meta.push(badge("disk!", t.fail_soft, t.fail, t.fail, true));
            }
            let row_btn = row![
                button(
                    text(if reviewed { "✓" } else { "○" })
                        .font(fonts::MONO_BOLD)
                        .size(12.5)
                        .color(if reviewed { t.ok } else { t.ink_3 }),
                )
                .padding([4, 5])
                .style(theme::btn_ghost)
                .on_press(Message::ToggleFileReviewed(f.path.clone())),
                button(
                    column![
                        row![
                            text(f.status.badge())
                                .font(fonts::MONO_BOLD)
                                .size(12)
                                .color(status_color),
                            text(&f.path)
                                .font(fonts::MONO)
                                .size(12.5)
                                .color(t.ink)
                                .width(Fill)
                                .wrapping(text::Wrapping::WordOrGlyph),
                        ]
                        .spacing(5)
                        .align_y(Alignment::Start),
                        meta,
                    ]
                    .spacing(3)
                    .width(Fill),
                )
                .width(Fill)
                .padding([6, 8])
                .style(theme::btn_pill(active))
                .on_press(Message::SelectDiffReviewFile(f.path.clone())),
            ]
            .spacing(2)
            .align_y(Alignment::Center)
            .width(Fill);
            file_rail = file_rail.push(row_btn);
        }

        let can_mutate = !session.is_busy();
        let confirming_revert =
            forms.review_confirm_revert_file.as_deref() == Some(selected_file.path.as_str());
        let mut file_header = row![
            text(&selected_file.path)
                .font(fonts::MONO_BOLD)
                .size(14)
                .color(t.sky_ink)
                .width(Fill),
            button(text("Reveal").font(fonts::UI).size(12.5))
                .padding([3, 8])
                .style(theme::btn_default)
                .on_press(Message::RevealFile(selected_file.path.clone(), false)),
            button(text("Open").font(fonts::UI).size(12.5))
                .padding([3, 8])
                .style(theme::btn_default)
                .on_press(Message::RevealFile(selected_file.path.clone(), true)),
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        if confirming_revert {
            file_header = file_header
                .push(
                    button(text("Confirm revert").font(fonts::UI_SEMIBOLD).size(12.5))
                        .padding([3, 9])
                        .style(theme::btn_danger)
                        .on_press_maybe(can_mutate.then_some(Message::ConfirmRevertDiffFile {
                            path: selected_file.path.clone(),
                            expected_disk_hash: selected_file.disk_hash,
                        })),
                )
                .push(
                    button(text("Cancel").font(fonts::UI).size(12.5))
                        .padding([3, 8])
                        .style(theme::btn_ghost)
                        .on_press(Message::CancelRevertDiffFile),
                );
        } else {
            file_header = file_header.push(
                button(text("Revert file").font(fonts::UI_MEDIUM).size(12.5))
                    .padding([3, 8])
                    .style(theme::btn_default)
                    .on_press_maybe(
                        can_mutate
                            .then_some(Message::RequestRevertDiffFile(selected_file.path.clone())),
                    ),
            );
        }

        let mut diff_col = column![].spacing(4).width(Fill);
        if selected_file.externally_modified {
            diff_col = diff_col.push(
                container(
                    text("This file was modified on disk after the agent's last edit. Showing the net diff against the saved pre-image.")
                        .font(fonts::UI)
                        .size(12.5)
                        .color(t.beak_ink),
                )
                .padding([6, 10])
                .width(Fill)
                .style(theme::notice_box(NoticeTone::Warn)),
            );
        }

        match selected_file.kind {
            NetFileKind::Binary => {
                diff_col = diff_col.push(
                    text("Binary or non-UTF-8 file · use Revert file above to restore the pre-image.")
                        .font(fonts::PROSE_ITALIC)
                        .size(14)
                        .color(t.ink_3),
                );
            }
            NetFileKind::Oversized => {
                diff_col = diff_col.push(
                    text("File exceeds 10 MiB text diff limit · use Revert file above to restore the pre-image.")
                        .font(fonts::PROSE_ITALIC)
                        .size(14)
                        .color(t.ink_3),
                );
            }
            NetFileKind::Empty => {
                diff_col = diff_col.push(
                    text(match selected_file.status {
                        FileChangeStatus::Created => {
                            "Empty file created · use Revert file to remove it."
                        }
                        FileChangeStatus::Deleted => {
                            "Empty file deleted · use Revert file to restore it."
                        }
                        FileChangeStatus::Modified => "Line-ending or BOM-only change.",
                    })
                    .font(fonts::PROSE_ITALIC)
                    .size(14)
                    .color(t.ink_3),
                );
            }
            NetFileKind::Text if selected_file.hunks.is_empty() => {
                diff_col = diff_col.push(
                    text("Line-ending or BOM-only change (no text hunks) · use Revert file to restore.")
                        .font(fonts::PROSE_ITALIC)
                        .size(14)
                        .color(t.ink_3),
                );
            }
            NetFileKind::Text => {
                for hunk in &selected_file.hunks {
                    let hunk_label = proto_hunk_label(hunk);
                    let hunk_bar = container(
                        row![
                            text(&hunk.header)
                                .font(fonts::MONO)
                                .size(12.5)
                                .color(t.ink_3)
                                .width(Fill),
                            button(text("+ Comment").font(fonts::UI_MEDIUM).size(12))
                                .padding([2, 8])
                                .style(theme::btn_ghost)
                                .on_press(Message::StartReviewComment {
                                    path: selected_file.path.clone(),
                                    line_label: hunk_label.clone(),
                                    snippet: hunk.header.clone(),
                                    editing_id: None,
                                    initial: String::new(),
                                }),
                            button(text("Reject hunk").font(fonts::UI_MEDIUM).size(12))
                                .padding([2, 8])
                                .style(theme::btn_danger)
                                .on_press_maybe(can_mutate.then_some(Message::RejectDiffHunk {
                                    path: selected_file.path.clone(),
                                    hunk_id: hunk.id.clone(),
                                    expected_disk_hash: selected_file.disk_hash,
                                })),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center),
                    )
                    .padding([4, 8])
                    .width(Fill)
                    .style(theme::soft_card);
                    diff_col = diff_col.push(hunk_bar);
                    diff_col = push_anchor_comments(
                        diff_col,
                        session,
                        forms,
                        &selected_file.path,
                        &hunk_label,
                        t,
                    );

                    match forms.diff_mode {
                        DiffViewMode::Inline => {
                            for line in &hunk.lines {
                                let (sign, bg, fg) = match line.kind {
                                    ProtoDiffLineKind::Add => ("+", Some(t.add_wash()), t.ok),
                                    ProtoDiffLineKind::Remove => ("−", Some(t.del_wash()), t.fail),
                                    ProtoDiffLineKind::Context => (" ", None, t.ink_2),
                                };
                                let lno = line
                                    .old_line
                                    .map(|n| format!("{n:>4}"))
                                    .unwrap_or_else(|| "    ".to_owned());
                                let rno = line
                                    .new_line
                                    .map(|n| format!("{n:>4}"))
                                    .unwrap_or_else(|| "    ".to_owned());
                                let label = proto_line_label(line);
                                let line_text = if line.no_newline {
                                    format!("{} [no newline]", line.text)
                                } else {
                                    line.text.clone()
                                };
                                diff_col = diff_col.push(
                                    container(
                                        row![
                                            button(text("+").font(fonts::MONO_BOLD).size(12))
                                                .padding([0, 4])
                                                .style(theme::btn_ghost)
                                                .on_press(Message::StartReviewComment {
                                                    path: selected_file.path.clone(),
                                                    line_label: label.clone(),
                                                    snippet: line.text.trim().to_owned(),
                                                    editing_id: None,
                                                    initial: String::new(),
                                                }),
                                            text(format!("{lno} {rno}"))
                                                .font(fonts::MONO)
                                                .size(12)
                                                .color(t.ink_3),
                                            text(sign).font(fonts::MONO_BOLD).size(13).color(fg),
                                            text(line_text)
                                                .font(fonts::MONO)
                                                .size(13)
                                                .color(fg)
                                                .width(Fill),
                                        ]
                                        .spacing(6)
                                        .align_y(Alignment::Start),
                                    )
                                    .padding([1, 6])
                                    .width(Fill)
                                    .style(
                                        move |_theme: &Theme| container::Style {
                                            background: bg.map(Background::Color),
                                            ..Default::default()
                                        },
                                    ),
                                );
                                diff_col = push_anchor_comments(
                                    diff_col,
                                    session,
                                    forms,
                                    &selected_file.path,
                                    &label,
                                    t,
                                );
                            }
                        }
                        DiffViewMode::SideBySide => {
                            let converted: Vec<crate::domain::DiffLine> = hunk
                                .lines
                                .iter()
                                .map(|l| crate::domain::DiffLine {
                                    kind: match l.kind {
                                        ProtoDiffLineKind::Add => DiffLineKind::Add,
                                        ProtoDiffLineKind::Remove => DiffLineKind::Remove,
                                        ProtoDiffLineKind::Context => DiffLineKind::Context,
                                    },
                                    before: l.old_line,
                                    after: l.new_line,
                                    text: l.text.clone(),
                                    no_newline: l.no_newline,
                                })
                                .collect();
                            for pair in split_diff_lines(&converted) {
                                let left_cell = diff_half_cell(pair.left.as_ref(), true, t);
                                let right_cell = diff_half_cell(pair.right.as_ref(), false, t);
                                diff_col = diff_col
                                    .push(row![left_cell, right_cell].spacing(4).width(Fill));
                                let anchor_line = pair.right.as_ref().or(pair.left.as_ref());
                                if let Some(al) = anchor_line {
                                    let label = match (al.after, al.before) {
                                        (Some(n), _) => format!("L{n}"),
                                        (None, Some(o)) => format!("old L{o}"),
                                        (None, None) => "line".to_owned(),
                                    };
                                    diff_col = push_anchor_comments(
                                        diff_col,
                                        session,
                                        forms,
                                        &selected_file.path,
                                        &label,
                                        t,
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }

        let left_pane = container(
            scrollable(file_rail)
                .height(Length::Fixed(520.0))
                .style(theme::scrollable_paper),
        )
        .width(Length::Fixed(245.0))
        .padding([6, 6])
        .style(theme::soft_card);

        let right_pane = column![
            file_header,
            scrollable(diff_col)
                .height(Length::Fixed(480.0))
                .style(theme::scrollable_paper),
        ]
        .spacing(8)
        .width(Fill);

        row![left_pane, right_pane].spacing(12).width(Fill).into()
    } else {
        container(
            text(format!(
                "No active file changes in {}. Switch scope above to inspect {}.",
                scope.label(),
                scope.toggle().label()
            ))
            .font(fonts::PROSE_ITALIC)
            .size(15)
            .color(t.ink_3),
        )
        .padding([24, 8])
        .into()
    };

    let comment_count = session.review_comments.len();
    let footer_label = if comment_count == 0 {
        "Click + on any line or hunk to pin PR-style review comments.".to_owned()
    } else {
        format!(
            "{comment_count} review comment{} ready to send",
            if comment_count == 1 { "" } else { "s" }
        )
    };
    let mut footer = row![
        text(footer_label)
            .font(fonts::UI)
            .size(13)
            .color(t.ink_2)
            .width(Fill),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    if comment_count > 0 {
        footer = footer
            .push(
                button(text("Clear").font(fonts::UI).size(13))
                    .padding([5, 10])
                    .style(theme::btn_ghost)
                    .on_press(Message::ClearReviewComments),
            )
            .push(
                button(
                    text(format!(
                        "Send {comment_count} comment{}",
                        if comment_count == 1 { "" } else { "s" }
                    ))
                    .font(fonts::UI_SEMIBOLD)
                    .size(13),
                )
                .padding([5, 14])
                .style(theme::btn_primary)
                .on_press_maybe(
                    session
                        .can_interact()
                        .then_some(Message::SubmitReviewComments),
                ),
            );
    }

    column![top, main_body, hairline(t.rule_soft), footer]
        .spacing(10)
        .width(Fill)
        .into()
}

fn push_anchor_comments<'a>(
    mut col: iced::widget::Column<'a, Message>,
    session: &'a SessionState,
    forms: &'a UiForms,
    path: &str,
    line_label: &str,
    t: Tokens,
) -> iced::widget::Column<'a, Message> {
    for c in session
        .review_comments
        .iter()
        .filter(|c| c.path == path && c.line_label == line_label)
    {
        let card = container(
            row![
                column![
                    text(format!("Comment · {}", c.line_label))
                        .font(fonts::UI_SEMIBOLD)
                        .size(11.5)
                        .color(t.beak_ink),
                    text(&c.body)
                        .font(fonts::PROSE)
                        .size(14)
                        .color(t.ink)
                        .width(Fill)
                        .wrapping(text::Wrapping::WordOrGlyph),
                ]
                .spacing(3)
                .width(Fill),
                button(text("Edit").font(fonts::UI_MEDIUM).size(12))
                    .padding([2, 7])
                    .style(theme::btn_ghost)
                    .on_press(Message::StartReviewComment {
                        path: c.path.clone(),
                        line_label: c.line_label.clone(),
                        snippet: c.snippet.clone(),
                        editing_id: Some(c.id),
                        initial: c.body.clone(),
                    }),
                button(text("Delete").font(fonts::UI_MEDIUM).size(12))
                    .padding([2, 7])
                    .style(theme::btn_ghost)
                    .on_press(Message::DeleteReviewComment(c.id)),
            ]
            .spacing(6)
            .align_y(Alignment::Start),
        )
        .padding([7, 10])
        .width(Fill)
        .style(theme::notice_box(NoticeTone::Warn));
        col = col.push(card);
    }

    if let Some(anchor) = &forms.review_comment_anchor
        && anchor.path == path
        && anchor.line_label == line_label
    {
        let editor = container(
            column![
                text(format!(
                    "{} on {}:{}",
                    if anchor.editing_id.is_some() {
                        "Edit comment"
                    } else {
                        "Add comment"
                    },
                    anchor.path,
                    anchor.line_label
                ))
                .font(fonts::UI_SEMIBOLD)
                .size(12)
                .color(t.beak_ink),
                row![
                    text_input(
                        "Write your review comment (Enter saves)…",
                        &forms.review_comment_draft
                    )
                    .id(REVIEW_COMMENT_INPUT_ID)
                    .on_input(Message::ReviewCommentDraftChanged)
                    .on_submit(Message::SaveReviewComment)
                    .font(fonts::PROSE)
                    .size(14)
                    .padding([6, 9])
                    .width(Fill),
                    button(text("Save").font(fonts::UI_SEMIBOLD).size(12.5))
                        .padding([6, 12])
                        .style(theme::btn_primary)
                        .on_press(Message::SaveReviewComment),
                    button(text("Cancel").font(fonts::UI).size(12.5))
                        .padding([6, 10])
                        .style(theme::btn_ghost)
                        .on_press(Message::CancelReviewComment),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            ]
            .spacing(6)
            .width(Fill),
        )
        .padding([8, 10])
        .width(Fill)
        .style(theme::raised_card);
        col = col.push(editor);
    }
    col
}

// ---------------------------------------------------------------------------
// Guided Walkthrough Modal (`/tour`)
// ---------------------------------------------------------------------------

pub const TOUR_ASK_INPUT_ID: &str = "quack-tour-ask-input";

fn tour_role_colors(role: TourRole, t: Tokens) -> (iced::Color, iced::Color, iced::Color) {
    match role {
        TourRole::Cause => (t.fail_soft, t.fail, t.fail),
        TourRole::Fix => (t.ok_soft, t.ok, t.ok),
        TourRole::EdgeCase => (t.beak_soft, t.beak, t.beak_ink),
        TourRole::Test => (t.sky_soft, t.sky, t.sky_ink),
        TourRole::Cleanup | TourRole::Overview => (t.bg_soft, t.rule, t.ink_2),
    }
}

fn tour_step_location(step: &TourStep) -> String {
    let lines = match (step.start_line, step.end_line) {
        (Some(s), Some(e)) if e > s => format!("L{s}-L{e}"),
        (Some(s), _) => format!("L{s}"),
        _ => String::new(),
    };
    if step.file.is_empty() {
        String::new()
    } else if lines.is_empty() {
        step.file.clone()
    } else {
        format!("{}:{lines}", step.file)
    }
}

fn tour_body<'a>(session: &'a SessionState, forms: &'a UiForms, t: Tokens) -> Element<'a, Message> {
    let scope = session
        .tour
        .as_ref()
        .map_or(session.net_diff_scope, |r| r.scope);
    let generating = session
        .tour
        .as_ref()
        .is_none_or(|r| matches!(r.status, TourStatus::Generating));

    let mut top = row![
        button(text("Last turn").font(fonts::UI_MEDIUM).size(13))
            .padding([4, 10])
            .style(theme::btn_pill(scope == DiffScope::LastTurn))
            .on_press(Message::OpenTour {
                scope: DiffScope::LastTurn,
                regenerate: false,
            }),
        button(text("Whole session").font(fonts::UI_MEDIUM).size(13))
            .padding([4, 10])
            .style(theme::btn_pill(scope == DiffScope::Session))
            .on_press(Message::OpenTour {
                scope: DiffScope::Session,
                regenerate: false,
            }),
        space::horizontal(),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    if generating {
        top = top.push(
            button(text("Cancel").font(fonts::UI_MEDIUM).size(13))
                .padding([4, 10])
                .style(theme::btn_default)
                .on_press(Message::CancelTour),
        );
    } else {
        top = top.push(
            button(text("Regenerate").font(fonts::UI_MEDIUM).size(13))
                .padding([4, 10])
                .style(theme::btn_default)
                .on_press_maybe(session.can_interact().then_some(Message::OpenTour {
                    scope,
                    regenerate: true,
                })),
        );
    }

    let Some(report) = &session.tour else {
        return column![
            top,
            container(
                text(format!(
                    "Preparing walkthrough of {} changes…",
                    scope.label()
                ))
                .font(fonts::PROSE_ITALIC)
                .size(15)
                .color(t.ink_3),
            )
            .padding([24, 8]),
        ]
        .spacing(12)
        .width(Fill)
        .into();
    };

    if let TourStatus::Error { message } = &report.status {
        return column![
            top,
            container(
                text(message)
                    .font(fonts::UI)
                    .size(14.5)
                    .color(t.beak_ink)
                    .width(Fill)
                    .wrapping(text::Wrapping::WordOrGlyph),
            )
            .padding([12, 14])
            .width(Fill)
            .style(theme::notice_box(NoticeTone::Warn)),
        ]
        .spacing(12)
        .width(Fill)
        .into();
    }

    let mut content = column![top].spacing(10).width(Fill);
    if !report.summary.is_empty() {
        content = content.push(
            container(
                row![
                    badge(
                        if generating {
                            "Streaming…"
                        } else {
                            "Overview"
                        },
                        t.duck_soft,
                        t.duck_line,
                        t.duck_ink,
                        false,
                    ),
                    text(&report.summary)
                        .font(fonts::PROSE)
                        .size(15)
                        .color(t.ink)
                        .width(Fill)
                        .wrapping(text::Wrapping::WordOrGlyph),
                ]
                .spacing(10)
                .align_y(Alignment::Start),
            )
            .padding([10, 14])
            .width(Fill)
            .style(theme::soft_card),
        );
    }

    if report.steps.is_empty() {
        content = content.push(
            container(
                text("Walking through the net diff — steps will appear here as they land…")
                    .font(fonts::PROSE_ITALIC)
                    .size(14.5)
                    .color(t.ink_3),
            )
            .padding([20, 8]),
        );
        return content.into();
    }

    let step_idx = forms.tour_step.min(report.steps.len() - 1);
    let active_step = &report.steps[step_idx];

    let mut rail = column![].spacing(6).width(Fill);
    for (idx, step) in report.steps.iter().enumerate() {
        let active = idx == step_idx;
        let (bg, border, fg) = tour_role_colors(step.role, t);
        let loc = tour_step_location(step);
        let mut step_col = column![
            row![
                text(format!("{}.", step.index))
                    .font(fonts::MONO_BOLD)
                    .size(12.5)
                    .color(t.ink_3),
                badge(step.role.label(), bg, border, fg, false),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
            text(&step.title)
                .font(fonts::UI_SEMIBOLD)
                .size(13.5)
                .color(t.ink)
                .width(Fill)
                .wrapping(text::Wrapping::WordOrGlyph),
        ]
        .spacing(4)
        .width(Fill);
        if !loc.is_empty() {
            step_col = step_col.push(
                text(loc)
                    .font(fonts::MONO)
                    .size(11.5)
                    .color(t.ink_3)
                    .width(Fill)
                    .wrapping(text::Wrapping::WordOrGlyph),
            );
        }
        rail = rail.push(
            button(step_col)
                .width(Fill)
                .padding([8, 10])
                .style(theme::btn_pill(active))
                .on_press(Message::SelectTourStep(idx)),
        );
    }

    let (r_bg, r_border, r_fg) = tour_role_colors(active_step.role, t);
    let active_loc = tour_step_location(active_step);
    let mut stage_header = row![
        badge(active_step.role.label(), r_bg, r_border, r_fg, false),
        text(&active_step.title)
            .font(fonts::PROSE_SEMIBOLD)
            .size(17.5)
            .color(t.ink)
            .width(Fill)
            .wrapping(text::Wrapping::WordOrGlyph),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    if !active_step.file.is_empty() {
        stage_header = stage_header.push(
            button(text("Open in Diff").font(fonts::UI_MEDIUM).size(12.5))
                .padding([4, 10])
                .style(theme::btn_default)
                .on_press(Message::OpenTourStepInDiff {
                    file: active_step.file.clone(),
                }),
        );
    }

    let mut stage = column![stage_header].spacing(10).width(Fill);
    if !active_loc.is_empty() {
        stage = stage.push(
            text(active_loc)
                .font(fonts::MONO)
                .size(12.5)
                .color(t.sky_ink),
        );
    }
    stage = stage.push(
        text(&active_step.explanation)
            .font(fonts::PROSE)
            .size(15.5)
            .line_height(1.55)
            .color(t.ink)
            .width(Fill)
            .wrapping(text::Wrapping::WordOrGlyph),
    );

    if !active_step.excerpt.is_empty() {
        let mut diff_box = column![].spacing(1).width(Fill);
        for line in &active_step.excerpt {
            let (sign, bg, fg) = match line.kind {
                ProtoDiffLineKind::Add => ("+", Some(t.add_wash()), t.ok),
                ProtoDiffLineKind::Remove => ("−", Some(t.del_wash()), t.fail),
                ProtoDiffLineKind::Context => (" ", None, t.ink_2),
            };
            let lno = line
                .old_line
                .map(|n| format!("{n:>4}"))
                .unwrap_or_else(|| "    ".to_owned());
            let rno = line
                .new_line
                .map(|n| format!("{n:>4}"))
                .unwrap_or_else(|| "    ".to_owned());
            diff_box = diff_box.push(
                container(
                    row![
                        text(format!("{lno} {rno}"))
                            .font(fonts::MONO)
                            .size(12)
                            .color(t.ink_3),
                        text(sign).font(fonts::MONO_BOLD).size(13).color(fg),
                        text(&line.text)
                            .font(fonts::MONO)
                            .size(13)
                            .color(fg)
                            .width(Fill),
                    ]
                    .spacing(6),
                )
                .padding([1, 8])
                .width(Fill)
                .style(move |_theme: &Theme| container::Style {
                    background: bg.map(Background::Color),
                    ..Default::default()
                }),
            );
        }
        stage = stage.push(
            container(diff_box)
                .padding([6, 0])
                .width(Fill)
                .style(theme::soft_card),
        );
    }

    if forms.tour_ask_open {
        stage = stage.push(
            container(
                column![
                    text("Ask a question about this step")
                        .font(fonts::UI_SEMIBOLD)
                        .size(12.5)
                        .color(t.beak_ink),
                    row![
                        text_input(
                            "Why not handle this differently? (Enter asks)…",
                            &forms.tour_ask_draft
                        )
                        .id(TOUR_ASK_INPUT_ID)
                        .on_input(Message::TourAskDraftChanged)
                        .on_submit(Message::SubmitTourAsk)
                        .font(fonts::PROSE)
                        .size(14)
                        .padding([6, 9])
                        .width(Fill),
                        button(text("Ask").font(fonts::UI_SEMIBOLD).size(13))
                            .padding([6, 12])
                            .style(theme::btn_primary)
                            .on_press_maybe(
                                session.can_interact().then_some(Message::SubmitTourAsk)
                            ),
                        button(text("Cancel").font(fonts::UI).size(13))
                            .padding([6, 10])
                            .style(theme::btn_ghost)
                            .on_press(Message::ToggleTourAsk),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                ]
                .spacing(6)
                .width(Fill),
            )
            .padding([10, 12])
            .width(Fill)
            .style(theme::raised_card),
        );
    }

    let left_pane = container(
        scrollable(rail)
            .height(Length::Fixed(460.0))
            .style(theme::scrollable_paper),
    )
    .width(Length::Fixed(265.0))
    .padding([6, 6])
    .style(theme::soft_card);

    let right_pane = scrollable(stage)
        .height(Length::Fixed(460.0))
        .width(Fill)
        .style(theme::scrollable_paper);

    let footer = row![
        button(text("← Previous").font(fonts::UI_MEDIUM).size(13))
            .padding([5, 12])
            .style(theme::btn_default)
            .on_press_maybe((step_idx > 0).then_some(Message::StepTour(-1))),
        text(format!("Step {} of {}", step_idx + 1, report.steps.len()))
            .font(fonts::MONO)
            .size(13)
            .color(t.ink_3),
        button(text("Next →").font(fonts::UI_MEDIUM).size(13))
            .padding([5, 12])
            .style(theme::btn_default)
            .on_press_maybe((step_idx + 1 < report.steps.len()).then_some(Message::StepTour(1))),
        space::horizontal(),
        button(
            text(if forms.tour_ask_open {
                "Hide question"
            } else {
                "Ask about this step"
            })
            .font(fonts::UI_SEMIBOLD)
            .size(13),
        )
        .padding([5, 12])
        .style(theme::btn_primary)
        .on_press(Message::ToggleTourAsk),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    content
        .push(row![left_pane, right_pane].spacing(12).width(Fill))
        .push(hairline(t.rule_soft))
        .push(footer)
        .into()
}

// ---------------------------------------------------------------------------
// Command Palette (Ctrl/Cmd+K)
// ---------------------------------------------------------------------------

fn palette_body<'a>(
    session: &'a SessionState,
    sessions: &'a [SessionState],
    forms: &'a UiForms,
    t: Tokens,
    skills_only: bool,
) -> Element<'a, Message> {
    let entries = palette_entries(session, sessions, &forms.palette_query, skills_only);
    let selected_idx = if entries.is_empty() {
        0
    } else {
        forms.palette_selected.min(entries.len() - 1)
    };

    let mut list = column![].spacing(4).width(Fill);
    if entries.is_empty() {
        let empty = if skills_only {
            if session.skills.is_empty() {
                "No skills available."
            } else {
                "No matching skills."
            }
        } else {
            "No matching commands, tabs, skills, or prompts."
        };
        list = list.push(
            text(empty)
                .font(fonts::PROSE_ITALIC)
                .size(14.5)
                .color(t.ink_3),
        );
    } else {
        for (idx, entry) in entries.into_iter().enumerate() {
            let is_selected = idx == selected_idx;
            let mut head = row![
                text(entry.title)
                    .font(fonts::UI_SEMIBOLD)
                    .size(14.5)
                    .color(if is_selected { t.duck_deep_ink } else { t.ink })
                    .width(Fill),
                badge(
                    entry.category,
                    if is_selected { t.duck_soft } else { t.bg_soft },
                    if is_selected {
                        t.duck_line
                    } else {
                        t.rule_soft
                    },
                    if is_selected { t.duck_ink } else { t.ink_3 },
                    true,
                ),
            ]
            .spacing(6)
            .align_y(Alignment::Center);
            if let Some(sc) = entry.shortcut {
                head = head.push(kbd_chip(sc, is_selected, t));
            }
            let inner = column![
                head,
                text(entry.description)
                    .font(fonts::UI)
                    .size(12.5)
                    .color(if is_selected {
                        t.duck_deep_ink
                    } else {
                        t.ink_3
                    })
                    .width(Fill)
                    .wrapping(text::Wrapping::WordOrGlyph),
            ]
            .spacing(2)
            .width(Fill);

            let btn: Element<'a, Message> = if is_selected {
                button(inner)
                    .width(Fill)
                    .padding([8, 12])
                    .style(theme::btn_pill(true))
                    .on_press(Message::RunPaletteAction(entry.action))
                    .into()
            } else {
                button(inner)
                    .width(Fill)
                    .padding([8, 12])
                    .style(theme::btn_ghost)
                    .on_press(Message::RunPaletteAction(entry.action))
                    .into()
            };
            list = list.push(container(btn).id(palette_row_id(idx)));
        }
    }

    let (placeholder, hint) = if skills_only {
        ("Search skills…", "↑↓ navigate · Enter insert · Esc close")
    } else {
        (
            "Type a command, /slash args, skill, or workspace name…",
            "↑↓ navigate · Enter run · Esc close",
        )
    };
    column![
        text_input(placeholder, &forms.palette_query)
            .id(PALETTE_SEARCH_ID)
            .font(fonts::UI)
            .size(15)
            .padding([8, 12])
            .style(theme::field_input)
            .on_input(Message::PaletteQueryChanged)
            .on_submit(Message::PaletteSubmit),
        text(hint).font(fonts::MONO).size(11.5).color(t.ink_3),
        scrollable(list)
            .id(PALETTE_RESULTS_ID)
            .height(Length::Fixed(400.0))
            .style(theme::scrollable_paper),
    ]
    .spacing(8)
    .width(Fill)
    .into()
}

fn keys_body<'a>(t: Tokens) -> Element<'a, Message> {
    let shortcuts: &[(&str, &str)] = &[
        ("Enter", "Send prompt (or queue follow-up while busy)"),
        (
            "Shift+Enter / Alt+Enter",
            "Insert a new line in the composer",
        ),
        (
            "Tab / Enter",
            "Accept highlighted /command or @file#symbol suggestion",
        ),
        (
            "↑ / ↓",
            "Navigate composer suggestions or Command Palette entries",
        ),
        ("Alt+↑ / Alt+↓", "Step through workspace prompt history"),
        ("Ctrl/Cmd+K", "Open or close Command Palette"),
        ("Shift+Tab", "Toggle Plan / Edit work mode"),
        ("Ctrl+Y", "Toggle Ask / Allow approval policy"),
        (
            "Ctrl+T",
            "Cycle Field Thoughts visibility (collapsed / expanded / hidden)",
        ),
        ("Esc", "Dismiss modal/picker or interrupt an active turn"),
        ("Esc Esc", "Double-tap Escape to open Rewind checkpoints"),
        (
            "Enter (on approval)",
            "Approve once (or Redact & send on Secret Shield)",
        ),
        ("Esc (on approval)", "Deny pending approval"),
        (
            "Ctrl/Cmd + = / - / 0",
            "Zoom UI scale in, out, or reset to 100%",
        ),
    ];

    let mut list = column![].spacing(6).width(Fill);
    for (keys, desc) in shortcuts {
        list = list.push(
            container(
                row![
                    kbd_chip(keys, false, t),
                    text(*desc)
                        .font(fonts::UI)
                        .size(14)
                        .color(t.ink)
                        .width(Fill)
                        .wrapping(text::Wrapping::WordOrGlyph),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            )
            .padding([7, 10])
            .width(Fill)
            .style(theme::tool_card),
        );
    }

    scrollable(list)
        .height(Length::Fixed(440.0))
        .style(theme::scrollable_paper)
        .into()
}

// ---------------------------------------------------------------------------
// Shared Memory Notes Modal (Scope filter + multi-line editor + Markdown preview + 2-step delete)
// ---------------------------------------------------------------------------

fn memory_body<'a>(
    session: &'a SessionState,
    forms: &'a UiForms,
    highlights: &'a CodeHighlights,
    theme: &Theme,
    t: Tokens,
) -> Element<'a, Message> {
    let q = forms.memory_filter.trim().to_ascii_lowercase();
    let scope_filter = forms.memory_scope_filter;

    let filter_pills = row![
        button(text("All").font(fonts::UI_MEDIUM).size(12.5))
            .padding([3, 8])
            .style(theme::btn_pill(scope_filter == MemoryScopeFilter::All))
            .on_press(Message::SetMemoryScopeFilter(MemoryScopeFilter::All)),
        button(text("Project").font(fonts::UI_MEDIUM).size(12.5))
            .padding([3, 8])
            .style(theme::btn_pill(scope_filter == MemoryScopeFilter::Project))
            .on_press(Message::SetMemoryScopeFilter(MemoryScopeFilter::Project)),
        button(text("Global").font(fonts::UI_MEDIUM).size(12.5))
            .padding([3, 8])
            .style(theme::btn_pill(scope_filter == MemoryScopeFilter::Global))
            .on_press(Message::SetMemoryScopeFilter(MemoryScopeFilter::Global)),
    ]
    .spacing(5);

    let mut left_list = column![
        row![
            text_input("Search notes…", &forms.memory_filter)
                .font(fonts::UI)
                .size(14)
                .padding([6, 9])
                .width(Fill)
                .style(theme::field_input)
                .on_input(Message::MemoryFilterChanged),
            button(text("+ New").font(fonts::UI_SEMIBOLD).size(13.5))
                .padding([6, 10])
                .style(theme::btn_primary)
                .on_press(Message::MemoryNew),
        ]
        .spacing(6),
        filter_pills,
        text(format!("Index fill: {}%", session.memory_index_fill))
            .font(fonts::MONO)
            .size(12.5)
            .color(if session.memory_index_fill >= 80 {
                t.fail
            } else {
                t.ink_3
            }),
    ]
    .spacing(8)
    .width(Length::Fixed(248.0));

    let mut notes_col = column![].spacing(4).width(Fill);
    for (idx, note) in session.memory_notes.iter().enumerate() {
        let scope_ok = match scope_filter {
            MemoryScopeFilter::All => true,
            MemoryScopeFilter::Project => note.scope != "global",
            MemoryScopeFilter::Global => note.scope == "global",
        };
        if !scope_ok {
            continue;
        }
        if !q.is_empty()
            && !note.name.to_ascii_lowercase().contains(&q)
            && !note.description.to_ascii_lowercase().contains(&q)
        {
            continue;
        }
        let selected = forms.memory_selected == Some(idx) && !forms.memory_creating;
        notes_col = notes_col.push(
            button(
                column![
                    row![
                        text(&note.name)
                            .font(fonts::PROSE_SEMIBOLD)
                            .size(14.5)
                            .color(t.ink)
                            .width(Fill),
                        badge(&note.scope, t.bg_soft, t.rule_soft, t.ink_3, true),
                    ],
                    text(&note.description)
                        .font(fonts::UI)
                        .size(12.5)
                        .color(t.ink_3)
                        .wrapping(text::Wrapping::None),
                ]
                .spacing(2),
            )
            .width(Fill)
            .padding([7, 9])
            .style(if selected {
                theme::btn_default
            } else {
                theme::btn_ghost
            })
            .on_press(Message::MemorySelect(idx)),
        );
    }
    left_list = left_list.push(
        scrollable(notes_col)
            .height(Length::Fixed(370.0))
            .style(theme::scrollable_paper),
    );

    let editor: Element<'a, Message> = if forms.memory_creating || forms.memory_selected.is_some() {
        let can_save =
            !forms.memory_name.trim().is_empty() && !forms.memory_body.text().trim().is_empty();

        let body_surface: Element<'a, Message> = match forms.memory_editor_tab {
            MemoryEditorTab::Write => container(
                text_editor(&forms.memory_body)
                    .placeholder("Write persistent note content (Markdown supported)…")
                    .font(fonts::PROSE)
                    .size(15)
                    .padding([8, 10])
                    .height(Length::Fixed(220.0))
                    .on_action(Message::MemoryBodyAction)
                    .style(theme::composer_editor),
            )
            .padding(2)
            .width(Fill)
            .style(theme::tool_card)
            .into(),
            MemoryEditorTab::Preview => container(
                scrollable(
                    container(
                        forms
                            .memory_preview
                            .view(theme, highlights)
                            .map(Message::Markdown),
                    )
                    .padding([8, 12])
                    .width(Fill),
                )
                .height(Length::Fixed(220.0))
                .style(theme::scrollable_paper),
            )
            .width(Fill)
            .style(theme::tool_card)
            .into(),
        };

        let mut ed = column![
            row![
                text("Scope:")
                    .font(fonts::UI_MEDIUM)
                    .size(13.5)
                    .color(t.ink_2),
                button(text("project").font(fonts::MONO).size(13))
                    .padding([3, 9])
                    .style(theme::btn_pill(forms.memory_scope != "global"))
                    .on_press(Message::MemoryFieldChanged(
                        MemoryField::Scope,
                        "project".to_owned(),
                    )),
                button(text("global").font(fonts::MONO).size(13))
                    .padding([3, 9])
                    .style(theme::btn_pill(forms.memory_scope == "global"))
                    .on_press(Message::MemoryFieldChanged(
                        MemoryField::Scope,
                        "global".to_owned(),
                    )),
                space::horizontal(),
                text("Kind:")
                    .font(fonts::UI_MEDIUM)
                    .size(13.5)
                    .color(t.ink_2),
                for_kind_pill("project", &forms.memory_kind),
                for_kind_pill("user", &forms.memory_kind),
                for_kind_pill("feedback", &forms.memory_kind),
                for_kind_pill("reference", &forms.memory_kind),
            ]
            .spacing(5)
            .align_y(Alignment::Center)
            .wrap(),
            text_input("Note slug (e.g. rust-conventions)", &forms.memory_name)
                .font(fonts::MONO)
                .size(14)
                .padding([6, 9])
                .style(theme::field_input)
                .on_input(|v| Message::MemoryFieldChanged(MemoryField::Name, v)),
            text_input("One-line description", &forms.memory_description)
                .font(fonts::UI)
                .size(14)
                .padding([6, 9])
                .style(theme::field_input)
                .on_input(|v| Message::MemoryFieldChanged(MemoryField::Description, v)),
            row![
                button(text("Write").font(fonts::UI_MEDIUM).size(13))
                    .padding([3, 10])
                    .style(theme::btn_pill(
                        forms.memory_editor_tab == MemoryEditorTab::Write,
                    ))
                    .on_press(Message::SetMemoryEditorTab(MemoryEditorTab::Write)),
                button(text("Preview").font(fonts::UI_MEDIUM).size(13))
                    .padding([3, 10])
                    .style(theme::btn_pill(
                        forms.memory_editor_tab == MemoryEditorTab::Preview,
                    ))
                    .on_press(Message::SetMemoryEditorTab(MemoryEditorTab::Preview)),
            ]
            .spacing(6),
            body_surface,
        ]
        .spacing(8)
        .width(Fill);

        let mut actions = row![
            button(text("Save note").font(fonts::UI_SEMIBOLD).size(14))
                .padding([6, 14])
                .style(theme::btn_primary)
                .on_press_maybe(can_save.then_some(Message::MemorySave)),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        if let Some(prev_scope) = &forms.memory_prev_scope
            && let Some(prev_name) = &forms.memory_prev_name
        {
            if forms.memory_confirm_delete {
                actions = actions.push(
                    button(text("Confirm delete").font(fonts::UI_SEMIBOLD).size(13.5))
                        .padding([6, 12])
                        .style(theme::btn_danger)
                        .on_press(Message::MemoryDelete {
                            scope: prev_scope.clone(),
                            name: prev_name.clone(),
                        }),
                );
                actions = actions.push(
                    button(text("Cancel").font(fonts::UI_MEDIUM).size(13.5))
                        .padding([6, 10])
                        .style(theme::btn_ghost)
                        .on_press(Message::MemoryCancelDelete),
                );
            } else {
                actions = actions.push(
                    button(text("Delete").font(fonts::UI_MEDIUM).size(14))
                        .padding([6, 12])
                        .style(theme::btn_danger)
                        .on_press(Message::MemoryRequestDelete),
                );
            }
        }
        ed = ed.push(actions);
        ed.into()
    } else {
        container(
            text("Select a note to inspect or edit, or click + New to create one.")
                .font(fonts::PROSE_ITALIC)
                .size(15.5)
                .color(t.ink_3),
        )
        .width(Fill)
        .height(Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .into()
    };

    row![left_list, editor].spacing(16).width(Fill).into()
}

fn for_kind_pill<'a>(kind: &'a str, active: &str) -> Element<'a, Message> {
    button(text(kind).font(fonts::MONO).size(12.5))
        .padding([2, 8])
        .style(theme::btn_pill(active == kind))
        .on_press(Message::MemoryFieldChanged(
            MemoryField::Kind,
            kind.to_owned(),
        ))
        .into()
}

// ---------------------------------------------------------------------------
// Settings, MCP & Hooks Modal (2-column sections, Paths, Bundles, MCP OAuth/logs, Hooks, Zoom)
// ---------------------------------------------------------------------------

fn settings_body<'a>(
    session: &'a SessionState,
    forms: &'a UiForms,
    theme_pref: ThemePreference,
    ui_scale: f32,
    t: Tokens,
) -> Element<'a, Message> {
    let q = forms.settings_query.trim().to_ascii_lowercase();
    let scope = forms.settings_scope();
    let active_sec = forms.settings_section;

    // Left navigation column.
    let mut nav = column![].spacing(4).width(Length::Fixed(190.0));
    for sec in SettingsSection::ALL {
        let selected = q.is_empty() && sec == active_sec;
        nav = nav.push(
            button(
                text(sec.label())
                    .font(if selected {
                        fonts::UI_SEMIBOLD
                    } else {
                        fonts::UI_MEDIUM
                    })
                    .size(14),
            )
            .width(Fill)
            .padding([7, 10])
            .style(if selected {
                theme::btn_default
            } else {
                theme::btn_ghost
            })
            .on_press(Message::SetSettingsSection(sec)),
        );
    }

    nav = nav.push(space::vertical().height(10));
    nav = nav.push(hairline(t.rule_soft));
    nav = nav.push(kicker("WRITE LAYER", t.ink_3));
    nav = nav.push(
        row![
            button(text("User").font(fonts::UI_MEDIUM).size(13))
                .padding([4, 10])
                .style(theme::btn_pill(scope == WriteScope::User))
                .on_press(Message::SettingsScopeChanged(WriteScope::User)),
            button(text("Project").font(fonts::UI_MEDIUM).size(13))
                .padding([4, 10])
                .style(theme::btn_pill(scope == WriteScope::Project))
                .on_press(Message::SettingsScopeChanged(WriteScope::Project)),
        ]
        .spacing(6),
    );
    nav = nav.push(
        button(
            row![
                icons::refresh(12.0, Some(t.ink_2)),
                text("Reload config").font(fonts::UI_MEDIUM).size(13.5),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .width(Fill)
        .padding([6, 10])
        .style(theme::btn_default)
        .on_press(Message::ReloadConfig),
    );

    // Right pane: global search bar + section content.
    let search_bar = text_input(
        "Search settings, MCP servers, or hooks…",
        &forms.settings_query,
    )
    .font(fonts::UI)
    .size(14)
    .padding([7, 10])
    .width(Fill)
    .style(theme::field_input)
    .on_input(Message::SettingsQueryChanged);

    let mut content = column![].spacing(10).width(Fill);

    if let Some(info) = &session.info {
        let matches_mcp = |mcp: &&crate::appinfo::McpRow| {
            q.is_empty()
                || "mcp server".contains(&q)
                || [&mcp.id, &mcp.description, &mcp.target]
                    .iter()
                    .any(|value| value.to_ascii_lowercase().contains(&q))
        };
        let matches_hook = |hook: &&crate::appinfo::HookRow| {
            q.is_empty()
                || "hook".contains(&q)
                || [&hook.id, &hook.description]
                    .iter()
                    .any(|value| value.to_ascii_lowercase().contains(&q))
        };
        let extensions_match = info.mcp.iter().any(|mcp| matches_mcp(&mcp))
            || info.hooks.iter().any(|hook| matches_hook(&hook));
        if !q.is_empty() {
            content = content.push(kicker("MATCHING SETTINGS", t.sky_ink));
            let mut found = 0usize;
            for row_item in info.settings.iter().filter(|s| {
                s.key.to_ascii_lowercase().contains(&q)
                    || s.description.to_ascii_lowercase().contains(&q)
            }) {
                found += 1;
                content = content.push(setting_row_card(row_item, forms, t));
            }
            if found == 0 && !extensions_match {
                content = content.push(
                    text("No settings match your filter.")
                        .font(fonts::PROSE_ITALIC)
                        .size(14.5)
                        .color(t.ink_3),
                );
            }
        }
        if q.is_empty() || extensions_match {
            match if q.is_empty() {
                active_sec
            } else {
                SettingsSection::Extensions
            } {
                SettingsSection::Paths => {
                    content = content.push(kicker("RESOLVED PATHS", t.sky_ink));
                    let p = &info.paths;
                    let mut path_rows: Vec<(&str, &str)> = Vec::new();
                    if let Some(def) = &p.defaults {
                        path_rows.push(("Defaults bundle", def.as_str()));
                    }
                    path_rows.extend([
                        ("System config", p.system.as_str()),
                        ("User config", p.user_config.as_str()),
                        ("User data", p.user_data.as_str()),
                        ("User cache", p.user_cache.as_str()),
                        ("Project (.quack)", p.project.as_str()),
                        ("Global memory", p.memory_global.as_str()),
                        ("Project memory", p.memory_project.as_str()),
                        ("Sessions root", p.sessions_root.as_str()),
                        ("Project sessions", p.sessions_project.as_str()),
                    ]);
                    for (label, path) in path_rows {
                        let copy_val = path.to_owned();
                        content = content.push(
                            container(
                                row![
                                    text(label)
                                        .font(fonts::UI_MEDIUM)
                                        .size(13.5)
                                        .color(t.ink_2)
                                        .width(Length::Fixed(130.0)),
                                    text(path)
                                        .font(fonts::MONO)
                                        .size(13)
                                        .color(t.ink)
                                        .width(Fill)
                                        .wrapping(text::Wrapping::None),
                                    button(text("Copy").font(fonts::UI).size(12.5))
                                        .padding([2, 8])
                                        .style(theme::btn_ghost)
                                        .on_press(Message::CopyText(
                                            copy_val,
                                            format!("Copied {label}"),
                                        )),
                                ]
                                .spacing(8)
                                .align_y(Alignment::Center),
                            )
                            .padding([6, 10])
                            .width(Fill)
                            .style(theme::tool_card),
                        );
                    }

                    content = content.push(kicker(
                        format!("CONFIG LAYERS (PROJECT TRUST: {})", info.project_status),
                        t.ink_3,
                    ));
                    for layer in &info.layers {
                        content = content.push(
                            row![
                                badge(&layer.layer, t.bg_soft, t.rule_soft, t.ink_2, true),
                                text(&layer.status).font(fonts::MONO).size(13).color(t.ink),
                                space::horizontal(),
                                text(layer.file.as_deref().unwrap_or(""))
                                    .font(fonts::MONO)
                                    .size(12.5)
                                    .color(t.ink_3),
                            ]
                            .spacing(8)
                            .align_y(Alignment::Center),
                        );
                    }

                    content =
                        push_section_settings(content, info, SettingsSection::Paths, forms, t);
                }

                SettingsSection::Models => {
                    content = content.push(
                        row![
                            button(
                                text("Open Models & Roles…")
                                    .font(fonts::UI_MEDIUM)
                                    .size(13.5)
                            )
                            .padding([5, 11])
                            .style(theme::btn_default)
                            .on_press(Message::OpenModal(ModalKind::Models)),
                            button(text("Open Profiles…").font(fonts::UI_MEDIUM).size(13.5))
                                .padding([5, 11])
                                .style(theme::btn_default)
                                .on_press(Message::OpenModal(ModalKind::Profiles)),
                        ]
                        .spacing(8),
                    );
                    content =
                        push_section_settings(content, info, SettingsSection::Models, forms, t);
                }

                SettingsSection::Agent => {
                    content =
                        push_section_settings(content, info, SettingsSection::Agent, forms, t);
                }

                SettingsSection::Network => {
                    content = content.push(
                        row![
                            button(
                                text("Open Network Boundary & Secret Shield…")
                                    .font(fonts::UI_MEDIUM)
                                    .size(13.5)
                            )
                            .padding([5, 11])
                            .style(theme::btn_default)
                            .on_press(Message::OpenModal(ModalKind::Egress)),
                            button(text("Check for updates").font(fonts::UI_MEDIUM).size(13.5))
                                .padding([5, 11])
                                .style(theme::btn_default)
                                .on_press(Message::CheckUpdates),
                        ]
                        .spacing(8),
                    );
                    if let Some(status) = &session.update_status {
                        content =
                            content.push(text(status).font(fonts::UI).size(13).color(t.ink_2));
                    }
                    content =
                        push_section_settings(content, info, SettingsSection::Network, forms, t);
                }

                SettingsSection::Security => {
                    content = content.push(
                        container(
                            row![
                                column![
                                    kicker("OS SANDBOX", t.sky_ink),
                                    text(format!(
                                        "Mode: {} · {}",
                                        info.sandbox.mode, info.sandbox.status_detail
                                    ))
                                    .font(fonts::MONO)
                                    .size(13.5)
                                    .color(t.ink),
                                ]
                                .spacing(3)
                                .width(Fill),
                                button(
                                    text(if session.sandbox_off {
                                        "Re-enable sandbox"
                                    } else {
                                        "Disable for session"
                                    })
                                    .font(fonts::UI_MEDIUM)
                                    .size(13),
                                )
                                .padding([5, 10])
                                .style(theme::btn_default)
                                .on_press_maybe(
                                    (!info.sandbox.locked).then_some(Message::ToggleSandbox)
                                ),
                            ]
                            .align_y(Alignment::Center),
                        )
                        .padding([9, 12])
                        .width(Fill)
                        .style(theme::tool_card),
                    );

                    if !info.bundles.is_empty() {
                        content = content.push(kicker("INSTALLED BUNDLES", t.sky_ink));
                        for b in &info.bundles {
                            let bid = b.id.clone();
                            content = content.push(
                                container(
                                    row![
                                        column![
                                            row![
                                                text(&b.id)
                                                    .font(fonts::MONO_BOLD)
                                                    .size(14)
                                                    .color(t.ink),
                                                badge(
                                                    &b.layer,
                                                    t.bg_soft,
                                                    t.rule_soft,
                                                    t.ink_3,
                                                    true
                                                ),
                                            ]
                                            .spacing(6),
                                            text(&b.contents)
                                                .font(fonts::UI)
                                                .size(13)
                                                .color(t.ink_3),
                                        ]
                                        .width(Fill),
                                        toggler(b.enabled).on_toggle(move |next| {
                                            Message::ToggleBundle {
                                                id: bid.clone(),
                                                enable: next,
                                            }
                                        }),
                                    ]
                                    .align_y(Alignment::Center),
                                )
                                .padding([7, 10])
                                .width(Fill)
                                .style(theme::tool_card),
                            );
                        }
                    }

                    if !info.rules.is_empty() {
                        content = content.push(kicker("PERMISSION RULES", t.ink_3));
                        for rule in &info.rules {
                            let (bg, border, fg) = match rule.list.as_str() {
                                "deny" => (t.fail_soft, t.fail, t.fail),
                                "allow" => (t.ok_soft, t.ok, t.ok),
                                _ => (t.duck_soft, t.duck_line, t.duck_ink),
                            };
                            content = content.push(
                                row![
                                    badge(&rule.list, bg, border, fg, true),
                                    text(&rule.rule).font(fonts::MONO).size(13.5).color(t.ink),
                                ]
                                .spacing(8)
                                .align_y(Alignment::Center),
                            );
                        }
                    }

                    content =
                        push_section_settings(content, info, SettingsSection::Security, forms, t);
                }

                SettingsSection::Extensions => {
                    // MCP servers (merged with live session.mcp_servers).
                    content = content.push(
                        row![
                            kicker("MCP SERVERS", t.sky_ink),
                            space::horizontal(),
                            button(
                                text(if forms.show_add_mcp {
                                    "Cancel"
                                } else {
                                    "+ Add custom server"
                                })
                                .font(fonts::UI_MEDIUM)
                                .size(13),
                            )
                            .padding([4, 10])
                            .style(theme::btn_primary)
                            .on_press(Message::ToggleAddMcpForm),
                        ]
                        .align_y(Alignment::Center),
                    );

                    if let Some(id) = &forms.mcp_edit_loading {
                        content = content.push(
                            text(format!("Loading {id}…"))
                                .font(fonts::UI)
                                .size(13)
                                .color(t.ink_2),
                        );
                    }
                    if forms.show_add_mcp {
                        content = content.push(render_add_mcp_form(forms, t));
                    } else if let Some(error) = &forms.mcp_error {
                        content = content.push(text(error).font(fonts::UI).size(13).color(t.fail));
                    }

                    for mcp in info.mcp.iter().filter(matches_mcp) {
                        let live = session.mcp_servers.iter().find(|s| s.id == mcp.id);
                        let id = mcp.id.clone();
                        let id_restart = mcp.id.clone();
                        let id_log = mcp.id.clone();
                        let id_caps = mcp.id.clone();
                        let log_open = forms.expanded_mcp_logs.contains(&mcp.id);
                        let caps_open = forms.expanded_mcp_caps.contains(&mcp.id);
                        let mcp_sign_key = format!("mcp:{}", mcp.id);
                        let is_signing = session
                            .signing_in
                            .as_ref()
                            .is_some_and(|s| s.id == mcp_sign_key);
                        let sign_err = session
                            .sign_in_error
                            .as_ref()
                            .filter(|(sid, _)| *sid == mcp_sign_key)
                            .map(|(_, err)| err.as_str());
                        let state_badge = match live.map(|l| l.state) {
                            Some(McpServerState::Ready) => {
                                badge("ready", t.ok_soft, t.ok, t.ok, true)
                            }
                            Some(McpServerState::Starting) => {
                                badge("starting", t.duck_soft, t.duck_line, t.duck_ink, true)
                            }
                            Some(McpServerState::Failed) => {
                                badge("failed", t.fail_soft, t.fail, t.fail, true)
                            }
                            _ => badge(&mcp.state, t.bg_soft, t.rule_soft, t.ink_2, true),
                        };

                        let mut actions = row![].spacing(5).align_y(Alignment::Center);
                        if mcp.oauth {
                            if is_signing {
                                if let Some(u) =
                                    session.signing_in.as_ref().and_then(|s| s.url.clone())
                                {
                                    actions = actions.push(
                                        button(text("Open link").font(fonts::UI_MEDIUM).size(12.5))
                                            .padding([3, 8])
                                            .style(theme::btn_primary)
                                            .on_press(Message::OpenExternalUrl(u)),
                                    );
                                }
                                actions = actions.push(
                                    button(text("Cancel").font(fonts::UI_MEDIUM).size(12.5))
                                        .padding([3, 8])
                                        .style(theme::btn_danger)
                                        .on_press(Message::CancelMcpLogin),
                                );
                            } else {
                                let lid = mcp.id.clone();
                                let lout = mcp.id.clone();
                                actions = actions.push(
                                    button(text("Sign in").font(fonts::UI_MEDIUM).size(12.5))
                                        .padding([3, 8])
                                        .style(theme::btn_primary)
                                        .on_press(Message::McpLogin(lid)),
                                );
                                actions = actions.push(
                                    button(text("Sign out").font(fonts::UI).size(12.5))
                                        .padding([3, 8])
                                        .style(theme::btn_ghost)
                                        .on_press(Message::McpLogout(lout)),
                                );
                            }
                        }
                        if mcp.enabled {
                            actions = actions.push(
                                button(text("Restart").font(fonts::UI_MEDIUM).size(12.5))
                                    .padding([3, 8])
                                    .style(theme::btn_default)
                                    .on_press(Message::RestartMcp(id_restart)),
                            );
                        }
                        if live.is_some_and(|l| {
                            !l.tools.is_empty() || !l.prompts.is_empty() || !l.resources.is_empty()
                        }) {
                            actions = actions.push(
                                button(
                                    text(if caps_open { "Hide tools" } else { "Details" })
                                        .font(fonts::MONO)
                                        .size(12),
                                )
                                .padding([3, 7])
                                .style(theme::btn_ghost)
                                .on_press(Message::ToggleMcpCaps(id_caps)),
                            );
                        }
                        if live.is_some_and(|l| !l.log.is_empty()) {
                            actions = actions.push(
                                button(
                                    text(if log_open { "Hide log" } else { "Logs" })
                                        .font(fonts::MONO)
                                        .size(12),
                                )
                                .padding([3, 7])
                                .style(theme::btn_ghost)
                                .on_press(Message::ToggleMcpLog(id_log)),
                            );
                        }
                        if matches!(mcp.layer.as_str(), "user" | "project")
                            && !mcp.blocked_by_policy
                        {
                            actions = actions.push(
                                button(text("Edit").font(fonts::UI_MEDIUM).size(12.5))
                                    .padding([3, 8])
                                    .style(theme::btn_default)
                                    .on_press(Message::EditMcp(mcp.id.clone())),
                            );
                        }
                        actions = actions.push(
                            button(
                                text(if mcp.enabled { "Disable" } else { "Enable" })
                                    .font(fonts::UI_MEDIUM)
                                    .size(12.5),
                            )
                            .padding([3, 8])
                            .style(theme::btn_default)
                            .on_press_maybe(mcp.can_toggle.then_some(Message::ToggleMcp {
                                id,
                                enable: !mcp.enabled,
                            })),
                        );

                        let mut badges_row = row![
                            text(&mcp.id).font(fonts::MONO_BOLD).size(14).color(t.ink),
                            state_badge,
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center);
                        if let Some(tr) = &mcp.transport {
                            badges_row =
                                badges_row.push(badge(tr, t.bg_soft, t.rule_soft, t.ink_3, true));
                        }
                        if live.is_some_and(|l| l.deferred) {
                            badges_row = badges_row
                                .push(badge("deferred", t.sky_soft, t.sky, t.sky_ink, true));
                        }

                        let mut card_col = column![
                            row![
                                column![
                                    badges_row,
                                    text(&mcp.target)
                                        .font(fonts::MONO)
                                        .size(12.5)
                                        .color(t.ink_3)
                                        .wrapping(text::Wrapping::WordOrGlyph),
                                ]
                                .spacing(2)
                                .width(Fill),
                                actions,
                            ]
                            .spacing(8)
                            .align_y(Alignment::Center),
                        ]
                        .spacing(5);

                        if is_signing {
                            card_col = card_col.push(
                                text("Waiting for browser OAuth sign-in…")
                                    .font(fonts::UI)
                                    .size(12.5)
                                    .color(t.duck_ink),
                            );
                        }
                        if let Some(err) = sign_err {
                            card_col = card_col.push(
                                text(format!("Sign-in failed: {err}"))
                                    .font(fonts::MONO)
                                    .size(12.5)
                                    .color(t.fail),
                            );
                        }

                        if let Some(l) = live {
                            let counts = format!(
                                "{} tools · {} prompts · {} resources (~{} tok)",
                                l.tools.len(),
                                l.prompts.len(),
                                l.resources.len(),
                                compact_tokens(u64::from(l.tool_tokens))
                            );
                            card_col = card_col
                                .push(text(counts).font(fonts::MONO).size(12).color(t.ink_2));
                            if !l.error.is_empty() {
                                card_col = card_col.push(
                                    text(&l.error)
                                        .font(fonts::MONO)
                                        .size(12.5)
                                        .color(t.fail)
                                        .wrapping(text::Wrapping::WordOrGlyph),
                                );
                            }
                            if caps_open {
                                let mut cap_col = column![].spacing(4).width(Fill);
                                if !l.tools.is_empty() {
                                    cap_col = cap_col.push(
                                        text(format!("Tools: {}", l.tools.join(", ")))
                                            .font(fonts::MONO)
                                            .size(12)
                                            .color(t.ink_2)
                                            .width(Fill)
                                            .wrapping(text::Wrapping::WordOrGlyph),
                                    );
                                }
                                if !l.prompts.is_empty() {
                                    cap_col = cap_col.push(
                                        text(format!("Prompts: {}", l.prompts.join(", ")))
                                            .font(fonts::MONO)
                                            .size(12)
                                            .color(t.sky_ink)
                                            .width(Fill)
                                            .wrapping(text::Wrapping::WordOrGlyph),
                                    );
                                }
                                if !l.resources.is_empty() {
                                    cap_col = cap_col.push(
                                        text(format!("Resources: {}", l.resources.join(", ")))
                                            .font(fonts::MONO)
                                            .size(12)
                                            .color(t.ink_3)
                                            .width(Fill)
                                            .wrapping(text::Wrapping::WordOrGlyph),
                                    );
                                }
                                card_col = card_col.push(
                                    container(cap_col)
                                        .padding([6, 8])
                                        .width(Fill)
                                        .style(theme::soft_card),
                                );
                            }
                            if log_open && !l.log.is_empty() {
                                card_col = card_col.push(
                                    container(
                                        text(l.log.join("\n"))
                                            .font(fonts::MONO)
                                            .size(12.5)
                                            .color(t.term_text)
                                            .width(Fill)
                                            .wrapping(text::Wrapping::WordOrGlyph),
                                    )
                                    .padding([6, 8])
                                    .width(Fill)
                                    .style(theme::terminal_box),
                                );
                            }
                        }

                        content = content.push(
                            container(card_col)
                                .padding([8, 10])
                                .width(Fill)
                                .style(theme::tool_card),
                        );
                    }

                    // Lifecycle Hooks.
                    content = content.push(hairline(t.rule_soft));
                    content = content.push(kicker("LIFECYCLE HOOKS", t.sky_ink));

                    if let Some((hid, hpath)) = &session.hook_payload_choice {
                        let hid_keep = hid.clone();
                        let hid_rep = hid.clone();
                        content = content.push(
                            container(
                                column![
                                    text(format!(
                                        "Hook '{hid}' already has a script payload at {hpath}."
                                    ))
                                    .font(fonts::UI_SEMIBOLD)
                                    .size(14)
                                    .color(t.duck_ink),
                                    row![
                                        button(
                                            text("Keep existing").font(fonts::UI_MEDIUM).size(13)
                                        )
                                        .padding([4, 10])
                                        .style(theme::btn_default)
                                        .on_press(
                                            Message::EnableHook {
                                                id: hid_keep,
                                                replace_payload: Some(false),
                                            }
                                        ),
                                        button(
                                            text("Replace payload")
                                                .font(fonts::UI_SEMIBOLD)
                                                .size(13)
                                        )
                                        .padding([4, 10])
                                        .style(theme::btn_primary)
                                        .on_press(
                                            Message::EnableHook {
                                                id: hid_rep,
                                                replace_payload: Some(true),
                                            }
                                        ),
                                    ]
                                    .spacing(8),
                                ]
                                .spacing(6),
                            )
                            .padding([8, 10])
                            .width(Fill)
                            .style(theme::notice_box(NoticeTone::Warn)),
                        );
                    }

                    if info.hooks.is_empty() {
                        content = content.push(
                            text("No hooks configured in hooks.d/.")
                                .font(fonts::PROSE_ITALIC)
                                .size(14)
                                .color(t.ink_3),
                        );
                    } else {
                        for hook in info.hooks.iter().filter(matches_hook) {
                            let hid = hook.id.clone();
                            let hid_cfg = hook.id.clone();
                            let mut h_badges = row![
                                text(&hook.id).font(fonts::MONO_BOLD).size(14).color(t.ink),
                                badge(
                                    &hook.state,
                                    if hook.enabled { t.ok_soft } else { t.bg_soft },
                                    if hook.enabled { t.ok } else { t.rule_soft },
                                    if hook.enabled { t.ok } else { t.ink_3 },
                                    true,
                                ),
                            ]
                            .spacing(6)
                            .align_y(Alignment::Center);
                            if let Some(ev) = &hook.event {
                                h_badges =
                                    h_badges.push(badge(ev, t.sky_soft, t.sky, t.sky_ink, true));
                            }
                            if hook.connections_count > 0 {
                                h_badges = h_badges.push(badge(
                                    format!("{} conn", hook.connections_count),
                                    t.bg_soft,
                                    t.rule_soft,
                                    t.ink_2,
                                    true,
                                ));
                            }

                            let mut h_actions = row![].spacing(6).align_y(Alignment::Center);
                            if hook.has_setup {
                                h_actions = h_actions.push(
                                    button(text("Configure…").font(fonts::UI_MEDIUM).size(12.5))
                                        .padding([4, 9])
                                        .style(theme::btn_default)
                                        .on_press(Message::OpenHookSetup(hid_cfg)),
                                );
                            }
                            if hook.can_toggle {
                                if hook.enabled {
                                    h_actions = h_actions.push(
                                        button(text("Disable").font(fonts::UI_MEDIUM).size(12.5))
                                            .padding([4, 9])
                                            .style(theme::btn_default)
                                            .on_press(Message::DisableHook(hid)),
                                    );
                                } else {
                                    h_actions = h_actions.push(
                                        button(text("Enable").font(fonts::UI_SEMIBOLD).size(12.5))
                                            .padding([4, 10])
                                            .style(theme::btn_primary)
                                            .on_press(Message::EnableHook {
                                                id: hid,
                                                replace_payload: None,
                                            }),
                                    );
                                }
                            }

                            content = content.push(
                                container(
                                    row![
                                        column![
                                            h_badges,
                                            if !hook.description.is_empty() {
                                                text(&hook.description)
                                                    .font(fonts::UI)
                                                    .size(13)
                                                    .color(t.ink_2)
                                            } else {
                                                text(&hook.detail)
                                                    .font(fonts::MONO)
                                                    .size(12.5)
                                                    .color(t.ink_3)
                                            },
                                        ]
                                        .spacing(2)
                                        .width(Fill),
                                        h_actions,
                                    ]
                                    .spacing(8)
                                    .align_y(Alignment::Center),
                                )
                                .padding([8, 10])
                                .width(Fill)
                                .style(theme::tool_card),
                            );
                        }
                    }

                    if !session.hook_runs.is_empty() {
                        content = content.push(kicker("RECENT HOOK RUNS", t.ink_3));
                        for run in session.hook_runs.iter().rev().take(8) {
                            let mut run_row = row![
                                text(&run.id).font(fonts::MONO_MEDIUM).size(13).color(t.ink),
                                badge(&run.on, t.bg_soft, t.rule_soft, t.ink_2, true),
                                badge(&run.outcome, t.sky_soft, t.sky, t.sky_ink, true),
                                text(format!("{}ms", run.ms))
                                    .font(fonts::MONO)
                                    .size(12.5)
                                    .color(t.ink_3),
                            ]
                            .spacing(6)
                            .align_y(Alignment::Center);
                            if run.context_tokens > 0 {
                                run_row = run_row.push(badge(
                                    format!("+{} tok", run.context_tokens),
                                    t.duck_soft,
                                    t.duck_line,
                                    t.duck_ink,
                                    true,
                                ));
                            }
                            run_row = run_row.push(
                                text(run.message.as_deref().unwrap_or(""))
                                    .font(fonts::UI)
                                    .size(13)
                                    .color(t.ink_2)
                                    .width(Fill)
                                    .wrapping(text::Wrapping::WordOrGlyph),
                            );
                            content = content.push(run_row);
                        }
                    }

                    if q.is_empty() {
                        content = push_section_settings(
                            content,
                            info,
                            SettingsSection::Extensions,
                            forms,
                            t,
                        );
                    }
                }

                SettingsSection::Interface => {
                    let scale_pct = (ui_scale * 100.0).round() as u32;
                    content = content.push(
                        container(
                            column![
                                kicker("DISPLAY & APPEARANCE", t.sky_ink),
                                row![
                                    column![
                                        text("UI text scale (Ctrl/Cmd + = / - / 0)")
                                            .font(fonts::UI_SEMIBOLD)
                                            .size(14)
                                            .color(t.ink),
                                        text(
                                            "Scales typography and spacing across the whole window."
                                        )
                                        .font(fonts::UI)
                                        .size(13)
                                        .color(t.ink_3),
                                    ]
                                    .width(Fill),
                                    button(text("A−").font(fonts::UI_SEMIBOLD).size(13.5))
                                        .padding([4, 10])
                                        .style(theme::btn_default)
                                        .on_press(Message::AdjustUiScale(-0.05)),
                                    button(
                                        text(format!("{scale_pct}%"))
                                            .font(fonts::MONO_BOLD)
                                            .size(13.5)
                                    )
                                    .padding([4, 10])
                                    .style(theme::btn_ghost)
                                    .on_press(Message::ResetUiScale),
                                    button(text("A+").font(fonts::UI_SEMIBOLD).size(13.5))
                                        .padding([4, 10])
                                        .style(theme::btn_default)
                                        .on_press(Message::AdjustUiScale(0.05)),
                                ]
                                .spacing(6)
                                .align_y(Alignment::Center),
                                hairline(t.rule_soft),
                                row![
                                    text("Survey theme")
                                        .font(fonts::UI_SEMIBOLD)
                                        .size(14)
                                        .color(t.ink)
                                        .width(Fill),
                                    button(text("Auto").font(fonts::UI_MEDIUM).size(13.5))
                                        .padding([4, 11])
                                        .style(theme::btn_pill(
                                            theme_pref == ThemePreference::System,
                                        ))
                                        .on_press(Message::SetTheme(ThemePreference::System)),
                                    button(text("Day Survey").font(fonts::UI_MEDIUM).size(13.5))
                                        .padding([4, 11])
                                        .style(theme::btn_pill(
                                            theme_pref == ThemePreference::Light,
                                        ))
                                        .on_press(Message::SetTheme(ThemePreference::Light)),
                                    button(text("Night Survey").font(fonts::UI_MEDIUM).size(13.5))
                                        .padding([4, 11])
                                        .style(
                                            theme::btn_pill(theme_pref == ThemePreference::Dark,)
                                        )
                                        .on_press(Message::SetTheme(ThemePreference::Dark)),
                                ]
                                .spacing(6)
                                .align_y(Alignment::Center),
                            ]
                            .spacing(10),
                        )
                        .padding([10, 12])
                        .width(Fill)
                        .style(theme::tool_card),
                    );
                    content =
                        push_section_settings(content, info, SettingsSection::Interface, forms, t);
                }
            }
        }
    }

    let right_pane = column![
        search_bar,
        scrollable(content)
            .height(Length::Fixed(430.0))
            .style(theme::scrollable_paper),
    ]
    .spacing(10)
    .width(Fill);

    row![nav, right_pane].spacing(16).width(Fill).into()
}

fn push_section_settings<'a>(
    mut col: iced::widget::Column<'a, Message>,
    info: &'a AppInfo,
    section: SettingsSection,
    forms: &'a UiForms,
    t: Tokens,
) -> iced::widget::Column<'a, Message> {
    let rows: Vec<_> = info
        .settings
        .iter()
        .filter(|s| classify_setting_section(&s.key) == section)
        .collect();
    if !rows.is_empty() {
        col = col.push(kicker("TOML SETTINGS", t.ink_3));
        for row_item in rows {
            col = col.push(setting_row_card(row_item, forms, t));
        }
    }
    col
}

fn setting_row_card<'a>(
    setting: &'a SettingRowView,
    forms: &'a UiForms,
    t: Tokens,
) -> Element<'a, Message> {
    let key = &setting.key;
    let editable = !setting.locked;
    let draft = forms.settings_drafts.get(key);
    let mut card = column![
        row![
            text(key).font(fonts::MONO_MEDIUM).size(13.5).color(t.ink),
            badge(&setting.origin, t.bg_soft, t.rule_soft, t.ink_3, true),
            space::horizontal(),
            button(text("Reset").font(fonts::UI).size(12.5))
                .padding([3, 8])
                .style(theme::btn_ghost)
                .on_press_maybe(editable.then(|| Message::SettingsSaveValue {
                    key: key.clone(),
                    value: "null".to_owned()
                })),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
        text(&setting.description)
            .font(fonts::UI)
            .size(13)
            .color(t.ink_3),
    ]
    .spacing(5);
    if setting.is_bool {
        card = card.push(
            toggler(setting.value == "true").on_toggle_maybe(editable.then_some(move |next| {
                Message::SettingsToggleBool {
                    key: key.clone(),
                    next,
                }
            })),
        );
    } else {
        match &setting.control {
            SettingControl::Choice { selected, options } if editable => {
                card = card.push(
                    pick_list(options.as_slice(), Some(selected), move |value: String| {
                        Message::SettingsSaveValue {
                            key: key.clone(),
                            value: toml::Value::String(value).to_string(),
                        }
                    })
                    .font(fonts::MONO)
                    .text_size(13),
                );
            }
            SettingControl::List(items) => {
                if !items.is_empty() {
                    let mut chips = row![].spacing(5);
                    for item in items {
                        chips = chips.push(
                            button(
                                row![
                                    text(item)
                                        .font(fonts::MONO)
                                        .size(12.5)
                                        .wrapping(text::Wrapping::WordOrGlyph),
                                    icons::close(10.0, Some(t.ink_3)),
                                ]
                                .spacing(5)
                                .align_y(Alignment::Center),
                            )
                            .padding([3, 7])
                            .style(theme::btn_default)
                            .on_press_maybe(editable.then(|| Message::SettingsListRemove {
                                key: key.clone(),
                                item: item.clone(),
                            })),
                        );
                    }
                    card = card.push(chips.wrap());
                }
                if editable {
                    let value = draft.map(String::as_str).unwrap_or_default();
                    let add = Message::SettingsListAdd(key.clone());
                    card = card.push(
                        row![
                            text_input("Add an item…", value)
                                .font(fonts::MONO)
                                .size(13)
                                .padding([5, 8])
                                .style(theme::field_input)
                                .on_input(move |value| Message::SettingsDraftChanged(
                                    key.clone(),
                                    value
                                ))
                                .on_submit(add.clone()),
                            button(text("Add").font(fonts::UI_MEDIUM).size(13))
                                .padding([5, 8])
                                .style(theme::btn_default)
                                .on_press_maybe((!value.trim().is_empty()).then_some(add)),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center),
                    );
                }
            }
            control => {
                let original = match control {
                    SettingControl::Folder(value) | SettingControl::Text(value) => value,
                    _ => &setting.value,
                };
                let value = draft.unwrap_or(original);
                let mut entry = row![
                    text_input("", value)
                        .font(fonts::MONO)
                        .size(13)
                        .padding([5, 8])
                        .style(theme::field_input)
                        .on_input_maybe(editable.then_some(move |value| {
                            Message::SettingsDraftChanged(key.clone(), value)
                        }))
                        .on_submit(Message::SettingsSaveRow(key.clone()))
                ]
                .spacing(6)
                .align_y(Alignment::Center);
                if matches!(control, SettingControl::Folder(_)) {
                    entry = entry.push(
                        button(text("Browse…").font(fonts::UI).size(13))
                            .padding([5, 8])
                            .style(theme::btn_default)
                            .on_press_maybe(editable.then(|| Message::SettingsBrowse {
                                key: key.clone(),
                                path: value.clone(),
                            })),
                    );
                }
                entry = entry.push(
                    button(text("Save").font(fonts::UI_MEDIUM).size(13))
                        .padding([5, 8])
                        .style(theme::btn_default)
                        .on_press_maybe(
                            (editable && draft.is_some())
                                .then(|| Message::SettingsSaveRow(key.clone())),
                        ),
                );
                card = card.push(entry);
            }
        }
    }
    container(card)
        .padding([8, 10])
        .width(Fill)
        .style(theme::tool_card)
        .into()
}

fn render_add_mcp_form<'a>(forms: &'a UiForms, t: Tokens) -> Element<'a, Message> {
    let editing = forms.mcp_edit_scope.is_some();
    let can_save = !forms.mcp_saving
        && !forms.mcp_id.trim().is_empty()
        && if forms.mcp_http {
            !forms.mcp_url.trim().is_empty()
        } else {
            !forms.mcp_cmd.trim().is_empty()
        };

    let mut form = column![
        row![
            text("Transport:")
                .font(fonts::UI_MEDIUM)
                .size(13.5)
                .color(t.ink_2),
            button(text("stdio (command)").font(fonts::MONO).size(13))
                .padding([3, 9])
                .style(theme::btn_pill(!forms.mcp_http))
                .on_press_maybe((!editing).then_some(Message::McpFormHttp(false))),
            button(text("http (remote URL)").font(fonts::MONO).size(13))
                .padding([3, 9])
                .style(theme::btn_pill(forms.mcp_http))
                .on_press_maybe((!editing).then_some(Message::McpFormHttp(true))),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
        row![
            text_input("Server id (e.g. github)", &forms.mcp_id)
                .font(fonts::MONO)
                .size(13.5)
                .padding([6, 9])
                .width(Length::Fixed(180.0))
                .style(theme::field_input)
                .on_input_maybe((!editing).then_some(Message::McpFormId)),
            text_input("Description (optional)", &forms.mcp_desc)
                .font(fonts::UI)
                .size(13.5)
                .padding([6, 9])
                .width(Fill)
                .style(theme::field_input)
                .on_input(Message::McpFormDesc),
        ]
        .spacing(6),
    ]
    .spacing(7);

    if forms.mcp_http {
        form = form.push(
            text_input("https://mcp.example.com/mcp", &forms.mcp_url)
                .font(fonts::MONO)
                .size(13.5)
                .padding([6, 9])
                .style(theme::field_input)
                .on_input(Message::McpFormUrl),
        );
        form = form.push(
            row![
                kicker("HTTP HEADERS (AUTH / CUSTOM)", t.ink_3),
                space::horizontal(),
                button(text("+ Add header").font(fonts::UI_MEDIUM).size(12))
                    .padding([3, 8])
                    .style(theme::btn_default)
                    .on_press(Message::McpBindingAdd(true)),
            ]
            .align_y(Alignment::Center),
        );
        for (idx, binding) in forms.mcp_header_rows.iter().enumerate() {
            let mut r = row![
                text_input("Header (e.g. Authorization)", &binding.key)
                    .font(fonts::MONO)
                    .size(12.5)
                    .padding([5, 7])
                    .width(Length::Fixed(165.0))
                    .style(theme::field_input)
                    .on_input_maybe(
                        (binding.kind != McpBindingKind::Keep)
                            .then_some(move |v| Message::McpBindingKey(true, idx, v))
                    ),
                button(text(binding.kind.label()).font(fonts::MONO).size(12))
                    .padding([4, 8])
                    .style(theme::btn_default)
                    .on_press(Message::McpBindingCycleKind(true, idx)),
                text_input(
                    match binding.kind {
                        McpBindingKind::Env => "ENV_VAR",
                        McpBindingKind::Keyring => "keyring-entry",
                        McpBindingKind::Plain => "secret value",
                        McpBindingKind::Keep => "Existing value",
                    },
                    &binding.value,
                )
                .secure(binding.kind == McpBindingKind::Plain)
                .font(fonts::MONO)
                .size(12.5)
                .padding([5, 7])
                .width(Fill)
                .style(theme::field_input)
                .on_input_maybe(
                    (binding.kind != McpBindingKind::Keep)
                        .then_some(move |v| Message::McpBindingValue(true, idx, v))
                ),
            ]
            .spacing(5)
            .align_y(Alignment::Center);
            if binding.kind == McpBindingKind::Env {
                r = r.push(
                    text_input("Format (e.g. Bearer {})", &binding.format)
                        .font(fonts::MONO)
                        .size(12.5)
                        .padding([5, 7])
                        .width(Length::Fixed(140.0))
                        .style(theme::field_input)
                        .on_input(move |v| Message::McpBindingFormat(true, idx, v)),
                );
            }
            r = r.push(
                button(icons::close(11.0, Some(t.ink_3)))
                    .padding([4, 6])
                    .style(theme::btn_ghost)
                    .on_press(Message::McpBindingRemove(true, idx)),
            );
            form = form.push(r);
        }
    } else {
        form = form.push(
            row![
                text_input("Command (e.g. npx)", &forms.mcp_cmd)
                    .font(fonts::MONO)
                    .size(13.5)
                    .padding([6, 9])
                    .width(Length::Fixed(180.0))
                    .style(theme::field_input)
                    .on_input(Message::McpFormCmd),
                text_input("Arguments (space-separated or JSON list)", &forms.mcp_args)
                    .font(fonts::MONO)
                    .size(13.5)
                    .padding([6, 9])
                    .width(Fill)
                    .style(theme::field_input)
                    .on_input(Message::McpFormArgs),
            ]
            .spacing(6),
        );
        form = form.push(
            row![
                text_input("Working directory (optional)", &forms.mcp_cwd)
                    .font(fonts::MONO)
                    .size(13)
                    .padding([5, 8])
                    .width(Fill)
                    .style(theme::field_input)
                    .on_input(Message::McpFormCwd),
                text("Sandbox:")
                    .font(fonts::UI_MEDIUM)
                    .size(12.5)
                    .color(t.ink_2),
                button(text("Inherit").font(fonts::MONO).size(12))
                    .padding([3, 7])
                    .style(theme::btn_pill(forms.mcp_sandbox.is_none()))
                    .on_press(Message::McpFormSandbox(None)),
                button(text("On").font(fonts::MONO).size(12))
                    .padding([3, 7])
                    .style(theme::btn_pill(forms.mcp_sandbox == Some(true)))
                    .on_press(Message::McpFormSandbox(Some(true))),
                button(text("Off").font(fonts::MONO).size(12))
                    .padding([3, 7])
                    .style(theme::btn_pill(forms.mcp_sandbox == Some(false)))
                    .on_press(Message::McpFormSandbox(Some(false))),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        );
        form = form.push(
            row![
                kicker("ENVIRONMENT VARIABLES", t.ink_3),
                space::horizontal(),
                button(text("+ Add env var").font(fonts::UI_MEDIUM).size(12))
                    .padding([3, 8])
                    .style(theme::btn_default)
                    .on_press(Message::McpBindingAdd(false)),
            ]
            .align_y(Alignment::Center),
        );
        for (idx, binding) in forms.mcp_env_rows.iter().enumerate() {
            form = form.push(
                row![
                    text_input("VAR_NAME", &binding.key)
                        .font(fonts::MONO)
                        .size(12.5)
                        .padding([5, 7])
                        .width(Length::Fixed(150.0))
                        .style(theme::field_input)
                        .on_input_maybe(
                            (binding.kind != McpBindingKind::Keep)
                                .then_some(move |v| Message::McpBindingKey(false, idx, v))
                        ),
                    button(text(binding.kind.label()).font(fonts::MONO).size(12))
                        .padding([4, 8])
                        .style(theme::btn_default)
                        .on_press(Message::McpBindingCycleKind(false, idx)),
                    text_input(
                        match binding.kind {
                            McpBindingKind::Env => "HOST_ENV_VAR",
                            McpBindingKind::Keyring => "keyring-entry",
                            McpBindingKind::Plain => "literal value",
                            McpBindingKind::Keep => "Existing value",
                        },
                        &binding.value,
                    )
                    .secure(binding.kind == McpBindingKind::Plain)
                    .font(fonts::MONO)
                    .size(12.5)
                    .padding([5, 7])
                    .width(Fill)
                    .style(theme::field_input)
                    .on_input_maybe(
                        (binding.kind != McpBindingKind::Keep)
                            .then_some(move |v| Message::McpBindingValue(false, idx, v))
                    ),
                    button(icons::close(11.0, Some(t.ink_3)))
                        .padding([4, 6])
                        .style(theme::btn_ghost)
                        .on_press(Message::McpBindingRemove(false, idx)),
                ]
                .spacing(5)
                .align_y(Alignment::Center),
            );
        }
    }

    if let Some(error) = &forms.mcp_error {
        form = form.push(text(error).font(fonts::UI).size(13).color(t.fail));
    }
    form = form.push(row![
        space::horizontal(),
        button(
            text(if forms.mcp_saving {
                "Saving…"
            } else {
                "Save server"
            })
            .font(fonts::UI_SEMIBOLD)
            .size(13.5)
        )
        .padding([5, 12])
        .style(theme::btn_primary)
        .on_press_maybe(can_save.then_some(Message::SaveCustomMcp)),
    ]);

    container(form)
        .padding([10, 12])
        .width(Fill)
        .style(theme::raised_card)
        .into()
}

// ---------------------------------------------------------------------------
// Compat Discovery Import Modal
// ---------------------------------------------------------------------------

fn compat_body<'a>(session: &'a SessionState, t: Tokens) -> Element<'a, Message> {
    let mut list = column![
        text("quack found skills or slash-command folders from other coding agents. Nothing is loaded until you choose.")
            .font(fonts::PROSE)
            .size(15)
            .color(t.ink_2),
    ]
    .spacing(10)
    .width(Fill);

    if session.compat_folders.is_empty() {
        list = list.push(
            text("No pending compatible folders to import.")
                .font(fonts::PROSE_ITALIC)
                .size(15.5)
                .color(t.ink_3),
        );
    } else {
        for folder in &session.compat_folders {
            let kind_lbl = match folder.kind {
                CompatKind::Skills => "skills",
                CompatKind::Commands => "commands",
            };
            let scope_lbl = match folder.scope {
                WriteScope::Project => "project",
                WriteScope::User => "user",
                WriteScope::Session => "session",
            };
            let busy = session.compat_importing.as_deref() == Some(folder.path.as_str());
            let p_run = folder.path.clone();
            let p_save = folder.path.clone();
            let kind = folder.kind;

            let mut btns = row![
                button(
                    text(if busy {
                        "Loading…"
                    } else {
                        "Load for this run"
                    })
                    .font(fonts::UI_MEDIUM)
                    .size(13),
                )
                .padding([5, 10])
                .style(theme::btn_default)
                .on_press_maybe((!busy).then_some(Message::ImportCompat {
                    kind,
                    path: p_run,
                    save: false,
                })),
            ]
            .spacing(6);

            if folder.can_save {
                btns = btns.push(
                    button(text("Load & save").font(fonts::UI_SEMIBOLD).size(13))
                        .padding([5, 11])
                        .style(theme::btn_primary)
                        .on_press_maybe((!busy).then_some(Message::ImportCompat {
                            kind,
                            path: p_save,
                            save: true,
                        })),
                );
            }

            list = list.push(
                container(
                    column![
                        row![
                            badge(kind_lbl, t.sky_soft, t.sky, t.sky_ink, true),
                            badge(scope_lbl, t.bg_soft, t.rule_soft, t.ink_2, true),
                            text(&folder.path)
                                .font(fonts::MONO)
                                .size(13.5)
                                .color(t.ink)
                                .width(Fill),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                        btns,
                    ]
                    .spacing(8),
                )
                .padding([10, 12])
                .width(Fill)
                .style(theme::tool_card),
            );
        }
    }

    scrollable(list)
        .height(Length::Fixed(420.0))
        .style(theme::scrollable_paper)
        .into()
}

// ---------------------------------------------------------------------------
// Secondary Inspector Modals (Diagnostics, Tasks master-detail, Doctor, Instructions, Profiles, Rewind)
// ---------------------------------------------------------------------------

fn diagnostics_body<'a>(
    session: &'a SessionState,
    forms: &'a UiForms,
    t: Tokens,
) -> Element<'a, Message> {
    let mut list = column![
        row![
            text(format!(
                "{} error(s), {} warning(s)",
                session.diagnostics_counts.0, session.diagnostics_counts.1
            ))
            .font(fonts::MONO)
            .size(13.5)
            .color(t.ink_2),
            space::horizontal(),
            button(text("Refresh").font(fonts::UI_MEDIUM).size(13.5))
                .padding([4, 10])
                .style(theme::btn_default)
                .on_press(Message::RefreshDiagnostics),
        ]
        .align_y(Alignment::Center),
    ]
    .spacing(8)
    .width(Fill);

    for server in &session.lsp_servers {
        let log_open = forms.expanded_lsp_logs.contains(&server.id);
        let mut server_card = column![
            row![
                text(&server.id)
                    .font(fonts::MONO_BOLD)
                    .size(14)
                    .color(t.ink)
                    .width(Fill),
                text(format!(
                    "{} · {} errors · {} warnings",
                    server.state.label(),
                    server.errors,
                    server.warnings
                ))
                .font(fonts::UI)
                .size(13)
                .color(t.ink_2),
                button(
                    text(if log_open {
                        "Hide stderr"
                    } else {
                        "Show stderr"
                    })
                    .font(fonts::UI)
                    .size(13)
                )
                .padding([3, 8])
                .style(theme::btn_ghost)
                .on_press_maybe(
                    (!server.log.is_empty()).then(|| Message::ToggleLspLog(server.id.clone()))
                ),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            text(&server.command)
                .font(fonts::MONO)
                .size(13)
                .color(t.ink_2),
            text(format!("Extensions · {}", server.extensions.join(", ")))
                .font(fonts::MONO)
                .size(12.5)
                .color(t.ink_3),
        ]
        .spacing(4);
        if !server.root.is_empty() {
            server_card = server_card.push(
                text(format!("Root · {}", server.root))
                    .font(fonts::MONO)
                    .size(12.5)
                    .color(t.ink_3),
            );
        }
        if !server.detail.is_empty() {
            server_card =
                server_card.push(text(&server.detail).font(fonts::UI).size(13).color(t.ink_2));
        }
        if log_open {
            server_card = server_card.push(
                text(server.log.join("\n"))
                    .font(fonts::MONO)
                    .size(12.5)
                    .color(t.ink_2)
                    .wrapping(text::Wrapping::WordOrGlyph),
            );
        }
        list = list.push(
            container(server_card)
                .padding([8, 10])
                .width(Fill)
                .style(theme::tool_card),
        );
    }
    let mut filters = row![].spacing(6);
    for (filter, label) in [
        (DiagSeverityFilter::All, "All"),
        (DiagSeverityFilter::Errors, "Errors"),
        (DiagSeverityFilter::Warnings, "Warnings"),
    ] {
        filters = filters.push(
            button(text(label).font(fonts::UI_MEDIUM).size(13))
                .padding([4, 9])
                .style(theme::btn_pill(forms.diag_severity == filter))
                .on_press(Message::SetDiagSeverity(filter)),
        );
    }
    list = list.push(filters);
    let mut diagnostics = session
        .lsp_diagnostics
        .iter()
        .filter(|item| match forms.diag_severity {
            DiagSeverityFilter::All => true,
            DiagSeverityFilter::Errors => item.severity == "error",
            DiagSeverityFilter::Warnings => item.severity == "warning",
        })
        .peekable();
    if diagnostics.peek().is_none() {
        list = list.push(
            text("No diagnostics in this view.")
                .font(fonts::PROSE_ITALIC)
                .size(15.5)
                .color(t.ink_3),
        );
    } else {
        for item in diagnostics {
            let sev_col = match item.severity.as_str() {
                "error" => t.fail,
                "warning" => t.warn,
                _ => t.sky_ink,
            };
            list = list.push(
                container(
                    column![
                        row![
                            text(&item.severity)
                                .font(fonts::MONO_BOLD)
                                .size(13)
                                .color(sev_col),
                            button(
                                text(format!("{}:{}:{}", item.path, item.line, item.column))
                                    .font(fonts::MONO)
                                    .size(13)
                                    .color(t.sky_ink)
                                    .wrapping(text::Wrapping::WordOrGlyph)
                            )
                            .padding([2, 4])
                            .style(theme::btn_ghost)
                            .on_press(Message::RevealFile(item.path.clone(), true)),
                            space::horizontal(),
                            text(&item.server)
                                .font(fonts::MONO)
                                .size(12.5)
                                .color(t.ink_3),
                        ]
                        .spacing(8),
                        text(item.code.as_ref().map_or_else(
                            || item.message.clone(),
                            |code| format!("{} ({code})", item.message)
                        ))
                        .font(fonts::UI)
                        .size(14)
                        .color(t.ink),
                    ]
                    .spacing(3),
                )
                .padding([8, 10])
                .width(Fill)
                .style(theme::tool_card),
            );
        }
    }

    scrollable(list)
        .height(Length::Fixed(450.0))
        .style(theme::scrollable_paper)
        .into()
}

fn tasks_body<'a>(
    session: &'a SessionState,
    forms: &'a UiForms,
    highlights: &'a CodeHighlights,
    theme: &Theme,
    t: Tokens,
) -> Element<'a, Message> {
    if session.agents.is_empty() {
        return text("No sub-agent runs in this session yet.")
            .font(fonts::PROSE_ITALIC)
            .size(15.5)
            .color(t.ink_3)
            .into();
    }

    let selected_idx = forms
        .tasks_selected
        .filter(|&i| i < session.agents.len())
        .unwrap_or(session.agents.len() - 1);

    let mut left_list = column![].spacing(4).width(Fill);
    for (idx, run) in session.agents.iter().enumerate().rev() {
        let dot = match run.ok {
            None => t.duck,
            Some(true) => t.ok,
            Some(false) => t.fail,
        };
        let active = idx == selected_idx;
        left_list = left_list.push(
            button(
                column![
                    row![
                        status_dot(dot, 7.0),
                        text(&run.agent)
                            .font(fonts::PROSE_SEMIBOLD)
                            .size(14.5)
                            .color(t.ink)
                            .width(Fill),
                        text(format!("{}c", run.tool_calls))
                            .font(fonts::MONO)
                            .size(12)
                            .color(t.ink_3),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                    text(&run.description)
                        .font(fonts::UI)
                        .size(13)
                        .color(t.ink_3)
                        .wrapping(text::Wrapping::None),
                ]
                .spacing(2),
            )
            .width(Fill)
            .padding([7, 9])
            .style(if active {
                theme::btn_default
            } else {
                theme::btn_ghost
            })
            .on_press(Message::SelectTaskRun(idx)),
        );
    }

    let run = &session.agents[selected_idx];
    let dot = match run.ok {
        None => t.duck,
        Some(true) => t.ok,
        Some(false) => t.fail,
    };
    let status_lbl = match run.ok {
        None => "running",
        Some(true) => "completed",
        Some(false) => "failed",
    };

    let mut detail = column![
        row![
            status_dot(dot, 8.0),
            text(format!("{} ({})", run.agent, run.id))
                .font(fonts::PROSE_SEMIBOLD)
                .size(17)
                .color(t.ink),
            badge(status_lbl, t.bg_soft, t.rule_soft, t.ink_2, true),
            text(elapsed_label(run.started_at, run.duration_ms))
                .font(fonts::MONO)
                .size(12.5)
                .color(t.ink_3),
            space::horizontal(),
            text(&run.model).font(fonts::MONO).size(13).color(t.ink_3),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        text(&run.description)
            .font(fonts::PROSE)
            .size(15)
            .color(t.ink_2),
    ]
    .spacing(8)
    .width(Fill);

    if !run.summary.is_empty() {
        detail = detail.push(
            text(&run.summary)
                .font(fonts::MONO)
                .size(13)
                .color(t.sky_ink),
        );
    }

    if !run.steps.is_empty() {
        detail = detail.push(kicker(format!("TOOL TRACE ({})", run.steps.len()), t.ink_3));
        for step in &run.steps {
            let (mark, col) = match step.ok {
                None => ("…", t.duck_ink),
                Some(true) => ("✓", t.ok),
                Some(false) => ("✗", t.fail),
            };
            let trace = row![
                text(format!("{mark} {}", step.label()))
                    .font(fonts::MONO)
                    .size(13)
                    .color(col)
                    .width(Fill)
                    .wrapping(text::Wrapping::WordOrGlyph),
                text(elapsed_label(step.started_at, step.duration_ms))
                    .font(fonts::MONO)
                    .size(12)
                    .color(t.ink_3),
            ]
            .spacing(8)
            .align_y(Alignment::Center);
            if step.output.is_empty() {
                detail = detail.push(trace);
            } else {
                let expanded = forms.expanded_agent_steps.contains(&step.call_id);
                detail = detail.push(
                    button(
                        row![
                            if expanded {
                                icons::chevron_down(12.0, Some(t.ink_3))
                            } else {
                                icons::chevron_right(12.0, Some(t.ink_3))
                            },
                            trace,
                        ]
                        .spacing(4),
                    )
                    .width(Fill)
                    .padding([4, 6])
                    .style(theme::btn_ghost)
                    .on_press(Message::ToggleAgentStep(step.call_id.clone())),
                );
                if expanded {
                    detail = detail.push(
                        container(
                            text(&step.output)
                                .font(fonts::MONO)
                                .size(12.5)
                                .color(t.ink_2)
                                .wrapping(text::Wrapping::WordOrGlyph),
                        )
                        .width(Fill)
                        .padding([7, 10])
                        .style(theme::soft_card),
                    );
                }
            }
        }
    }

    if !run.text.trim().is_empty() {
        let copy_report = run.text.clone();
        detail = detail.push(
            row![
                kicker("AGENT REPORT", t.sky_ink),
                space::horizontal(),
                button(text("Copy report").font(fonts::UI_MEDIUM).size(12.5))
                    .padding([2, 8])
                    .style(theme::btn_ghost)
                    .on_press(Message::CopyText(
                        copy_report,
                        "Copied sub-agent report".to_owned(),
                    )),
            ]
            .align_y(Alignment::Center),
        );
        detail = detail.push(
            container(run.markdown.view(theme, highlights).map(Message::Markdown))
                .padding([10, 12])
                .width(Fill)
                .style(theme::soft_card),
        );
    }

    row![
        scrollable(left_list)
            .width(Length::Fixed(230.0))
            .height(Length::Fixed(450.0))
            .style(theme::scrollable_paper),
        scrollable(detail)
            .width(Fill)
            .height(Length::Fixed(450.0))
            .style(theme::scrollable_paper),
    ]
    .spacing(14)
    .width(Fill)
    .into()
}

fn elapsed_label(started_at: Option<std::time::Instant>, duration_ms: Option<u64>) -> String {
    duration_ms
        .or_else(|| started_at.map(|start| start.elapsed().as_millis() as u64))
        .map(format_duration_ms)
        .unwrap_or_default()
}

fn doctor_body<'a>(session: &'a SessionState, t: Tokens) -> Element<'a, Message> {
    let mut list = column![
        row![
            text("Config layers, providers, and runtime readiness:")
                .font(fonts::UI)
                .size(14)
                .color(t.ink_2)
                .width(Fill),
            button(text("Re-run doctor").font(fonts::UI_MEDIUM).size(13.5))
                .padding([5, 10])
                .style(theme::btn_default)
                .on_press(Message::RunDoctor),
        ]
        .align_y(Alignment::Center),
    ]
    .spacing(8)
    .width(Fill);

    for check in &session.doctor_checks {
        let (lbl, col) = match check.status {
            CheckStatus::Ok => ("OK", t.ok),
            CheckStatus::Info => ("INFO", t.sky_ink),
            CheckStatus::Warn => ("WARN", t.warn),
            CheckStatus::Fail => ("FAIL", t.fail),
        };
        list = list.push(
            container(
                row![
                    text(lbl)
                        .font(fonts::MONO_BOLD)
                        .size(13)
                        .color(col)
                        .width(Length::Fixed(48.0)),
                    column![
                        text(&check.name)
                            .font(fonts::UI_SEMIBOLD)
                            .size(14.5)
                            .color(t.ink),
                        text(&check.detail)
                            .font(fonts::MONO)
                            .size(13)
                            .color(t.ink_2),
                    ]
                    .spacing(2)
                    .width(Fill),
                ]
                .spacing(8),
            )
            .padding([8, 10])
            .width(Fill)
            .style(theme::tool_card),
        );
    }

    scrollable(list)
        .height(Length::Fixed(440.0))
        .style(theme::scrollable_paper)
        .into()
}

fn instructions_body<'a>(
    session: &'a SessionState,
    forms: &'a UiForms,
    t: Tokens,
) -> Element<'a, Message> {
    let mut list = column![
        row![
            text("Instruction files included in the model's context:")
                .font(fonts::UI)
                .size(14)
                .color(t.ink_2)
                .width(Fill),
            button(
                text("Create / update AGENTS.md")
                    .font(fonts::UI_MEDIUM)
                    .size(13.5)
            )
            .padding([5, 10])
            .style(theme::btn_primary)
            .on_press_maybe(session.can_interact().then_some(Message::InitInstructions)),
        ]
        .align_y(Alignment::Center),
    ]
    .spacing(8)
    .width(Fill);

    if session.instructions.is_empty() {
        list = list.push(
            text("No instruction files loaded for this workspace.")
                .font(fonts::PROSE_ITALIC)
                .size(15.5)
                .color(t.ink_3),
        );
    } else {
        for f in &session.instructions {
            let long = f.text.chars().nth(600).is_some();
            let expanded = forms.expanded_instructions.contains(&f.source);
            list = list.push(
                container(
                    column![
                        row![
                            text(&f.source)
                                .font(fonts::MONO_BOLD)
                                .size(14)
                                .color(t.sky_ink),
                            space::horizontal(),
                            badge(
                                if f.in_prompt {
                                    "system prompt"
                                } else {
                                    "tool context"
                                },
                                t.bg_soft,
                                t.rule_soft,
                                t.ink_2,
                                true,
                            ),
                            text(format!("~{} tok", f.tokens))
                                .font(fonts::MONO)
                                .size(12.5)
                                .color(t.ink_3),
                            button(
                                text(if expanded { "Collapse" } else { "Expand" })
                                    .font(fonts::UI)
                                    .size(13)
                            )
                            .padding([2, 6])
                            .style(theme::btn_ghost)
                            .on_press_maybe(
                                long.then(|| Message::ToggleInstructionExpanded(f.source.clone()))
                            ),
                        ]
                        .spacing(8),
                        text(if long && !expanded {
                            format!("{}…", f.text.chars().take(600).collect::<String>())
                        } else {
                            f.text.clone()
                        })
                        .font(fonts::MONO)
                        .size(13)
                        .color(t.ink_2),
                    ]
                    .spacing(6),
                )
                .padding([8, 10])
                .width(Fill)
                .style(theme::tool_card),
            );
        }
    }

    scrollable(list)
        .height(Length::Fixed(440.0))
        .style(theme::scrollable_paper)
        .into()
}

fn profiles_body<'a>(
    session: &'a SessionState,
    forms: &'a UiForms,
    t: Tokens,
) -> Element<'a, Message> {
    let mut list = column![
        row![
            text("Profiles shape the system prompt and tool schemas for each model family.")
                .font(fonts::UI)
                .size(14)
                .color(t.ink_2)
                .width(Fill),
            button(text("Reset to auto").font(fonts::UI_MEDIUM).size(13.5))
                .padding([5, 10])
                .style(theme::btn_default)
                .on_press(Message::SelectProfile("auto".to_owned())),
        ]
        .align_y(Alignment::Center),
    ]
    .spacing(8)
    .width(Fill);

    if let Some((active, forced, profiles)) = &session.profiles {
        for p in profiles {
            let is_active = p.id == *active;
            let expanded = forms.expanded_profile_prompt.as_ref() == Some(&p.id);
            list = list.push(
                container(
                    column![
                        row![
                            column![
                                row![
                                    text(&p.id).font(fonts::MONO_BOLD).size(14.5).color(t.ink),
                                    if is_active {
                                        badge(
                                            if *forced { "active (forced)" } else { "active" },
                                            t.duck_soft,
                                            t.duck_line,
                                            t.duck_ink,
                                            false,
                                        )
                                    } else if p.matches {
                                        badge("auto match", t.ok_soft, t.ok, t.ok, false)
                                    } else {
                                        Element::from(space::horizontal().width(0))
                                    },
                                ]
                                .spacing(8),
                                text(&p.description)
                                    .font(fonts::UI)
                                    .size(13.5)
                                    .color(t.ink_2),
                                text(format!(
                                    "edit_format: {} · {} tools",
                                    p.edit_format,
                                    p.tools.len()
                                ))
                                .font(fonts::MONO)
                                .size(12.5)
                                .color(t.ink_3),
                                text(&p.source).font(fonts::UI).size(12.5).color(t.ink_3),
                            ]
                            .spacing(3)
                            .width(Fill),
                            button(text("Use").font(fonts::UI_SEMIBOLD).size(13.5))
                                .padding([5, 11])
                                .style(if is_active {
                                    theme::btn_default
                                } else {
                                    theme::btn_primary
                                })
                                .on_press_maybe(
                                    (!is_active).then(|| Message::SelectProfile(p.id.clone()))
                                ),
                            button(text("Make default").font(fonts::UI_MEDIUM).size(13))
                                .padding([5, 9])
                                .style(theme::btn_default)
                                .on_press(Message::SaveDefaultProfile(p.id.clone())),
                        ]
                        .spacing(10)
                        .align_y(Alignment::Center),
                        button(
                            text(if expanded {
                                "Hide tools and prompt"
                            } else {
                                "Show tools and prompt"
                            })
                            .font(fonts::UI)
                            .size(13)
                        )
                        .padding([4, 8])
                        .style(theme::btn_ghost)
                        .on_press(Message::ToggleProfilePrompt(p.id.clone())),
                        if expanded {
                            Element::from(
                                column![
                                    text(p.tools.join(", "))
                                        .font(fonts::MONO)
                                        .size(12.5)
                                        .color(t.sky_ink)
                                        .wrapping(text::Wrapping::WordOrGlyph),
                                    text(&p.system)
                                        .font(fonts::MONO)
                                        .size(12.5)
                                        .color(t.ink_2)
                                        .wrapping(text::Wrapping::WordOrGlyph),
                                ]
                                .spacing(8),
                            )
                        } else {
                            Element::from(space::vertical().height(0))
                        }
                    ]
                    .spacing(5),
                )
                .padding([9, 12])
                .width(Fill)
                .style(theme::tool_card),
            );
        }
    } else {
        list = list.push(
            text("Loading profiles…")
                .font(fonts::PROSE_ITALIC)
                .size(15.5)
                .color(t.ink_3),
        );
    }

    scrollable(list)
        .height(Length::Fixed(440.0))
        .style(theme::scrollable_paper)
        .into()
}

fn rewind_body<'a>(session: &'a SessionState, t: Tokens) -> Element<'a, Message> {
    let mut list = column![
        text("Choose a previous prompt checkpoint to rewind conversation history, files, or both.")
            .font(fonts::UI)
            .size(14)
            .color(t.ink_2),
    ]
    .spacing(8)
    .width(Fill);

    if session.rewind_points.is_empty() {
        list = list.push(
            text("No rewind checkpoints available yet.")
                .font(fonts::PROSE_ITALIC)
                .size(15.5)
                .color(t.ink_3),
        );
    } else {
        for pt in &session.rewind_points {
            let back = pt.back;
            let mut r = row![
                button(text("Conversation").font(fonts::UI_MEDIUM).size(13))
                    .padding([4, 9])
                    .style(theme::btn_default)
                    .on_press(Message::RewindTo {
                        back,
                        conversation: true,
                        files: false,
                        force: false,
                    }),
            ]
            .spacing(6);
            if !pt.files.is_empty() {
                r = r.push(
                    button(text("Files only").font(fonts::UI_MEDIUM).size(13))
                        .padding([4, 9])
                        .style(theme::btn_default)
                        .on_press(Message::RewindTo {
                            back,
                            conversation: false,
                            files: true,
                            force: false,
                        }),
                );
                r = r.push(
                    button(text("Both").font(fonts::UI_SEMIBOLD).size(13))
                        .padding([4, 10])
                        .style(theme::btn_primary)
                        .on_press(Message::RewindTo {
                            back,
                            conversation: true,
                            files: true,
                            force: false,
                        }),
                );
            }

            list = list.push(
                container(
                    column![
                        text(format!("#{back} · {}", pt.text))
                            .font(fonts::PROSE)
                            .size(15)
                            .color(t.ink),
                        if !pt.files.is_empty() {
                            text(format!("Modified since: {}", pt.files.join(", ")))
                                .font(fonts::MONO)
                                .size(12.5)
                                .color(t.ink_3)
                        } else {
                            text("No file changes since this prompt.")
                                .font(fonts::MONO)
                                .size(12.5)
                                .color(t.ink_3)
                        },
                        r,
                    ]
                    .spacing(6),
                )
                .padding([9, 12])
                .width(Fill)
                .style(theme::tool_card),
            );
        }
    }

    scrollable(list)
        .height(Length::Fixed(440.0))
        .style(theme::scrollable_paper)
        .into()
}

// ---------------------------------------------------------------------------
// Declarative Hook Connection Setup Modal
// ---------------------------------------------------------------------------

fn hook_setup_body<'a>(state: &'a HookSetupState, t: Tokens) -> Element<'a, Message> {
    let mut header_bar = row![
        button(text("← Back to Settings").font(fonts::UI_MEDIUM).size(13))
            .padding([4, 10])
            .style(theme::btn_ghost)
            .on_press(Message::HookSetupBackToSettings),
        text(format!("Hook: {}", state.hook_id))
            .font(fonts::MONO_BOLD)
            .size(14.5)
            .color(t.ink),
        space::horizontal(),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    if let Some(info) = &state.info {
        header_bar = header_bar.push(badge(
            if info.enabled { "enabled" } else { "disabled" },
            if info.enabled { t.ok_soft } else { t.bg_soft },
            if info.enabled { t.ok } else { t.rule_soft },
            if info.enabled { t.ok } else { t.ink_3 },
            true,
        ));
        header_bar = header_bar.push(
            button(
                text(if state.show_advanced {
                    "Hide advanced"
                } else {
                    "Show advanced"
                })
                .font(fonts::UI)
                .size(12.5),
            )
            .padding([3, 8])
            .style(theme::btn_ghost)
            .on_press(Message::HookSetupToggleAdvanced),
        );
    }

    let mut top = column![header_bar].spacing(8).width(Fill);

    if let Some(err) = &state.error {
        top = top.push(
            container(
                text(err)
                    .font(fonts::UI)
                    .size(13.5)
                    .color(t.fail)
                    .width(Fill)
                    .wrapping(text::Wrapping::WordOrGlyph),
            )
            .padding([7, 10])
            .width(Fill)
            .style(theme::notice_box(NoticeTone::Error)),
        );
    }
    if let Some(note) = &state.note {
        top = top.push(
            container(
                text(note)
                    .font(fonts::UI)
                    .size(13.5)
                    .color(t.sky_ink)
                    .width(Fill)
                    .wrapping(text::Wrapping::WordOrGlyph),
            )
            .padding([7, 10])
            .width(Fill)
            .style(theme::notice_box(NoticeTone::Sky)),
        );
    }

    if state.loading {
        return column![
            top,
            text("Inspecting hook setup descriptor…")
                .font(fonts::PROSE_ITALIC)
                .size(15.5)
                .color(t.ink_3),
        ]
        .spacing(12)
        .width(Fill)
        .into();
    }

    let Some(info) = &state.info else {
        return column![
            top,
            text("Could not load setup information for this hook.")
                .font(fonts::PROSE_ITALIC)
                .size(15)
                .color(t.ink_3),
        ]
        .spacing(12)
        .width(Fill)
        .into();
    };

    // Left column: connections list + Add preset buttons.
    let mut left_col = column![kicker("CONNECTIONS", t.sky_ink)]
        .spacing(6)
        .width(Length::Fixed(225.0));

    if state.connections.is_empty() {
        left_col = left_col.push(
            text("No connections yet. Add one from a preset below.")
                .font(fonts::PROSE_ITALIC)
                .size(13.5)
                .color(t.ink_3),
        );
    } else {
        for (idx, conn) in state.connections.iter().enumerate() {
            let selected = state.selected_conn == Some(idx);
            left_col = left_col.push(
                button(
                    row![
                        status_dot(if conn.enabled { t.ok } else { t.ink_3 }, 7.0),
                        column![
                            text(&conn.id)
                                .font(fonts::MONO_BOLD)
                                .size(13.5)
                                .color(t.ink),
                            text(&conn.preset)
                                .font(fonts::MONO)
                                .size(11.5)
                                .color(t.ink_3),
                        ]
                        .spacing(1)
                        .width(Fill),
                    ]
                    .spacing(7)
                    .align_y(Alignment::Center),
                )
                .width(Fill)
                .padding([7, 9])
                .style(if selected {
                    theme::btn_default
                } else {
                    theme::btn_ghost
                })
                .on_press(Message::HookSetupSelectConn(idx)),
            );
        }
    }

    left_col = left_col.push(hairline(t.rule_soft));
    left_col = left_col.push(kicker("ADD PRESET", t.ink_3));
    if info.descriptor.presets.is_empty() {
        left_col = left_col.push(
            button(text("+ Add connection").font(fonts::UI_MEDIUM).size(13))
                .width(Fill)
                .padding([5, 9])
                .style(theme::btn_default)
                .on_press(Message::HookSetupAddPreset(String::new())),
        );
    } else {
        for preset in &info.descriptor.presets {
            let pid = preset.id.clone();
            left_col = left_col.push(
                button(
                    column![
                        text(format!("+ {}", preset.label))
                            .font(fonts::UI_MEDIUM)
                            .size(13)
                            .color(t.ink),
                        if !preset.help.is_empty() {
                            text(&preset.help).font(fonts::UI).size(11.5).color(t.ink_3)
                        } else {
                            text(&preset.id).font(fonts::MONO).size(11.5).color(t.ink_3)
                        },
                    ]
                    .spacing(1),
                )
                .width(Fill)
                .padding([6, 9])
                .style(theme::btn_default)
                .on_press(Message::HookSetupAddPreset(pid)),
            );
        }
    }

    // Right column: selected connection fields + live URL test.
    let mut right_col = column![].spacing(10).width(Fill);
    if let Some(idx) = state.selected_conn
        && let Some(conn) = state.connections.get(idx)
    {
        right_col = right_col.push(
            row![
                text(&conn.id).font(fonts::MONO_BOLD).size(15).color(t.ink),
                if !conn.preset.is_empty() {
                    badge(&conn.preset, t.sky_soft, t.sky, t.sky_ink, true)
                } else {
                    Element::from(space::horizontal().width(0))
                },
                space::horizontal(),
                text("Enabled").font(fonts::UI).size(13).color(t.ink_2),
                toggler(conn.enabled).on_toggle(Message::HookSetupToggleConnEnabled),
                button(text("Remove").font(fonts::UI_MEDIUM).size(12.5))
                    .padding([4, 9])
                    .style(theme::btn_danger)
                    .on_press(Message::HookSetupRemoveConn),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );

        for field in &info.descriptor.fields {
            if !field_visible(field, conn, state.show_advanced) {
                continue;
            }
            let fid = field.id.clone();
            let label_row = row![
                text(&field.label)
                    .font(fonts::UI_SEMIBOLD)
                    .size(13.5)
                    .color(t.ink),
                if field.required {
                    badge("required", t.duck_soft, t.duck_line, t.duck_ink, true)
                } else {
                    Element::from(space::horizontal().width(0))
                },
            ]
            .spacing(6)
            .align_y(Alignment::Center);

            let mut fcol = column![label_row].spacing(4).width(Fill);
            if !field.help.is_empty() {
                fcol = fcol.push(
                    text(&field.help)
                        .font(fonts::UI)
                        .size(12.5)
                        .color(t.ink_3)
                        .width(Fill)
                        .wrapping(text::Wrapping::WordOrGlyph),
                );
            }

            match field.kind.as_str() {
                "boolean" => {
                    let cur = conn
                        .values
                        .get(&field.id)
                        .map(|v| v == "true")
                        .unwrap_or(field.default == "true");
                    let fid_t = fid.clone();
                    fcol = fcol.push(toggler(cur).on_toggle(move |next| {
                        Message::HookSetupFieldChanged(
                            fid_t.clone(),
                            if next { "true" } else { "false" }.to_owned(),
                        )
                    }));
                }
                "choice" => {
                    let choices = field_choices(field, &info.descriptor, &conn.preset);
                    let cur = conn
                        .values
                        .get(&field.id)
                        .map(String::as_str)
                        .unwrap_or(field.default.as_str());
                    let mut crow = row![].spacing(6);
                    for choice in choices {
                        let fid_c = fid.clone();
                        let val_c = choice.clone();
                        crow = crow.push(
                            button(text(choice).font(fonts::MONO).size(12.5))
                                .padding([3, 9])
                                .style(theme::btn_pill(cur == choice))
                                .on_press(Message::HookSetupFieldChanged(fid_c, val_c)),
                        );
                    }
                    fcol = fcol.push(crow.wrap());
                }
                "secret" => {
                    let secret = conn.credentials.get(&field.id);
                    let mode = secret.map(|s| s.mode).unwrap_or(HookSecretMode::Replace);
                    let val = secret.map(|s| s.value.as_str()).unwrap_or("");
                    if let Some(existing) = secret.and_then(|s| s.existing.as_ref()) {
                        fcol = fcol.push(
                            text(format!(
                                "Current credential: {}",
                                format_key_source(existing)
                            ))
                            .font(fonts::MONO)
                            .size(12)
                            .color(t.ok),
                        );
                    }
                    let mut modes = row![].spacing(5);
                    let mode_list: &[HookSecretMode] =
                        if secret.and_then(|s| s.existing.as_ref()).is_some() {
                            &[
                                HookSecretMode::Keep,
                                HookSecretMode::Replace,
                                HookSecretMode::Remove,
                                HookSecretMode::Env,
                                HookSecretMode::File,
                                HookSecretMode::Keyring,
                                HookSecretMode::Cmd,
                            ]
                        } else {
                            &[
                                HookSecretMode::Replace,
                                HookSecretMode::Env,
                                HookSecretMode::File,
                                HookSecretMode::Keyring,
                                HookSecretMode::Cmd,
                            ]
                        };
                    for &m in mode_list {
                        let fid_m = fid.clone();
                        modes = modes.push(
                            button(text(m.label()).font(fonts::MONO).size(12))
                                .padding([3, 7])
                                .style(theme::btn_pill(mode == m))
                                .on_press(Message::HookSetupSecretMode(fid_m, m)),
                        );
                    }
                    fcol = fcol.push(modes.wrap());

                    if !matches!(mode, HookSecretMode::Keep | HookSecretMode::Remove) {
                        let placeholder = match mode {
                            HookSecretMode::Replace => "Enter secret token or key…",
                            HookSecretMode::Env => "Environment variable name (e.g. GITHUB_TOKEN)",
                            HookSecretMode::File => "Path to secret file",
                            HookSecretMode::Keyring => "OS keyring entry name",
                            HookSecretMode::Cmd => {
                                "JSON command array (e.g. [\"op\",\"read\",...])"
                            }
                            _ => "",
                        };
                        let fid_v = fid.clone();
                        fcol = fcol.push(
                            text_input(placeholder, val)
                                .secure(mode == HookSecretMode::Replace)
                                .font(fonts::MONO)
                                .size(13)
                                .padding([6, 9])
                                .width(Fill)
                                .style(theme::field_input)
                                .on_input(move |v| Message::HookSetupSecretValue(fid_v.clone(), v)),
                        );
                    }
                }
                _ => {
                    let cur = conn.values.get(&field.id).map(String::as_str).unwrap_or("");
                    let fid_v = fid.clone();
                    fcol = fcol.push(
                        text_input(&field.default, cur)
                            .font(fonts::MONO)
                            .size(13.5)
                            .padding([6, 9])
                            .width(Fill)
                            .style(theme::field_input)
                            .on_input(move |v| Message::HookSetupFieldChanged(fid_v.clone(), v)),
                    );
                }
            }

            right_col = right_col.push(
                container(fcol)
                    .padding([8, 10])
                    .width(Fill)
                    .style(theme::tool_card),
            );
        }

        // Live access check bar.
        let mut check_col = column![
            kicker("TEST ACCESS (UNSAVED DRAFT)", t.ink_3),
            row![
                text_input("Sample URL to test against…", &state.sample_url)
                    .font(fonts::MONO)
                    .size(13)
                    .padding([6, 9])
                    .width(Fill)
                    .style(theme::field_input)
                    .on_input(Message::HookSetupSampleUrl),
                if state.checking_request.is_some() {
                    button(text("Cancel check").font(fonts::UI_MEDIUM).size(13))
                        .padding([6, 11])
                        .style(theme::btn_danger)
                        .on_press(Message::HookSetupCancelCheck)
                } else {
                    button(text("Test connection").font(fonts::UI_MEDIUM).size(13))
                        .padding([6, 11])
                        .style(theme::btn_default)
                        .on_press_maybe(
                            (!state.sample_url.trim().is_empty())
                                .then_some(Message::HookSetupCheck),
                        )
                },
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        ]
        .spacing(6);

        if let Some((status, msg)) = &state.check_result {
            let tone = if status == "ok" {
                NoticeTone::Success
            } else {
                NoticeTone::Error
            };
            check_col = check_col.push(
                container(
                    text(format!("{status}: {msg}"))
                        .font(fonts::MONO)
                        .size(12.5)
                        .color(if status == "ok" { t.ok } else { t.fail })
                        .width(Fill)
                        .wrapping(text::Wrapping::WordOrGlyph),
                )
                .padding([6, 9])
                .width(Fill)
                .style(theme::notice_box(tone)),
            );
        }
        right_col = right_col.push(
            container(check_col)
                .padding([8, 10])
                .width(Fill)
                .style(theme::soft_card),
        );
    } else {
        right_col = right_col.push(
            text("Select a connection on the left or add one from a preset.")
                .font(fonts::PROSE_ITALIC)
                .size(15)
                .color(t.ink_3),
        );
    }

    let split = row![
        scrollable(left_col)
            .height(Length::Fixed(370.0))
            .style(theme::scrollable_paper),
        scrollable(right_col)
            .width(Fill)
            .height(Length::Fixed(370.0))
            .style(theme::scrollable_paper),
    ]
    .spacing(14)
    .width(Fill);

    let can_save = info.writable && !state.saving;
    let footer = row![
        text(format!("Config source: {}", info.source))
            .font(fonts::MONO)
            .size(12)
            .color(t.ink_3)
            .width(Fill),
        button(
            text(if state.saving { "Saving…" } else { "Save" })
                .font(fonts::UI_MEDIUM)
                .size(13.5),
        )
        .padding([6, 12])
        .style(theme::btn_default)
        .on_press_maybe(can_save.then_some(Message::HookSetupSave(None))),
        button(
            text(if state.saving {
                "Saving…"
            } else {
                "Save & enable"
            })
            .font(fonts::UI_SEMIBOLD)
            .size(13.5),
        )
        .padding([6, 13])
        .style(theme::btn_primary)
        .on_press_maybe(can_save.then_some(Message::HookSetupSave(Some(true)))),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    column![top, split, hairline(t.rule_soft), footer]
        .spacing(10)
        .width(Fill)
        .into()
}
