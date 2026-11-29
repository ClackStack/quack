//! Composer card over a 3px double rule, with multi-line Bitter `text_editor`
//! (`Enter` submits, `Shift+Enter` inserts newline), `@file`, `@file#symbol` and
//! `/command` quick suggestions, attachments, circular duck-yellow Send /
//! vermilion Stop button with live elapsed timer, and the per-session control
//! strip (`mode`, `permissions`, `model`, `small`/`planner` chips, `thinking`,
//! `context`).

use std::time::Instant;

use iced::border::Radius;
use iced::widget::{button, center_x, column, container, row, space, text, text_editor};
use iced::{Alignment, Background, Border, Color, Element, Fill, Length, Padding, Theme};
use quack_protocol::{ApprovalPolicy, WorkMode};

use crate::assets::fonts;
use crate::domain::{compact_tokens, format_duration_ms};
use crate::icons;
use crate::messages::{Message, ModalKind, UiForms};
use crate::session::SessionState;
use crate::theme::{self, NoticeTone, Tokens};
use crate::widgets::{TipPosition, double_rule, status_dot, tip};

pub fn view<'a>(
    session: &'a SessionState,
    forms: &'a UiForms,
    now: Instant,
    theme: &Theme,
) -> Element<'a, Message> {
    let t = Tokens::from_theme(theme);
    let busy = session.is_busy();
    let disabled = session.closed || session.starting || session.trust.is_some();
    let can_send = !disabled && !busy && session.current_model.is_some();

    let mut stack_col = column![].spacing(8).width(Fill);

    // Plan-ready acceptance bar when Plan mode finishes a turn.
    if session.plan_review_ready && session.work_mode == WorkMode::Plan && !busy {
        let bar = container(
            row![
                status_dot(t.duck, 8.0),
                text("Plan ready for review.")
                    .font(fonts::PROSE_SEMIBOLD)
                    .size(13.5)
                    .color(t.duck_ink)
                    .width(Fill),
                button(text("Accept plan").font(fonts::UI_SEMIBOLD).size(12.5))
                    .padding([5, 12])
                    .style(theme::btn_primary)
                    .on_press(Message::AcceptPlan(false)),
                button(
                    text("Accept & clear context")
                        .font(fonts::UI_MEDIUM)
                        .size(12)
                )
                .padding([5, 10])
                .style(theme::btn_default)
                .on_press(Message::AcceptPlan(true)),
                button(text("Return to Edit").font(fonts::UI_MEDIUM).size(12))
                    .padding([5, 10])
                    .style(theme::btn_ghost)
                    .on_press(Message::ExitPlanMode),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .padding([8, 12])
        .width(Fill)
        .style(theme::notice_box(NoticeTone::Warn));
        stack_col = stack_col.push(bar);
    }

    // Action error strip (recoverable IPC / command errors).
    if let Some(err) = &session.action_error {
        let bar = container(
            row![
                text(err)
                    .font(fonts::UI)
                    .size(12.5)
                    .color(t.fail)
                    .width(Fill),
                button(icons::close(12.0, Some(t.fail)))
                    .padding([3, 6])
                    .style(theme::btn_ghost)
                    .on_press(Message::DismissActionError),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .padding([7, 12])
        .width(Fill)
        .style(theme::notice_box(NoticeTone::Error));
        stack_col = stack_col.push(bar);
    }

    // Inline slash-command, `@file#symbol`, or `@file` suggestion bar.
    let draft_text = session.draft.text();
    if let Some(suggestions) = build_suggestions(&draft_text, session, t) {
        stack_col = stack_col.push(suggestions);
    }

    // Inline thinking-level selector popup (when opened from the thinking pill).
    if forms.thinking_picker_open && !session.reasoning_efforts.is_empty() {
        let mut strip = row![
            text("Thinking effort:")
                .font(fonts::UI_SEMIBOLD)
                .size(12)
                .color(t.ink_2),
            button(text("Default").font(fonts::UI_MEDIUM).size(12))
                .padding([4, 10])
                .style(theme::btn_pill(session.reasoning_effort.is_none()))
                .on_press(Message::SetReasoningEffort(None)),
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        for level in &session.reasoning_efforts {
            let active = session.reasoning_effort.as_deref() == Some(level.as_str());
            strip = strip.push(
                button(text(level).font(fonts::UI_MEDIUM).size(12))
                    .padding([4, 10])
                    .style(theme::btn_pill(active))
                    .on_press(Message::SetReasoningEffort(Some(level.clone()))),
            );
        }

        stack_col = stack_col.push(
            container(strip.wrap())
                .padding([8, 12])
                .width(Fill)
                .style(theme::raised_card),
        );
    }

    // Attached files / images chips row.
    if !session.attached_files.is_empty() || !session.attached_images.is_empty() {
        let mut chips = row![].spacing(6);
        for (idx, file) in session.attached_files.iter().enumerate() {
            chips = chips.push(attachment_chip(
                format!("@{file}"),
                Message::RemoveAttachedFile(idx),
                t,
            ));
        }
        for (idx, img) in session.attached_images.iter().enumerate() {
            let short = std::path::Path::new(img)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(img);
            chips = chips.push(attachment_chip(
                format!("img:{short}"),
                Message::RemoveAttachedImage(idx),
                t,
            ));
        }
        stack_col = stack_col.push(chips.wrap());
    }

    // Raised paper composer card containing Bitter text_editor + circular Send/Stop button.
    let placeholder = if session.closed {
        "Workspace closed — reopen from the rail…"
    } else if session.current_model.is_none() {
        "Choose a model or connect a provider to begin…"
    } else if busy {
        "Working… press Esc or click Stop to interrupt"
    } else {
        "Write field notes, ask a question, or type / for commands, @file#symbol for references… (Enter sends, Shift+Enter newline)"
    };

    let editor = text_editor(&session.draft)
        .placeholder(placeholder)
        .font(fonts::PROSE)
        .size(15)
        .padding([6, 8])
        .height(Length::Fixed(72.0))
        .on_action(Message::DraftAction)
        .key_binding(move |key_press| {
            let modifiers = key_press.modifiers;
            match text_editor::Binding::from_key_press(key_press) {
                Some(text_editor::Binding::Enter) if !modifiers.shift() && !modifiers.alt() => {
                    Some(text_editor::Binding::Custom(Message::SubmitPrompt))
                }
                binding => binding,
            }
        })
        .style(theme::composer_editor);

    let attach_btn = tip(
        button(icons::paperclip(15.0, Some(t.ink_2)))
            .padding([6, 7])
            .style(theme::btn_ghost)
            .on_press_maybe((!disabled).then_some(Message::PickAttachment)),
        "Attach file or image",
        TipPosition::Top,
    );

    let send_or_stop: Element<'a, Message> = if busy {
        let elapsed_ms = session
            .turn_started_at
            .map(|st| now.saturating_duration_since(st).as_millis() as u64)
            .unwrap_or(0);
        let stop_btn = tip(
            button(icons::stop(14.0, Some(Color::WHITE)))
                .width(Length::Fixed(34.0))
                .height(Length::Fixed(34.0))
                .style(theme::btn_stop_circle)
                .on_press(Message::InterruptTurn),
            "Stop generation (Esc)",
            TipPosition::Top,
        );
        if elapsed_ms >= 1_000 {
            row![
                text(format_duration_ms(elapsed_ms))
                    .font(fonts::MONO)
                    .size(11.5)
                    .color(t.ink_3),
                stop_btn,
            ]
            .spacing(6)
            .align_y(Alignment::Center)
            .into()
        } else {
            stop_btn
        }
    } else {
        let has_content = !draft_text.trim().is_empty()
            || !session.attached_files.is_empty()
            || !session.attached_images.is_empty();
        tip(
            button(icons::send(15.0, Some(t.duck_deep_ink)))
                .width(Length::Fixed(34.0))
                .height(Length::Fixed(34.0))
                .style(theme::btn_send_circle)
                .on_press_maybe((can_send && has_content).then_some(Message::SubmitPrompt)),
            "Send (Enter)",
            TipPosition::Top,
        )
    };

    let composer_card = container(
        row![
            editor,
            column![
                space::vertical(),
                row![attach_btn, send_or_stop]
                    .spacing(6)
                    .align_y(Alignment::Center)
            ]
            .height(Length::Fixed(72.0)),
        ]
        .spacing(8)
        .align_y(Alignment::End),
    )
    .padding([8, 12])
    .width(Fill)
    .style(theme::raised_card);

    stack_col = stack_col.push(composer_card);

    // Per-session control strip right underneath the composer card (matching TUI & DESIGN.md).
    let controls = control_strip(session, disabled, busy, t);
    stack_col = stack_col.push(controls);

    let inner = center_x(
        container(stack_col)
            .max_width(780)
            .width(Fill)
            .padding(Padding {
                top: 10.0,
                right: 20.0,
                bottom: 12.0,
                left: 20.0,
            }),
    )
    .width(Fill);

    column![
        double_rule(t),
        container(inner).width(Fill).style(theme::panel),
    ]
    .width(Fill)
    .into()
}

fn short_model_name(full: &str) -> &str {
    full.rsplit('/').next().unwrap_or(full)
}

fn control_strip<'a>(
    session: &'a SessionState,
    disabled: bool,
    busy: bool,
    t: Tokens,
) -> Element<'a, Message> {
    let next_work = match session.work_mode {
        WorkMode::Edit => WorkMode::Plan,
        WorkMode::Plan => WorkMode::Edit,
    };
    let mode_label = match session.work_mode {
        WorkMode::Edit => "Mode: Edit",
        WorkMode::Plan => "Mode: Plan",
    };

    let next_approval = match session.approvals {
        ApprovalPolicy::Ask => ApprovalPolicy::Allow,
        _ => ApprovalPolicy::Ask,
    };
    let approval_label = format!("Approvals: {}", session.approvals.label());

    let model_label = session.current_model.as_deref().unwrap_or("Choose model…");

    let mut left_controls = row![
        tip(
            button(text(mode_label).font(fonts::UI_MEDIUM).size(12))
                .padding([4, 11])
                .style(theme::btn_pill(session.work_mode == WorkMode::Plan))
                .on_press_maybe((!disabled).then_some(Message::SetWorkMode(next_work))),
            "Toggle Edit / Plan mode (Shift+Tab)",
            TipPosition::Top,
        ),
        tip(
            button(text(approval_label).font(fonts::UI_MEDIUM).size(12))
                .padding([4, 11])
                .style(theme::btn_pill(session.approvals != ApprovalPolicy::Ask))
                .on_press_maybe((!disabled).then_some(Message::SetApprovalPolicy(next_approval))),
            "Toggle Ask / Allow approvals (Ctrl+Y)",
            TipPosition::Top,
        ),
        tip(
            button(
                row![
                    status_dot(
                        if busy {
                            t.beak
                        } else if session.current_model.is_some() {
                            t.sky
                        } else {
                            t.duck
                        },
                        6.0
                    ),
                    text(model_label)
                        .font(fonts::MONO)
                        .size(11.5)
                        .wrapping(text::Wrapping::None),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding([4, 11])
            .style(theme::btn_pill(busy || session.current_model.is_none()))
            .on_press_maybe((!disabled).then_some(Message::OpenModal(ModalKind::Models))),
            "Switch model or assign default / small / planner roles",
            TipPosition::Top,
        ),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    if let Some(info) = &session.info {
        if let Some(small) = info.small_model.as_deref() {
            left_controls = left_controls.push(tip(
                button(
                    text(format!("small: {}", short_model_name(small)))
                        .font(fonts::MONO)
                        .size(10.5),
                )
                .padding([3, 8])
                .style(theme::btn_ghost)
                .on_press_maybe((!disabled).then_some(Message::OpenModal(ModalKind::Models))),
                format!("Small model role: {small}"),
                TipPosition::Top,
            ));
        }
        if let Some(planner) = info.planner_model.as_deref() {
            left_controls = left_controls.push(tip(
                button(
                    text(format!("planner: {}", short_model_name(planner)))
                        .font(fonts::MONO)
                        .size(10.5),
                )
                .padding([3, 8])
                .style(theme::btn_ghost)
                .on_press_maybe((!disabled).then_some(Message::OpenModal(ModalKind::Models))),
                format!("Planner model role: {planner}"),
                TipPosition::Top,
            ));
        }
    }

    if !session.reasoning_efforts.is_empty() {
        let effort_label = match &session.reasoning_effort {
            Some(e) => format!("Thinking: {e}"),
            None => "Thinking: default".to_owned(),
        };
        left_controls = left_controls.push(tip(
            button(text(effort_label).font(fonts::UI_MEDIUM).size(12))
                .padding([4, 10])
                .style(theme::btn_pill(session.reasoning_effort.is_some()))
                .on_press_maybe((!disabled).then_some(Message::ToggleThinkingPicker)),
            "Choose reasoning effort level",
            TipPosition::Top,
        ));
    }

    // Context meter chip on the right.
    let (ctx_label, ctx_near) = match session.context_metrics() {
        Some((fill, _, near, used, base)) => (
            format!(
                "{}% · {}/{}",
                (fill * 100.0).round() as u32,
                compact_tokens(u64::from(used)),
                compact_tokens(u64::from(base))
            ),
            near,
        ),
        None => ("Context".to_owned(), false),
    };

    let right_chip = tip(
        button(text(ctx_label).font(fonts::MONO).size(11.5))
            .padding([4, 10])
            .style(theme::btn_pill(ctx_near))
            .on_press_maybe((!disabled).then_some(Message::OpenModal(ModalKind::Context))),
        "Inspect context segments, prune tail, or compact",
        TipPosition::Top,
    );

    row![left_controls.wrap(), space::horizontal(), right_chip]
        .spacing(8)
        .align_y(Alignment::Center)
        .width(Fill)
        .into()
}

fn build_suggestions<'a>(
    draft: &str,
    session: &'a SessionState,
    t: Tokens,
) -> Option<Element<'a, Message>> {
    let trimmed = draft.trim_start();
    if trimmed.starts_with('/') && !trimmed.contains('\n') && !trimmed.contains(' ') {
        let q = trimmed[1..].to_ascii_lowercase();
        let builtins: &[(&str, &str)] = &[
            ("models", "Switch model or configure roles"),
            ("context", "Inspect context window & compact"),
            ("compact", "Summarize older conversation now"),
            ("stats", "Session usage, cost, and timings"),
            ("egress", "Network boundary & Secret Shield"),
            ("memory", "View or edit shared memory notes"),
            ("settings", "Configure settings, MCP & hooks"),
            ("plan", "Switch to Plan mode"),
            ("edit", "Switch to Edit mode"),
            ("new", "Start a fresh job in this project"),
            ("fork", "Branch this conversation"),
            ("worktree", "Fork into a new git worktree"),
            ("rewind", "Rewind conversation or files"),
            ("undo", "Undo the last file edit"),
            ("copy", "Copy last reply (`/copy code` for last code block)"),
            (
                "compat",
                "Review & import compatible skills/commands folders",
            ),
            ("sandbox", "Toggle OS sandbox for this session"),
            ("yolo", "Auto-approve all tool calls for this session"),
            ("doctor", "Run environment checks"),
            ("diagnostics", "Show LSP diagnostics"),
            ("tasks", "Inspect sub-agent runs"),
            ("profiles", "Switch model prompt profile"),
            ("instructions", "Inspect loaded AGENTS.md files"),
            ("reload", "Reload workspace configuration"),
            ("theme", "Cycle Day / Night / Auto theme"),
        ];

        let mut matches: Vec<(String, String)> = builtins
            .iter()
            .filter(|(cmd, _)| q.is_empty() || cmd.contains(&q))
            .map(|(cmd, desc)| (format!("/{cmd}"), (*desc).to_owned()))
            .collect();

        for skill in &session.skills {
            if q.is_empty() || skill.name.to_ascii_lowercase().contains(&q) {
                matches.push((format!("/{}", skill.name), skill.description.clone()));
            }
        }
        for cmd in &session.commands {
            if q.is_empty() || cmd.name.to_ascii_lowercase().contains(&q) {
                matches.push((format!("/{}", cmd.name), cmd.description.clone()));
            }
        }
        for prompt in &session.mcp_prompts {
            if q.is_empty() || prompt.name.to_ascii_lowercase().contains(&q) {
                matches.push((format!("/{}", prompt.name), prompt.description.clone()));
            }
        }

        if matches.is_empty() {
            return None;
        }
        let mut list = row![].spacing(6);
        for (cmd, desc) in matches.into_iter().take(8) {
            let insert = cmd.clone();
            list = list.push(tip(
                button(text(cmd).font(fonts::MONO).size(11.5).color(t.sky_ink))
                    .padding([4, 9])
                    .style(theme::btn_default)
                    .on_press(Message::InsertSlash(insert)),
                desc,
                TipPosition::Top,
            ));
        }
        return Some(
            container(list.wrap())
                .padding([6, 10])
                .width(Fill)
                .style(theme::soft_card)
                .into(),
        );
    }

    // Check `@path#symbol` mention at the tail of the draft first.
    if let Some(last_token) = draft.split_whitespace().last()
        && let Some(rest) = last_token.strip_prefix('@')
    {
        if let Some((path, sym_q)) = rest.split_once('#')
            && session.symbol_target_path.as_deref() == Some(path)
            && !session.symbol_cache.is_empty()
        {
            let q = sym_q.to_ascii_lowercase();
            let syms: Vec<_> = session
                .symbol_cache
                .iter()
                .filter(|s| q.is_empty() || s.name.to_ascii_lowercase().contains(&q))
                .take(8)
                .collect();
            if !syms.is_empty() {
                let mut list = row![].spacing(6);
                for sym in syms {
                    let p = path.to_owned();
                    let name = sym.name.clone();
                    let tip_label = if sym.signature.is_empty() {
                        format!("{} · L{}-{}", sym.kind, sym.start, sym.end)
                    } else {
                        format!("L{}-{} · {}", sym.start, sym.end, sym.signature)
                    };
                    list = list.push(tip(
                        button(
                            row![
                                text(format!("#{}", sym.name))
                                    .font(fonts::MONO_MEDIUM)
                                    .size(11.5)
                                    .color(t.sky_ink),
                                text(&sym.kind).font(fonts::MONO).size(10).color(t.ink_3),
                            ]
                            .spacing(5)
                            .align_y(Alignment::Center),
                        )
                        .padding([4, 9])
                        .style(theme::btn_default)
                        .on_press(Message::InsertSymbolMention {
                            path: p,
                            symbol: name,
                        }),
                        tip_label,
                        TipPosition::Top,
                    ));
                }
                return Some(
                    container(list.wrap())
                        .padding([6, 10])
                        .width(Fill)
                        .style(theme::soft_card)
                        .into(),
                );
            }
        }

        // Plain `@file` mention autocomplete.
        if !session.workspace_files.is_empty() {
            let q = rest.to_ascii_lowercase();
            let files: Vec<&String> = session
                .workspace_files
                .iter()
                .filter(|f| q.is_empty() || f.to_ascii_lowercase().contains(&q))
                .take(8)
                .collect();
            if files.is_empty() {
                return None;
            }
            let mut list = row![].spacing(6);
            for f in files {
                let path = f.clone();
                list = list.push(
                    button(
                        text(format!("@{f}"))
                            .font(fonts::MONO)
                            .size(11.5)
                            .color(t.sky_ink),
                    )
                    .padding([4, 9])
                    .style(theme::btn_default)
                    .on_press(Message::InsertMention(path)),
                );
            }
            return Some(
                container(list.wrap())
                    .padding([6, 10])
                    .width(Fill)
                    .style(theme::soft_card)
                    .into(),
            );
        }
    }

    None
}

fn attachment_chip<'a>(label: String, on_remove: Message, t: Tokens) -> Element<'a, Message> {
    container(
        row![
            text(label).font(fonts::MONO).size(11.5).color(t.sky_ink),
            button(icons::close(11.0, Some(t.ink_3)))
                .padding(2)
                .style(theme::btn_ghost)
                .on_press(on_remove),
        ]
        .spacing(5)
        .align_y(Alignment::Center),
    )
    .padding([2, 8])
    .style(move |_theme: &Theme| container::Style {
        background: Some(Background::Color(t.sky_soft)),
        border: Border {
            color: Color { a: 0.45, ..t.sky },
            width: 1.0,
            radius: Radius::from(6.0),
        },
        ..Default::default()
    })
    .into()
}
