//! Workspace header over a 3px double rule and 3px Waterline context fill bar.

use iced::widget::{button, column, container, row, space, text, text_input};
use iced::{Alignment, Element, Fill, Length, Padding, Theme};
use quack_protocol::ApprovalPolicy;

use crate::assets::fonts;
use crate::domain::project_name;
use crate::icons;
use crate::messages::{Message, ModalKind, UiForms};
use crate::session::SessionState;
use crate::theme::{self, NoticeTone, ThemePreference, Tokens};
use crate::widgets::{TipPosition, badge, canvas::waterline, double_rule, status_dot, tip};

pub const HEADER_RENAME_ID: &str = "quack-header-rename";

#[allow(clippy::too_many_arguments)]
pub fn view<'a>(
    session: &'a SessionState,
    forms: &'a UiForms,
    compact_left: bool,
    context_rail_open: bool,
    attention_count: usize,
    theme_pref: ThemePreference,
    theme: &Theme,
) -> Element<'a, Message> {
    let t = Tokens::from_theme(theme);
    let project = project_name(session.workspace_root());
    let awaiting = session.awaiting_decision();
    let modal_blocked = awaiting || session.trust.is_some();
    let display_title = if session.title.trim().is_empty() {
        "New job"
    } else {
        session.title.trim()
    };

    // Keep the optional compact menu button in a fixed leading slot so resizing
    // across `compact_left` never shifts the inline rename `text_input`.
    let menu_slot: Element<'a, Message> = if compact_left {
        let mut menu_content = row![
            icons::menu(14.0, Some(t.ink_2)),
            text("Projects").font(fonts::UI_SEMIBOLD).size(14),
        ]
        .spacing(6)
        .align_y(Alignment::Center);
        if attention_count > 0 {
            menu_content = menu_content.push(badge(
                attention_count.to_string(),
                t.duck_soft,
                t.duck_line,
                t.duck_ink,
                true,
            ));
        }
        container(
            button(menu_content)
                .padding([5, 10])
                .style(theme::btn_default)
                .on_press(Message::ToggleLeftRail),
        )
        .padding(Padding {
            right: 8.0,
            ..Padding::ZERO
        })
        .into()
    } else {
        container(row![]).into()
    };

    // Inline click-to-rename session title.
    let title_widget: Element<'a, Message> = if forms.renaming_title {
        text_input("Session title…", &forms.rename_draft)
            .id(HEADER_RENAME_ID)
            .font(fonts::PROSE_SEMIBOLD)
            .size(16)
            .padding([4, 8])
            .width(Length::Fixed(220.0))
            .style(theme::field_input)
            .on_input(Message::RenameChanged)
            .on_submit(Message::CommitRename)
            .into()
    } else {
        let can_rename = !session.closed && !session.starting && !awaiting;
        let btn = button(
            text(display_title)
                .font(fonts::PROSE_SEMIBOLD)
                .size(16)
                .color(t.ink)
                .wrapping(text::Wrapping::None),
        )
        .padding([4, 7])
        .style(theme::btn_ghost)
        .on_press_maybe(can_rename.then_some(Message::StartRename));
        tip(btn, "Click to rename job", TipPosition::Bottom)
    };

    // Project name + git branch pill.
    let mut title_meta = row![
        title_widget,
        text(project).font(fonts::UI).size(14).color(t.ink_3),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    if let Some(branch) = session.info.as_ref().and_then(|i| i.branch.as_deref()) {
        title_meta = title_meta.push(badge(branch, t.bg_soft, t.rule_soft, t.ink_2, true));
    }

    let left_row = row![menu_slot, title_meta].align_y(Alignment::Center);

    // Right side instrument controls.
    let mut right_row = row![].spacing(6).align_y(Alignment::Center);

    // LSP diagnostics badge when any errors/warnings exist.
    let (diag_err, diag_warn) = session.diagnostics_counts;
    if diag_err > 0 || diag_warn > 0 {
        let tone = if diag_err > 0 {
            NoticeTone::Error
        } else {
            NoticeTone::Warn
        };
        let label = format!("E:{diag_err} W:{diag_warn}");
        right_row = right_row.push(tip(
            button(text(label).font(fonts::MONO).size(13))
                .padding([4, 9])
                .style(theme::btn_pill_tone(tone))
                .on_press_maybe((!awaiting).then_some(Message::OpenModal(ModalKind::Diagnostics))),
            "Inspect LSP diagnostics",
            TipPosition::Bottom,
        ));
    }

    // Boundary / Egress & Secret Shield pill.
    if let Some(egress) = session.info.as_ref().map(|i| &i.egress) {
        let active_provider = session
            .current_model
            .as_deref()
            .and_then(|m| m.split('/').next());
        let active_local = active_provider
            .and_then(|id| egress.providers.iter().find(|p| p.id == id))
            .is_some_and(|p| p.local);
        let remote_mcp = egress.mcp_remote.iter().filter(|m| m.enabled).count();
        let (label, tone) = if egress.offline {
            ("Offline", NoticeTone::Success)
        } else if active_local && remote_mcp == 0 {
            ("Local", NoticeTone::Success)
        } else {
            ("Bounded", NoticeTone::Sky)
        };
        let shield_events =
            session.egress_stats.redacted_count + session.egress_stats.blocked_count;
        let sandbox_weak = session.sandbox_off
            || session.approvals == ApprovalPolicy::Yolo
            || session
                .info
                .as_ref()
                .is_some_and(|i| !i.sandbox.os_supported);

        let mut pill_row = row![
            icons::shield(
                12.0,
                Some(if tone == NoticeTone::Success {
                    t.ok
                } else {
                    t.sky_ink
                })
            ),
            text(label).font(fonts::UI_SEMIBOLD).size(13),
        ]
        .spacing(5)
        .align_y(Alignment::Center);

        if shield_events > 0 {
            pill_row = pill_row.push(
                text(format!("· {shield_events}"))
                    .font(fonts::MONO)
                    .size(12.5),
            );
        }
        if sandbox_weak {
            pill_row = pill_row.push(
                text("· no sandbox")
                    .font(fonts::UI_MEDIUM)
                    .size(12.5)
                    .color(t.fail),
            );
        }

        right_row = right_row.push(tip(
            button(pill_row)
                .padding([4, 9])
                .style(theme::btn_pill_tone(tone))
                .on_press_maybe((!awaiting).then_some(Message::OpenModal(ModalKind::Egress))),
            "Network boundary, sandbox & Secret Shield",
            TipPosition::Bottom,
        ));
    }

    right_row = right_row.push(tip(
        button(
            row![
                icons::memory(13.0, Some(t.ink_2)),
                text("Memory").font(fonts::UI_MEDIUM).size(13.5),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        )
        .padding([5, 9])
        .style(theme::btn_ghost)
        .on_press_maybe((!modal_blocked).then_some(Message::OpenModal(ModalKind::Memory))),
        "Shared project & global memory notes",
        TipPosition::Bottom,
    ));

    right_row = right_row.push(tip(
        button(
            row![
                icons::command(13.0, Some(t.ink_2)),
                text("Ctrl+K").font(fonts::MONO).size(12.5).color(t.ink_3),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        )
        .padding([5, 8])
        .style(theme::btn_ghost)
        .on_press_maybe(
            session
                .trust
                .is_none()
                .then_some(Message::OpenModal(ModalKind::Palette)),
        ),
        "Command palette (Ctrl/Cmd+K)",
        TipPosition::Bottom,
    ));

    right_row = right_row.push(tip(
        button(
            row![
                icons::server(
                    13.0,
                    Some(if session.current_model.is_none() {
                        t.duck_ink
                    } else {
                        t.ink_2
                    })
                ),
                text("Providers").font(fonts::UI_MEDIUM).size(13.5),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        )
        .padding([5, 9])
        .style({
            let setup_open = session.setup_open;
            move |th, st| {
                if setup_open {
                    theme::btn_pill(true)(th, st)
                } else {
                    theme::btn_ghost(th, st)
                }
            }
        })
        .on_press_maybe((!modal_blocked).then_some(Message::ToggleSetup(!session.setup_open))),
        "Configure providers, local servers, and keys",
        TipPosition::Bottom,
    ));

    right_row = right_row.push(tip(
        button(icons::settings(14.0, Some(t.ink_2)))
            .padding([5, 7])
            .style(theme::btn_ghost)
            .on_press_maybe((!modal_blocked).then_some(Message::OpenModal(ModalKind::Settings))),
        "Settings",
        TipPosition::Bottom,
    ));

    right_row = right_row.push(tip(
        button(if t.is_dark {
            icons::moon(14.0, Some(t.duck))
        } else {
            icons::sun(14.0, Some(t.duck_ink))
        })
        .padding([5, 7])
        .style(theme::btn_ghost)
        .on_press(Message::CycleTheme),
        match theme_pref {
            ThemePreference::System => "Theme: Auto (click for Day)",
            ThemePreference::Light => "Theme: Day Survey (click for Night)",
            ThemePreference::Dark => "Theme: Night Survey (click for Auto)",
        },
        TipPosition::Bottom,
    ));

    // Live indicator dot when streaming.
    if session.is_busy() {
        right_row = right_row.push(status_dot(t.beak, 7.0));
    }

    right_row = right_row.push(tip(
        button(icons::sidebar(
            14.0,
            Some(if context_rail_open {
                t.sky_ink
            } else {
                t.ink_3
            }),
        ))
        .padding([5, 7])
        .style(theme::btn_ghost)
        .on_press_maybe((!awaiting).then_some(Message::ToggleContextRail)),
        if context_rail_open {
            "Hide Context rail"
        } else {
            "Show Context rail"
        },
        TipPosition::Bottom,
    ));

    let bar = container(
        row![left_row, space::horizontal(), right_row]
            .spacing(12)
            .align_y(Alignment::Center)
            .padding([0, 14]),
    )
    .width(Fill)
    .height(Length::Fixed(48.0))
    .align_y(Alignment::Center)
    .style(theme::panel);

    let (fill, _, near, _, _) = session
        .context_metrics()
        .unwrap_or((0.0, None, false, 0, 0));

    column![bar, double_rule(t), waterline(fill, near, t)]
        .width(Fill)
        .into()
}
