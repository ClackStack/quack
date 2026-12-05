//! Composer card over a 3px double rule, with multi-line Bitter `text_editor`
//! (`Enter` submits, `Shift+Enter` inserts newline), `@file`, `@file#symbol` and
//! `/command` quick suggestions, attachments, circular duck-yellow Send /
//! vermilion Stop button with live elapsed timer, and the per-session control
//! strip (`mode`, `permissions`, `model`, `small`/`planner` chips, `thinking`,
//! `context`).

use std::time::Instant;

use iced::border::Radius;
use iced::keyboard;
use iced::widget::{button, center_x, column, container, row, space, text, text_editor};
use iced::{Alignment, Background, Border, Color, Element, Fill, Length, Padding, Theme};
use quack_protocol::{ApprovalPolicy, WorkMode};

use crate::assets::fonts;
use crate::commands::{ComposerSuggestion, composer_suggestions};
use crate::domain::{compact_snippet, compact_tokens, format_duration_ms};
use crate::icons;
use crate::messages::{Message, ModalKind, UiForms};
use crate::session::SessionState;
use crate::theme::{self, NoticeTone, Tokens};
use crate::widgets::{TipPosition, double_rule, status_dot, tip};

pub const COMPOSER_EDITOR_ID: &str = "quack-composer-editor";

