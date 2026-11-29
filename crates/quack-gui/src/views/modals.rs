//! Centered modal dialogs rendered over a scrim using iced `stack! + opaque`.
//!
//! Covers Models, Context, Egress & Secret Shield, Stats (4 tabs + interactive
//! sparkline), Diff Review (Inline & Side-by-Side), Command Palette (`Ctrl/Cmd+K`),
//! Memory Editor (multi-line + Markdown preview + 2-step delete), Settings
//! (2-column sections, Paths, Bundles, MCP OAuth/logs/custom form, Hooks,
//! Interface zoom/theme), Compat Import, Diagnostics, Tasks (master-detail
//! sub-agent inspector), Doctor, Instructions, Profiles, and Rewind.

use iced::widget::{
    button, center, column, container, mouse_area, opaque, row, scrollable, space, text,
    text_editor, text_input, toggler,
};
use iced::{Alignment, Background, Element, Fill, Length, Theme};
use quack_protocol::{
    CheckStatus, CompatKind, ContextZone, EgressKind, McpServerState, WriteScope,
};

use crate::AppInfo;
use crate::appinfo::{EgressEndpoint, SettingRowView};
use crate::assets::fonts;
use crate::domain::{
    DiffLineKind, SettingsSection, TimeSliceKind, classify_setting_section, compact_tokens,
    compute_spark_details, compute_time_breakdown, format_duration_ms, format_usd,
    split_diff_lines,
};
use crate::icons;
use crate::messages::{
    DiffViewMode, EgressTab, MemoryEditorTab, MemoryField, MemoryScopeFilter, Message, ModalKind,
    PaletteAction, StatsTab, UiForms,
};
use crate::session::SessionState;
use crate::theme::{self, NoticeTone, ThemePreference, Tokens};
use crate::widgets::markdown::CodeHighlights;
use crate::widgets::{
    badge,
    canvas::{context_gauge, meter_bar, usage_sparkline},
    hairline, kicker, status_dot,
};

pub const MODELS_SEARCH_ID: &str = "quack-models-search";
pub const PALETTE_SEARCH_ID: &str = "quack-palette-search";

pub fn view<'a>(
    modal: &'a ModalKind,
    session: &'a SessionState,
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
        ModalKind::Palette => ("Command Palette", 580.0, palette_body(session, forms, t)),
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
        ModalKind::Diagnostics => ("LSP Diagnostics", 720.0, diagnostics_body(session, t)),
        ModalKind::Tasks => ("Sub-Agent Runs", 820.0, tasks_body(session, forms, t)),
        ModalKind::Doctor => ("Environment Doctor", 680.0, doctor_body(session, t)),
        ModalKind::Instructions => (
            "Loaded Instruction Files",
            700.0,
            instructions_body(session, t),
        ),
        ModalKind::Profiles => ("Model Profiles", 700.0, profiles_body(session, t)),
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
    .max_height(660)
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
                "Tool probe for {}: {} (recommended: {})",
                probe.model, probe.summary, probe.recommended_mode
            ))
            .font(fonts::UI_SEMIBOLD)
            .size(14)
            .color(t.sky_ink),
        ]
        .spacing(4);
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
                                value: full_def,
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
    ]
    .spacing(8);

    let body: Element<'a, Message> = match forms.egress_tab {
        EgressTab::Policy => {
            let mut list = column![].spacing(10).width(Fill);
            if let Some(info) = &session.info {
                let eg = &info.egress;
                let sb = &info.sandbox;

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
                            kicker("OS SANDBOX", t.sky_ink),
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
                list = list.push(
                    container(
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
                                .wrapping(text::Wrapping::None),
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
                    )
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

    column![tabs, body].spacing(12).width(Fill).into()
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

    let mut diff_col = column![].spacing(4).width(Fill);
    for section in &edit.sections {
        for hunk in &section.hunks {
            diff_col = diff_col.push(
                container(text(&hunk.header).font(fonts::MONO).size(13).color(t.ink_3))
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
                        diff_col =
                            diff_col.push(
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
                        diff_col =
                            diff_col.push(row![left_cell, right_cell].spacing(4).width(Fill));
                    }
                }
            }
        }
    }

    column![
        top,
        scrollable(diff_col)
            .height(Length::Fixed(460.0))
            .style(theme::scrollable_paper),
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
// Command Palette (Ctrl/Cmd+K)
// ---------------------------------------------------------------------------

fn palette_body<'a>(
    session: &'a SessionState,
    forms: &'a UiForms,
    t: Tokens,
) -> Element<'a, Message> {
    let q = forms.palette_query.trim().to_ascii_lowercase();
    let mut entries: Vec<(&str, &str, PaletteAction)> = vec![
        (
            "Switch model",
            "Choose model or set default / small / planner",
            PaletteAction::OpenModal(ModalKind::Models),
        ),
        (
            "Try another model (fork & switch)",
            "Fork this session and pick a different model",
            PaletteAction::TryAnotherModel,
        ),
        (
            "Inspect context window",
            "View cached prefix, prune tail, or compact",
            PaletteAction::OpenModal(ModalKind::Context),
        ),
        (
            "Compact context now",
            "Summarize older turns into a carry",
            PaletteAction::CompactContext,
        ),
        (
            "Network boundary & Secret Shield",
            "Inspect egress ledger, Secret Shield, and offline mode",
            PaletteAction::OpenModal(ModalKind::Egress),
        ),
        (
            "Session telemetry & stats",
            "Cost, 3-band sparkline, timings & tools",
            PaletteAction::OpenModal(ModalKind::Stats),
        ),
        (
            "Shared memory notes",
            "View, create, or edit persistent notes",
            PaletteAction::OpenModal(ModalKind::Memory),
        ),
        (
            "Settings",
            "Paths, bundles, MCP servers, hooks, zoom & TOML",
            PaletteAction::OpenModal(ModalKind::Settings),
        ),
        (
            "Providers & local servers",
            "Scan localhost, set keys, or configure HTTP/proxy",
            PaletteAction::OpenSetup,
        ),
        (
            "New job",
            "Start a fresh session in this project",
            PaletteAction::NewJob,
        ),
        (
            "Branch conversation",
            "Fork this conversation into a copy",
            PaletteAction::ForkSession,
        ),
        (
            "Fork into git worktree",
            "Create a new branch worktree and open it",
            PaletteAction::ForkWorktree,
        ),
        (
            "Toggle Plan / Edit mode",
            "Switch work mode (Shift+Tab)",
            PaletteAction::ToggleWorkMode,
        ),
        (
            "Toggle Ask / Allow approvals",
            "Switch approval policy (Ctrl+Y)",
            PaletteAction::ToggleApprovalPolicy,
        ),
        (
            "Toggle YOLO mode",
            "Auto-approve edits and commands without the OS sandbox (Plan & deny rules still apply)",
            PaletteAction::ToggleYolo,
        ),
        (
            "Toggle OS sandbox",
            "Turn shell command sandbox on or off for this session",
            PaletteAction::ToggleSandbox,
        ),
        (
            "Cycle Field Thoughts visibility",
            "Hidden / Collapsed / Expanded (Ctrl+T)",
            PaletteAction::CycleReasoning,
        ),
        (
            "Rewind conversation or files",
            "Restore to an earlier prompt checkpoint (Esc Esc)",
            PaletteAction::OpenModal(ModalKind::Rewind),
        ),
        (
            "Undo last file edit",
            "Revert files changed by the last edit call",
            PaletteAction::UndoLast,
        ),
        (
            "Copy last assistant reply",
            "Copy the latest full Markdown reply (/copy)",
            PaletteAction::CopyLastReply,
        ),
        (
            "Copy last code block",
            "Copy the last fenced code block (/copy code)",
            PaletteAction::CopyLastCode,
        ),
        (
            "Sub-agent runs",
            "Inspect background agent traces & reports",
            PaletteAction::OpenModal(ModalKind::Tasks),
        ),
        (
            "LSP diagnostics",
            "Review language server errors and warnings",
            PaletteAction::OpenModal(ModalKind::Diagnostics),
        ),
        (
            "Model profiles",
            "Inspect or override prompt profile",
            PaletteAction::OpenModal(ModalKind::Profiles),
        ),
        (
            "Loaded instructions",
            "Inspect AGENTS.md files seen by the model",
            PaletteAction::OpenModal(ModalKind::Instructions),
        ),
        (
            "Environment doctor",
            "Run config and runtime diagnostics",
            PaletteAction::OpenModal(ModalKind::Doctor),
        ),
        (
            "Reload configuration",
            "Re-read TOML layers and rebuild session",
            PaletteAction::ReloadConfig,
        ),
        (
            "Export field notes (Markdown)",
            "Write transcript to a markdown file",
            PaletteAction::ExportMarkdown,
        ),
        (
            "Cycle Day / Night / Auto theme",
            "Switch survey color palette",
            PaletteAction::CycleTheme,
        ),
        (
            "Increase UI text scale",
            "Zoom interface larger (Ctrl/Cmd + =)",
            PaletteAction::ZoomIn,
        ),
        (
            "Decrease UI text scale",
            "Zoom interface smaller (Ctrl/Cmd + -)",
            PaletteAction::ZoomOut,
        ),
        (
            "Reset UI text scale",
            "Reset interface zoom to 100% (Ctrl/Cmd + 0)",
            PaletteAction::ResetZoom,
        ),
        (
            "Open another project folder…",
            "Pick a folder from disk",
            PaletteAction::OpenFolder,
        ),
    ];

    if !session.compat_folders.is_empty() {
        entries.insert(
            6,
            (
                "Import compatible folders",
                "Load discovered skills/commands from other coding agents",
                PaletteAction::OpenModal(ModalKind::Compat),
            ),
        );
    }

    let mut list = column![].spacing(4).width(Fill);
    for (title, desc, action) in entries {
        if !q.is_empty()
            && !title.to_ascii_lowercase().contains(&q)
            && !desc.to_ascii_lowercase().contains(&q)
        {
            continue;
        }
        list = list.push(
            button(
                column![
                    text(title).font(fonts::UI_SEMIBOLD).size(14.5).color(t.ink),
                    text(desc).font(fonts::UI).size(13).color(t.ink_3),
                ]
                .spacing(2),
            )
            .width(Fill)
            .padding([8, 12])
            .style(theme::btn_ghost)
            .on_press(Message::RunPaletteAction(action)),
        );
    }

    column![
        text_input("Type a command…", &forms.palette_query)
            .id(PALETTE_SEARCH_ID)
            .font(fonts::UI)
            .size(15)
            .padding([8, 12])
            .style(theme::field_input)
            .on_input(Message::PaletteQueryChanged),
        scrollable(list)
            .height(Length::Fixed(420.0))
            .style(theme::scrollable_paper),
    ]
    .spacing(10)
    .width(Fill)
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
        "Search all TOML settings, keys, and descriptions…",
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
            if found == 0 {
                content = content.push(
                    text("No settings match your filter.")
                        .font(fonts::PROSE_ITALIC)
                        .size(14.5)
                        .color(t.ink_3),
                );
            }
        } else {
            match active_sec {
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
                        ]
                        .spacing(8),
                    );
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

                    if forms.show_add_mcp {
                        content = content.push(render_add_mcp_form(forms, t));
                    }

                    for mcp in &info.mcp {
                        let live = session.mcp_servers.iter().find(|s| s.id == mcp.id);
                        let id = mcp.id.clone();
                        let id_restart = mcp.id.clone();
                        let id_log = mcp.id.clone();
                        let log_open = forms.expanded_mcp_logs.contains(&mcp.id);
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
                        if mcp.enabled {
                            actions = actions.push(
                                button(text("Restart").font(fonts::UI_MEDIUM).size(12.5))
                                    .padding([3, 8])
                                    .style(theme::btn_default)
                                    .on_press(Message::RestartMcp(id_restart)),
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

                        let mut card_col = column![
                            row![
                                column![
                                    row![
                                        text(&mcp.id).font(fonts::MONO_BOLD).size(14).color(t.ink),
                                        state_badge,
                                        if let Some(tr) = &mcp.transport {
                                            badge(tr, t.bg_soft, t.rule_soft, t.ink_3, true)
                                        } else {
                                            Element::from(space::horizontal().width(0))
                                        },
                                    ]
                                    .spacing(6)
                                    .align_y(Alignment::Center),
                                    text(&mcp.target)
                                        .font(fonts::MONO)
                                        .size(12.5)
                                        .color(t.ink_3),
                                ]
                                .spacing(2)
                                .width(Fill),
                                actions,
                            ]
                            .spacing(8)
                            .align_y(Alignment::Center),
                        ]
                        .spacing(5);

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
                                    text(&l.error).font(fonts::MONO).size(12.5).color(t.fail),
                                );
                            }
                            if log_open && !l.log.is_empty() {
                                card_col = card_col.push(
                                    container(
                                        text(l.log.join("\n"))
                                            .font(fonts::MONO)
                                            .size(12.5)
                                            .color(t.term_text),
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
                        for hook in &info.hooks {
                            let hid = hook.id.clone();
                            content = content.push(
                                container(
                                    row![
                                        column![
                                            row![
                                                text(&hook.id)
                                                    .font(fonts::MONO_BOLD)
                                                    .size(14)
                                                    .color(t.ink),
                                                badge(
                                                    &hook.state,
                                                    if hook.enabled {
                                                        t.ok_soft
                                                    } else {
                                                        t.bg_soft
                                                    },
                                                    if hook.enabled { t.ok } else { t.rule_soft },
                                                    if hook.enabled { t.ok } else { t.ink_3 },
                                                    true,
                                                ),
                                                if let Some(ev) = &hook.event {
                                                    badge(ev, t.sky_soft, t.sky, t.sky_ink, true)
                                                } else {
                                                    Element::from(space::horizontal().width(0))
                                                },
                                            ]
                                            .spacing(6)
                                            .align_y(Alignment::Center),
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
                                        if !hook.enabled && hook.can_toggle {
                                            button(text("Enable").font(fonts::UI_SEMIBOLD).size(13))
                                                .padding([4, 10])
                                                .style(theme::btn_primary)
                                                .on_press(Message::EnableHook {
                                                    id: hid,
                                                    replace_payload: None,
                                                })
                                                .into()
                                        } else {
                                            Element::from(space::horizontal().width(0))
                                        },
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
                            content = content.push(
                                row![
                                    text(&run.id).font(fonts::MONO_MEDIUM).size(13).color(t.ink),
                                    badge(&run.on, t.bg_soft, t.rule_soft, t.ink_2, true),
                                    badge(&run.outcome, t.sky_soft, t.sky, t.sky_ink, true),
                                    text(format!("{}ms", run.ms))
                                        .font(fonts::MONO)
                                        .size(12.5)
                                        .color(t.ink_3),
                                    text(run.message.as_deref().unwrap_or(""))
                                        .font(fonts::UI)
                                        .size(13)
                                        .color(t.ink_2)
                                        .width(Fill),
                                ]
                                .spacing(6)
                                .align_y(Alignment::Center),
                            );
                        }
                    }

                    content =
                        push_section_settings(content, info, SettingsSection::Extensions, forms, t);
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
    row_item: &'a SettingRowView,
    forms: &'a UiForms,
    t: Tokens,
) -> Element<'a, Message> {
    let key = row_item.key.clone();
    let control: Element<'a, Message> = if row_item.is_bool {
        let current = row_item.value.trim() == "true";
        toggler(current)
            .on_toggle_maybe((!row_item.locked).then_some(move |next| {
                Message::SettingsToggleBool {
                    key: key.clone(),
                    next,
                }
            }))
            .into()
    } else {
        let val = forms
            .settings_drafts
            .get(&row_item.key)
            .map(String::as_str)
            .unwrap_or(&row_item.value);
        let k_in = key.clone();
        let k_save = key.clone();
        row![
            text_input("", val)
                .font(fonts::MONO)
                .size(13.5)
                .padding([4, 8])
                .width(Length::Fixed(168.0))
                .style(theme::field_input)
                .on_input_maybe(
                    (!row_item.locked)
                        .then_some(move |v| Message::SettingsDraftChanged(k_in.clone(), v))
                )
                .on_submit(Message::SettingsSaveRow(key.clone())),
            button(text("Save").font(fonts::UI_MEDIUM).size(13))
                .padding([4, 9])
                .style(theme::btn_default)
                .on_press_maybe((!row_item.locked).then_some(Message::SettingsSaveRow(k_save))),
        ]
        .spacing(6)
        .align_y(Alignment::Center)
        .into()
    };

    container(
        row![
            column![
                row![
                    text(&row_item.key)
                        .font(fonts::MONO_MEDIUM)
                        .size(13.5)
                        .color(t.ink),
                    badge(&row_item.origin, t.bg_soft, t.rule_soft, t.ink_3, true),
                ]
                .spacing(6),
                text(&row_item.description)
                    .font(fonts::UI)
                    .size(13)
                    .color(t.ink_3),
            ]
            .spacing(2)
            .width(Fill),
            control,
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    )
    .padding([7, 10])
    .width(Fill)
    .style(theme::tool_card)
    .into()
}

fn render_add_mcp_form<'a>(forms: &'a UiForms, t: Tokens) -> Element<'a, Message> {
    let can_save = !forms.mcp_id.trim().is_empty()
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
                .on_press(Message::McpFormHttp(false)),
            button(text("http (remote URL)").font(fonts::MONO).size(13))
                .padding([3, 9])
                .style(theme::btn_pill(forms.mcp_http))
                .on_press(Message::McpFormHttp(true)),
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
                .on_input(Message::McpFormId),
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
                text_input("Arguments (space-separated)", &forms.mcp_args)
                    .font(fonts::MONO)
                    .size(13.5)
                    .padding([6, 9])
                    .width(Fill)
                    .style(theme::field_input)
                    .on_input(Message::McpFormArgs),
            ]
            .spacing(6),
        );
    }

    form = form.push(row![
        space::horizontal(),
        button(text("Save server").font(fonts::UI_SEMIBOLD).size(13.5))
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

fn diagnostics_body<'a>(session: &'a SessionState, t: Tokens) -> Element<'a, Message> {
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

    if session.lsp_diagnostics.is_empty() {
        list = list.push(
            text("No active LSP diagnostics reported.")
                .font(fonts::PROSE_ITALIC)
                .size(15.5)
                .color(t.ink_3),
        );
    } else {
        for item in &session.lsp_diagnostics {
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
                            text(format!("{}:{}:{}", item.path, item.line, item.column))
                                .font(fonts::MONO)
                                .size(13)
                                .color(t.ink_2),
                            space::horizontal(),
                            text(&item.server)
                                .font(fonts::MONO)
                                .size(12.5)
                                .color(t.ink_3),
                        ]
                        .spacing(8),
                        text(&item.message).font(fonts::UI).size(14).color(t.ink),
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
            let line = match &step.result {
                Some(r) if !r.is_empty() && r != &step.summary => {
                    format!("{mark} {}  →  {r}", step.summary)
                }
                _ => format!("{mark} {}", step.summary),
            };
            detail = detail.push(
                text(line)
                    .font(fonts::MONO)
                    .size(13)
                    .color(col)
                    .width(Fill)
                    .wrapping(text::Wrapping::WordOrGlyph),
            );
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
            container(
                text(&run.text)
                    .font(fonts::PROSE)
                    .size(15)
                    .line_height(1.5)
                    .color(t.ink),
            )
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

fn instructions_body<'a>(session: &'a SessionState, t: Tokens) -> Element<'a, Message> {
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
                        ]
                        .spacing(8),
                        text(if f.text.len() > 600 {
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

fn profiles_body<'a>(session: &'a SessionState, t: Tokens) -> Element<'a, Message> {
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
            let pid = p.id.clone();
            list = list.push(
                container(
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
                            .on_press_maybe((!is_active).then_some(Message::SelectProfile(pid))),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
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