pub fn view<'a>(
    session: &'a SessionState,
    forms: &'a UiForms,
    now: Instant,
    theme: &Theme,
) -> Element<'a, Message> {
    let t = Tokens::from_theme(theme);
    let busy = session.is_busy();
    let disabled = session.closed || session.starting || session.trust.is_some();
    let can_send = !disabled && session.current_model.is_some();

    // Group all conditional above-composer banners into a single always-present
    // slot so appearing/disappearing banners never shift `composer_card`'s child
    // index and drop `text_editor` focus during iced's positional `Tree::diff`.
    let mut top_banners = column![].spacing(8).width(Fill);
    let mut has_banners = false;

    // Plan-ready acceptance bar after an explicit submission finishes.
    if session.plan_review.is_some() && session.work_mode == WorkMode::Plan && !busy {
        let bar = container(
            row![
                status_dot(t.duck, 8.0),
                text("Plan ready for review.")
                    .font(fonts::PROSE_SEMIBOLD)
                    .size(15)
                    .color(t.duck_ink)
                    .width(Fill),
                button(text("Accept plan").font(fonts::UI_SEMIBOLD).size(14))
                    .padding([5, 12])
                    .style(theme::btn_primary)
                    .on_press(Message::AcceptPlan(false)),
                button(
                    text("Accept & clear context")
                        .font(fonts::UI_MEDIUM)
                        .size(13.5)
                )
                .padding([5, 10])
                .style(theme::btn_default)
                .on_press(Message::AcceptPlan(true)),
                button(text("Return to Edit").font(fonts::UI_MEDIUM).size(13.5))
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
        top_banners = top_banners.push(bar);
        has_banners = true;
    }

    // Action error strip for recoverable command errors.
    if let Some(err) = &session.action_error {
        let bar = container(
            row![
                text(err).font(fonts::UI).size(14).color(t.fail).width(Fill),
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
        top_banners = top_banners.push(bar);
        has_banners = true;
    }

    // External-edit conflict warning after Undo / Rewind, offering a force-overwrite action.
    if !session.restore_conflicts.is_empty() && session.pending_restore.is_some() {
        let files_list = session.restore_conflicts.join(", ");
        let bar = container(
            row![
                column![
                    text("External file edits prevented restore")
                        .font(fonts::UI_SEMIBOLD)
                        .size(13.5)
                        .color(t.duck_ink),
                    text(format!("Modified outside quack: {files_list}"))
                        .font(fonts::MONO)
                        .size(12.5)
                        .color(t.ink_2)
                        .width(Fill)
                        .wrapping(text::Wrapping::WordOrGlyph),
                ]
                .spacing(2)
                .width(Fill),
                button(
                    text("Overwrite external changes")
                        .font(fonts::UI_SEMIBOLD)
                        .size(13),
                )
                .padding([5, 10])
                .style(theme::btn_danger)
                .on_press(Message::ForceRetryRestore),
                button(icons::close(12.0, Some(t.duck_ink)))
                    .padding([3, 6])
                    .style(theme::btn_ghost)
                    .on_press(Message::DismissRestoreConflict),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .padding([8, 12])
        .width(Fill)
        .style(theme::notice_box(NoticeTone::Warn));
        top_banners = top_banners.push(bar);
        has_banners = true;
    }

    // Inline slash-command, `@file#symbol`, or `@file` suggestion bar.
    let draft_text = session.draft.text();
    let dismissed = forms.suggestions_dismissed_for.as_deref() == Some(draft_text.as_str());
    let suggestion_items = if dismissed {
        Vec::new()
    } else {
        composer_suggestions(&draft_text, session)
    };
    let has_suggestions = !suggestion_items.is_empty();
    if let Some(suggestions) = build_suggestions(&suggestion_items, forms.suggestion_index, t) {
        top_banners = top_banners.push(suggestions);
        has_banners = true;
    }

    // Inline approvals selector popup (when opened from the Approvals pill).
    if forms.approvals_picker_open {
        let mut strip = row![
            text("Approvals:")
                .font(fonts::UI_SEMIBOLD)
                .size(13.5)
                .color(t.ink_2),
            tip(
                button(text("Ask").font(fonts::UI_MEDIUM).size(13.5))
                    .padding([4, 10])
                    .style(theme::btn_pill(session.approvals == ApprovalPolicy::Ask))
                    .on_press(Message::SetApprovalPolicy(ApprovalPolicy::Ask)),
                "Ask before unapproved edits and commands",
                TipPosition::Top,
            ),
            tip(
                button(text("Allow").font(fonts::UI_MEDIUM).size(13.5))
                    .padding([4, 10])
                    .style(theme::btn_pill(session.approvals == ApprovalPolicy::Allow))
                    .on_press(Message::SetApprovalPolicy(ApprovalPolicy::Allow)),
                "Auto-approve eligible edits and commands inside the OS sandbox",
                TipPosition::Top,
            ),
            tip(
                button(text("YOLO").font(fonts::UI_SEMIBOLD).size(13.5))
                    .padding([4, 10])
                    .style(if session.approvals == ApprovalPolicy::Yolo {
                        theme::btn_pill_tone(NoticeTone::Error)
                    } else {
                        theme::btn_pill_tone(NoticeTone::Info)
                    })
                    .on_press(Message::SetApprovalPolicy(ApprovalPolicy::Yolo)),
                "Auto-approve edits and commands without the OS sandbox (Plan & deny rules still apply)",
                TipPosition::Top,
            ),
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        if matches!(
            session.approvals,
            ApprovalPolicy::AutoEdit | ApprovalPolicy::ReadOnly
        ) {
            let active_policy = session.approvals;
            strip = strip.push(
                button(
                    text(active_policy.label())
                        .font(fonts::UI_MEDIUM)
                        .size(13.5),
                )
                .padding([4, 10])
                .style(theme::btn_pill(true))
                .on_press(Message::SetApprovalPolicy(active_policy)),
            );
        }

        top_banners = top_banners.push(
            container(
                column![
                    strip.wrap(),
                    text("Plan mode and deny rules still hold; YOLO runs commands without the OS sandbox.")
                        .font(fonts::UI)
                        .size(12.5)
                        .color(t.ink_3),
                ]
                .spacing(6),
            )
            .padding([8, 12])
            .width(Fill)
            .style(theme::raised_card),
        );
        has_banners = true;
    }

    // Inline thinking-level selector popup (when opened from the thinking pill).
    if forms.thinking_picker_open && !session.reasoning_efforts.is_empty() {
        let mut strip = row![
            text("Thinking effort:")
                .font(fonts::UI_SEMIBOLD)
                .size(13.5)
                .color(t.ink_2),
            button(text("Default").font(fonts::UI_MEDIUM).size(13.5))
                .padding([4, 10])
                .style(theme::btn_pill(session.reasoning_effort.is_none()))
                .on_press(Message::SetReasoningEffort(None)),
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        for level in &session.reasoning_efforts {
            let active = session.reasoning_effort.as_deref() == Some(level.as_str());
            strip = strip.push(
                button(text(level).font(fonts::UI_MEDIUM).size(13.5))
                    .padding([4, 10])
                    .style(theme::btn_pill(active))
                    .on_press(Message::SetReasoningEffort(Some(level.clone()))),
            );
        }

        top_banners = top_banners.push(
            container(strip.wrap())
                .padding([8, 12])
                .width(Fill)
                .style(theme::raised_card),
        );
        has_banners = true;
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
        top_banners = top_banners.push(chips.wrap());
        has_banners = true;
    }

    let is_steer = busy && (session.steer_mode || draft_text.trim_start().starts_with('!'));

    // Raised paper composer card containing Bitter text_editor + circular Send/Stop button.
    let placeholder = if session.closed {
        "Workspace closed — reopen from the rail…"
    } else if session.current_model.is_none() {
        "Choose a model or connect a provider to begin…"
    } else if busy && session.steer_mode {
        "Steer this turn at the next step (Enter sends, Tab switches back to queue)…"
    } else if busy {
        "Start input with '!' to steer this turn, or type to queue next turn (Esc stops)…"
    } else {
        "Write field notes, ask a question, or type / for commands, @file#symbol for references… (Enter sends, Shift+Enter newline)"
    };

    let keep_focus_on_esc = busy
        || has_suggestions
        || forms.approvals_picker_open
        || forms.thinking_picker_open
        || forms.inline_rewind_item.is_some();
    let editor = text_editor(&session.draft)
        .id(COMPOSER_EDITOR_ID)
        .placeholder(placeholder)
        .font(fonts::PROSE)
        .size(16.5)
        .padding([6, 8])
        .height(Length::Fixed(72.0))
        .on_action(Message::DraftAction)
        .key_binding(move |key_press| {
            let modifiers = key_press.modifiers;
            if has_suggestions && !modifiers.command() && !modifiers.alt() && !modifiers.control() {
                match &key_press.key {
                    keyboard::Key::Named(keyboard::key::Named::ArrowUp) if !modifiers.shift() => {
                        return Some(text_editor::Binding::Custom(Message::StepSuggestion(-1)));
                    }
                    keyboard::Key::Named(keyboard::key::Named::ArrowDown) if !modifiers.shift() => {
                        return Some(text_editor::Binding::Custom(Message::StepSuggestion(1)));
                    }
                    keyboard::Key::Named(keyboard::key::Named::Tab) if !modifiers.shift() => {
                        return Some(text_editor::Binding::Custom(Message::AcceptSuggestion));
                    }
                    keyboard::Key::Named(keyboard::key::Named::Escape) => {
                        return Some(text_editor::Binding::Custom(Message::DismissSuggestions));
                    }
                    _ => {}
                }
            }
            if busy
                && !has_suggestions
                && !modifiers.command()
                && !modifiers.alt()
                && !modifiers.control()
                && !modifiers.shift()
                && matches!(
                    &key_press.key,
                    keyboard::Key::Named(keyboard::key::Named::Tab)
                )
            {
                return Some(text_editor::Binding::Custom(Message::ToggleSteerMode));
            }
            match text_editor::Binding::from_key_press(key_press) {
                Some(text_editor::Binding::Paste) => {
                    Some(text_editor::Binding::Custom(Message::PasteComposer))
                }
                Some(text_editor::Binding::Enter)
                    if busy
                        && (modifiers.command() || modifiers.control())
                        && !modifiers.shift()
                        && !modifiers.alt() =>
                {
                    Some(text_editor::Binding::Custom(Message::SubmitSteer))
                }
                Some(text_editor::Binding::Enter) if !modifiers.shift() && !modifiers.alt() => {
                    if has_suggestions {
                        Some(text_editor::Binding::Custom(
                            Message::AcceptOrSubmitSuggestion,
                        ))
                    } else {
                        Some(text_editor::Binding::Custom(Message::SubmitPrompt))
                    }
                }
                // Let Esc interrupt an active turn or close inline pickers without dropping focus.
                Some(text_editor::Binding::Unfocus) if keep_focus_on_esc => None,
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

    let has_content = !draft_text.trim().is_empty()
        || !session.attached_files.is_empty()
        || !session.attached_images.is_empty();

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
        let mut r = row![].spacing(6).align_y(Alignment::Center);
        let steer_pill = tip(
            button(
                text(if is_steer { "! Steer" } else { "! steers" })
                    .font(fonts::UI_SEMIBOLD)
                    .size(12.5),
            )
            .padding([5, 9])
            .style(theme::btn_pill(is_steer))
            .on_press(Message::ToggleSteerMode),
            if is_steer {
                "Steering active turn — Enter sends at next step (Tab switches to Queue)"
            } else {
                "Start input with '!' (or press Tab / Ctrl+Enter) to steer the active turn"
            },
            TipPosition::Top,
        );
        r = r.push(steer_pill);
        if elapsed_ms >= 1_000 {
            r = r.push(
                text(format_duration_ms(elapsed_ms))
                    .font(fonts::MONO)
                    .size(13)
                    .color(t.ink_3),
            );
        }
        if can_send && has_content {
            r = r.push(tip(
                button(icons::send(15.0, Some(t.duck_deep_ink)))
                    .width(Length::Fixed(34.0))
                    .height(Length::Fixed(34.0))
                    .style(theme::btn_send_circle)
                    .on_press(if is_steer {
                        Message::SubmitSteer
                    } else {
                        Message::SubmitPrompt
                    }),
                if is_steer {
                    "Steer active turn (Enter)"
                } else {
                    "Queue follow-up (Enter)"
                },
                TipPosition::Top,
            ));
        }
        r.push(stop_btn).into()
    } else {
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

    // Per-session control strip right underneath the composer card (matching TUI & DESIGN.md).
    let controls = control_strip(session, disabled, busy, t);

    let top_slot = container(top_banners).width(Fill).padding(Padding {
        bottom: if has_banners { 8.0 } else { 0.0 },
        ..Padding::ZERO
    });
    let composer_slot = container(composer_card).width(Fill).padding(Padding {
        bottom: 8.0,
        ..Padding::ZERO
    });
    let stack_col = column![top_slot, composer_slot, controls].width(Fill);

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

    let approval_label = match session.approvals {
        ApprovalPolicy::Yolo => "Approvals: YOLO".to_owned(),
        other if session.sandbox_off => format!("Approvals: {} · no sandbox", other.label()),
        other => format!("Approvals: {}", other.label()),
    };

    let model_label = session.current_model.as_deref().unwrap_or("Choose model…");

    // Reserve room for the longest state of each toggle so changing it doesn't move its neighbors.
    let approvals = session.approvals;
    let approvals_btn = button(
        text(approval_label)
            .font(if approvals == ApprovalPolicy::Yolo {
                fonts::UI_SEMIBOLD
            } else {
                fonts::UI_MEDIUM
            })
            .size(13.5)
            .wrapping(text::Wrapping::None),
    )
    .width(if session.sandbox_off { 240.0 } else { 154.0 })
    .padding([4, 11])
    .style(move |theme, status| match approvals {
        ApprovalPolicy::Yolo => theme::btn_pill_tone(NoticeTone::Error)(theme, status),
        _ => theme::btn_pill(approvals != ApprovalPolicy::Ask)(theme, status),
    })
    .on_press_maybe((!disabled).then_some(Message::ToggleApprovalsPicker));

    let mut left_controls = row![
        tip(
            button(
                text(mode_label)
                    .font(fonts::UI_MEDIUM)
                    .size(13.5)
                    .wrapping(text::Wrapping::None),
            )
            .width(92)
            .padding([4, 11])
            .style(theme::btn_pill(session.work_mode == WorkMode::Plan))
            .on_press_maybe((!disabled).then_some(Message::SetWorkMode(next_work))),
            "Toggle Edit / Plan mode (Shift+Tab)",
            TipPosition::Top,
        ),
        tip(
            approvals_btn,
            "Choose approval policy: Ask, Allow, or YOLO (Ctrl+Y toggles Ask/Allow)",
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
                        .size(13)
                        .wrapping(text::Wrapping::None),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding([4, 11])
            .clip(true)
            .style(theme::btn_pill(busy || session.current_model.is_none()))
            .on_press_maybe((!disabled).then_some(Message::OpenModal(ModalKind::Models))),
            format!("Switch model or assign model roles · {model_label}"),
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
                        .size(12),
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
                        .size(12),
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
        let effort = session.reasoning_effort.as_deref().unwrap_or("default");
        left_controls = left_controls.push(tip(
            button(
                text(format!("Thinking: {}", compact_snippet(effort, 8)))
                    .font(fonts::UI_MEDIUM)
                    .size(13.5)
                    .wrapping(text::Wrapping::None),
            )
            .width(132)
            .padding([4, 10])
            .clip(true)
            .style(theme::btn_pill(session.reasoning_effort.is_some()))
            .on_press_maybe((!disabled).then_some(Message::ToggleThinkingPicker)),
            format!("Choose reasoning effort level (current: {effort})"),
            TipPosition::Top,
        ));
    }

    // Context meter chip on the right.
    let (ctx_label, ctx_near) = match session.context_metrics() {
        Some((fill, _, near, used, base)) => (
            format!(
                "{}% · {}/{}",
                (fill * 100.0).round() as u32,
                context_chip_tokens(used),
                context_chip_tokens(base)
            ),
            near,
        ),
        None => ("Context".to_owned(), false),
    };

    let right_chip = tip(
        button(
            text(ctx_label)
                .font(fonts::MONO)
                .size(13)
                .width(Fill)
                .align_x(Alignment::Center)
                .wrapping(text::Wrapping::None),
        )
        .width(164)
        .padding([4, 10])
        .style(theme::btn_pill(ctx_near))
        .on_press_maybe((!disabled).then_some(Message::OpenModal(ModalKind::Context))),
        "Inspect context segments, prune tail, or compact",
        TipPosition::Top,
    );

    // Lay out Context first; only the left-hand group wraps in the remaining space.
    row![
        container(left_controls.wrap().vertical_spacing(6)).width(Fill),
        right_chip
    ]
    .spacing(8)
    .width(Fill)
    .into()
}

fn context_chip_tokens(tokens: u32) -> String {
    // Keep large counts short enough for the fixed-width chip.
    if tokens >= 1_000_000 {
        let precision = usize::from(tokens < 10_000_000);
        format!("{:.precision$}M", f64::from(tokens) / 1_000_000.0)
    } else {
        compact_tokens(u64::from(tokens))
    }
}

fn build_suggestions<'a>(
    items: &[ComposerSuggestion],
    selected_index: usize,
    t: Tokens,
) -> Option<Element<'a, Message>> {
    if items.is_empty() {
        return None;
    }
    let active = selected_index.min(items.len() - 1);
    let mut list = row![].spacing(6);
    let mut active_hint: Option<String> = None;

    for (idx, item) in items.iter().enumerate() {
        let is_selected = idx == active;
        match item {
            ComposerSuggestion::Slash {
                command,
                description,
                ..
            } => {
                if is_selected {
                    active_hint = Some(format!("{command}: {description}"));
                }
                let cmd_clone = command.clone();
                let desc_clone = description.clone();
                let btn: Element<'a, Message> = if is_selected {
                    button(text(command.clone()).font(fonts::MONO_BOLD).size(13))
                        .padding([4, 9])
                        .style(theme::btn_pill(true))
                        .on_press(Message::InsertSlash(cmd_clone))
                        .into()
                } else {
                    button(
                        text(command.clone())
                            .font(fonts::MONO)
                            .size(13)
                            .color(t.sky_ink),
                    )
                    .padding([4, 9])
                    .style(theme::btn_default)
                    .on_press(Message::InsertSlash(cmd_clone))
                    .into()
                };
                list = list.push(tip(btn, desc_clone, TipPosition::Top));
            }
            ComposerSuggestion::File { path } => {
                if is_selected {
                    active_hint = Some(format!("@{path} (tip: append #symbol or :L1-L40)"));
                }
                let p = path.clone();
                let btn: Element<'a, Message> = if is_selected {
                    button(text(format!("@{path}")).font(fonts::MONO_BOLD).size(13))
                        .padding([4, 9])
                        .style(theme::btn_pill(true))
                        .on_press(Message::InsertMention(p))
                        .into()
                } else {
                    button(
                        text(format!("@{path}"))
                            .font(fonts::MONO)
                            .size(13)
                            .color(t.sky_ink),
                    )
                    .padding([4, 9])
                    .style(theme::btn_default)
                    .on_press(Message::InsertMention(p))
                    .into()
                };
                list = list.push(btn);
            }
            ComposerSuggestion::Symbol {
                path,
                symbol,
                kind,
                start,
                end,
                signature,
            } => {
                let tip_label = if signature.is_empty() {
                    format!("{kind} · L{start}-{end}")
                } else {
                    format!("L{start}-{end} · {signature}")
                };
                if is_selected {
                    active_hint = Some(format!("@{path}#{symbol} — {tip_label}"));
                }
                let content = row![
                    text(format!("#{symbol}"))
                        .font(if is_selected {
                            fonts::MONO_BOLD
                        } else {
                            fonts::MONO_MEDIUM
                        })
                        .size(13)
                        .color(if is_selected {
                            t.duck_deep_ink
                        } else {
                            t.sky_ink
                        }),
                    text(kind.clone())
                        .font(fonts::MONO)
                        .size(11.5)
                        .color(if is_selected {
                            t.duck_deep_ink
                        } else {
                            t.ink_3
                        }),
                ]
                .spacing(5)
                .align_y(Alignment::Center);

                let btn: Element<'a, Message> = if is_selected {
                    button(content)
                        .padding([4, 9])
                        .style(theme::btn_pill(true))
                        .on_press(Message::InsertSymbolMention {
                            path: path.clone(),
                            symbol: symbol.clone(),
                        })
                        .into()
                } else {
                    button(content)
                        .padding([4, 9])
                        .style(theme::btn_default)
                        .on_press(Message::InsertSymbolMention {
                            path: path.clone(),
                            symbol: symbol.clone(),
                        })
                        .into()
                };
                list = list.push(tip(btn, tip_label, TipPosition::Top));
            }
        }
    }

    let mut col = column![list.wrap()].spacing(5).width(Fill);
    let footer_hint = active_hint.unwrap_or_default();
    col = col.push(
        row![
            text(footer_hint)
                .font(fonts::UI)
                .size(12)
                .color(t.ink_2)
                .width(Fill)
                .wrapping(text::Wrapping::WordOrGlyph),
            text("↑↓ select · Tab/Enter accept · Esc close")
                .font(fonts::MONO)
                .size(11.5)
                .color(t.ink_3)
                .wrapping(text::Wrapping::None),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    );

    Some(
        container(col)
            .padding([6, 10])
            .width(Fill)
            .style(theme::soft_card)
            .into(),
    )
}

fn attachment_chip<'a>(label: String, on_remove: Message, t: Tokens) -> Element<'a, Message> {
    container(
        row![
            text(label).font(fonts::MONO).size(13).color(t.sky_ink),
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

#[cfg(test)]
mod tests {
    use super::*;
    use iced::advanced::layout::{Limits, Node};
    use iced::advanced::renderer::Headless;
    use iced::advanced::widget::Tree;
    use iced::{Pixels, Rectangle, Size};

    use crate::assets::{FONT_ARCHIVO, FONT_SPLINE_MONO};
    use crate::session::ContextState;

    fn control_layout(
        session: &SessionState,
        width: f32,
        renderer: &iced::Renderer,
    ) -> (Vec<Rectangle>, Rectangle) {
        let mut strip = control_strip(session, false, false, Tokens::from_theme(&Theme::Light));
        let mut tree = Tree::new(strip.as_widget());
        let limits = Limits::new(Size::ZERO, Size::new(width, 400.0));
        let node = strip.as_widget_mut().layout(&mut tree, renderer, &limits);
        let [left, context] = node.children() else {
            panic!("the toolbar has a wrapping group and a Context chip");
        };
        let controls = left.children()[0]
            .children()
            .iter()
            .map(Node::bounds)
            .collect();
        (controls, context.bounds())
    }

    #[test]
    fn composer_controls_hold_their_positions_as_labels_change() {
        let renderer = futures::executor::block_on(iced::Renderer::new(
            fonts::UI,
            Pixels(13.5),
            Some("tiny-skia"),
        ))
        .expect("a headless software renderer");
        {
            let mut fonts = iced::advanced::graphics::text::font_system()
                .write()
                .expect("font system lock");
            fonts.load_font(FONT_ARCHIVO.into());
            fonts.load_font(FONT_SPLINE_MONO.into());
        }

        let mut session = SessionState::new(1, String::new());
        session.current_model = Some("mock/coding-model".into());
        session.reasoning_efforts = vec!["low".into(), "long-custom-effort".into()];

        for width in [480.0, 600.0, 740.0] {
            for sandbox_off in [false, true] {
                session.sandbox_off = sandbox_off;
                session.work_mode = WorkMode::Edit;
                session.approvals = ApprovalPolicy::Ask;
                session.reasoning_effort = None;
                session.context = None;
                let (controls, context) = control_layout(&session, width, &renderer);
                assert_eq!(controls.len(), 4);
                assert!((context.x + context.width - width).abs() < 1.0);
                assert!((16.0..30.0).contains(&context.height));
                assert!(
                    controls
                        .iter()
                        .all(|b| b.width > 0.0 && b.x + b.width <= context.x)
                );
                if width == 480.0 {
                    assert!(controls.iter().any(|b| b.y >= context.height));
                } else if width == 740.0 && !sandbox_off {
                    assert!(controls.iter().all(|b| b.y < context.height));
                }

                session.work_mode = WorkMode::Plan;
                session.reasoning_effort = Some("long-custom-effort".into());
                session.context = Some(ContextState {
                    used: u32::MAX,
                    budget: Some(u32::MAX),
                    window: None,
                    threshold: None,
                });
                for approvals in [
                    ApprovalPolicy::ReadOnly,
                    ApprovalPolicy::AutoEdit,
                    ApprovalPolicy::Allow,
                    ApprovalPolicy::Yolo,
                ] {
                    session.approvals = approvals;
                    assert_eq!(
                        control_layout(&session, width, &renderer),
                        (controls.clone(), context),
                        "width={width}, sandbox_off={sandbox_off}, approvals={approvals:?}",
                    );
                }
            }
        }
    }
}
