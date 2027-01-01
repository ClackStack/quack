//! Decision plates and workspace gates:
//!
//! - **Specimen Plate** (`ApprovalRequest`): inset double ring, Bitter headline,
//!   shell risk summary, diff figure with circled field marks, Secret Shield findings,
//!   and duck-yellow primary action.
//! - **Questions Card** (`ask_user`): sky-soft decision card.
//! - **Step Limit Pause** (`StepLimitReached`).
//! - **Project Trust Gate** (`ProjectTrust`).
//! - **First-Run Setup / Providers Panel** (local scan, hosted API keys, browser sign-in, custom URL).

use iced::border::Radius;
use iced::widget::{
    button, center_x, column, container, row, scrollable, space, text, text_input, toggler,
};
use iced::{Alignment, Background, Border, Element, Fill, Length, Padding, Theme};
use quack_protocol::{ApprovalRequest, ProviderHttpVersion, WriteScope};

use crate::assets::fonts;
use crate::domain::{RiskLevel, summarize_shell_command};
use crate::icons;
use crate::messages::{Message, UiForms};
use crate::session::{
    PendingApproval, PendingQuestions, ProjectTrustPrompt, SessionState, StepLimitPrompt,
};
use crate::theme::{self, NoticeTone, Tokens};
use crate::widgets::{badge, field_mark, hairline, kbd_chip, kicker};

pub const APPROVAL_FEEDBACK_ID: &str = "quack-approval-feedback";

// ---------------------------------------------------------------------------
// Specimen Plate (ApprovalRequest)
// ---------------------------------------------------------------------------

pub fn approval_plate<'a>(
    approval: &'a PendingApproval,
    forms: &'a UiForms,
    theme: &Theme,
) -> Element<'a, Message> {
    let t = Tokens::from_theme(theme);

    let title = match &approval.request {
        ApprovalRequest::Shell { .. } => "quack asks to run a command".to_owned(),
        ApprovalRequest::Edit { .. } => "quack asks to change a file".to_owned(),
        ApprovalRequest::EgressSecrets { .. } => "Secret Shield paused the send".to_owned(),
        ApprovalRequest::Tool { name, .. } if name == "web_fetch" => {
            "quack asks to fetch a web page".to_owned()
        }
        ApprovalRequest::Tool { name, .. } => format!("quack asks to use {name}"),
    };

    let mut body = column![
        text(title)
            .font(fonts::PROSE_SEMIBOLD)
            .size(23)
            .color(t.ink),
    ]
    .spacing(12)
    .width(Fill);

    match &approval.request {
        ApprovalRequest::Shell {
            command,
            cwd,
            outside_sandbox,
        } => {
            let risk = summarize_shell_command(command, *outside_sandbox);
            let tone = match risk.level {
                RiskLevel::High => NoticeTone::Error,
                RiskLevel::Medium => NoticeTone::Warn,
                RiskLevel::Low => NoticeTone::Sky,
            };
            let pill_label = match risk.level {
                RiskLevel::High => "High impact",
                RiskLevel::Medium => "Moderate impact",
                RiskLevel::Low => "Workspace command",
            };
            let mut risk_col = column![
                row![
                    text(pill_label).font(fonts::UI_BOLD).size(12.5),
                    text(risk.summary).font(fonts::UI_SEMIBOLD).size(14),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            ]
            .spacing(4);
            for reason in risk.reasons {
                risk_col = risk_col.push(text(format!("• {reason}")).font(fonts::UI).size(13.5));
            }
            body = body.push(
                container(risk_col)
                    .padding([9, 12])
                    .width(Fill)
                    .style(theme::notice_box(tone)),
            );
            body = body.push(
                container(
                    text(command)
                        .font(fonts::MONO)
                        .size(14.5)
                        .color(t.term_text)
                        .width(Fill)
                        .wrapping(text::Wrapping::WordOrGlyph),
                )
                .padding([10, 12])
                .width(Fill)
                .style(theme::terminal_box),
            );
            body = body.push(
                row![
                    text("Runs in ").font(fonts::PROSE).size(15).color(t.ink_2),
                    text(cwd).font(fonts::MONO).size(14).color(t.sky_ink),
                    text(". Approve if this step matches what you asked for.")
                        .font(fonts::PROSE)
                        .size(15)
                        .color(t.ink_2),
                ]
                .wrap(),
            );
        }

        ApprovalRequest::Edit { path, diff } => {
            body = body.push(
                text(
                    "Review the change below; the circled numbers mark each addition and deletion.",
                )
                .font(fonts::PROSE)
                .size(15.5)
                .color(t.ink_2),
            );

            let mut adds = 0usize;
            let mut dels = 0usize;
            let mut mark_seq = 0usize;
            let mut lines_col = column![].spacing(1).width(Fill);

            for line in diff.lines().take(140) {
                let (is_add, is_del, is_meta, is_hunk) =
                    if line.starts_with("+++") || line.starts_with("---") {
                        (false, false, true, false)
                    } else if line.starts_with("@@") {
                        (false, false, false, true)
                    } else if line.starts_with('+') {
                        (true, false, false, false)
                    } else if line.starts_with('-') {
                        (false, true, false, false)
                    } else {
                        (false, false, false, false)
                    };

                if is_add {
                    adds += 1;
                    mark_seq += 1;
                    lines_col = lines_col.push(
                        container(
                            row![
                                field_mark(mark_seq.to_string(), t.ok, None, t.ok, 17.0),
                                text(line).font(fonts::MONO).size(14).color(t.ok),
                            ]
                            .spacing(8)
                            .align_y(Alignment::Center),
                        )
                        .padding([2, 8])
                        .width(Fill)
                        .style(move |_theme: &Theme| container::Style {
                            background: Some(Background::Color(t.add_wash())),
                            ..Default::default()
                        }),
                    );
                } else if is_del {
                    dels += 1;
                    mark_seq += 1;
                    lines_col = lines_col.push(
                        container(
                            row![
                                field_mark(mark_seq.to_string(), t.fail, None, t.fail, 17.0),
                                text(line).font(fonts::MONO).size(14).color(t.fail),
                            ]
                            .spacing(8)
                            .align_y(Alignment::Center),
                        )
                        .padding([2, 8])
                        .width(Fill)
                        .style(move |_theme: &Theme| container::Style {
                            background: Some(Background::Color(t.del_wash())),
                            ..Default::default()
                        }),
                    );
                } else if is_hunk || is_meta {
                    lines_col = lines_col.push(
                        container(text(line).font(fonts::MONO).size(13).color(t.ink_3))
                            .padding([2, 8]),
                    );
                } else {
                    lines_col = lines_col.push(
                        container(
                            row![
                                space::horizontal().width(17),
                                text(line).font(fonts::MONO).size(14).color(t.ink_2),
                            ]
                            .spacing(8),
                        )
                        .padding([1, 8]),
                    );
                }
            }

            let figure_head = container(
                row![
                    text(path)
                        .font(fonts::MONO_BOLD)
                        .size(13.5)
                        .color(t.ink)
                        .width(Fill),
                    text("SPECIMEN PLATE")
                        .font(fonts::UI_SEMIBOLD)
                        .size(12)
                        .color(t.ink_3),
                ]
                .align_y(Alignment::Center),
            )
            .padding([7, 10])
            .width(Fill)
            .style(theme::soft_card);

            let figure = container(
                column![
                    figure_head,
                    scrollable(container(lines_col).padding([6, 4]).width(Fill))
                        .height(Length::Shrink)
                        .style(theme::scrollable_paper),
                ]
                .width(Fill),
            )
            .max_height(290)
            .width(Fill)
            .style(theme::tool_card);

            body = body.push(figure);
            body = body.push(
                text(format!(
                    "Field marks · {adds} addition{} · {dels} deletion{}",
                    if adds == 1 { "" } else { "s" },
                    if dels == 1 { "" } else { "s" }
                ))
                .font(fonts::PROSE_ITALIC)
                .size(14.5)
                .color(t.ink_2),
            );
        }

        ApprovalRequest::EgressSecrets {
            provider,
            host,
            findings,
        } => {
            body = body.push(
                text(format!(
                    "Found {} possible secret{} headed to {provider} ({host}).",
                    findings.len(),
                    if findings.len() == 1 { "" } else { "s" }
                ))
                .font(fonts::PROSE)
                .size(16)
                .color(t.ink),
            );

            let mut list = column![].spacing(8).width(Fill);
            for f in findings {
                let kind_label = f
                    .context
                    .as_ref()
                    .map(|c| c.label.as_str())
                    .unwrap_or(&f.kind);
                let src = f
                    .context
                    .as_ref()
                    .map(|c| c.source.as_str())
                    .unwrap_or(&f.location);
                let loc = match f.line {
                    Some(l) => format!("{src}, scanned line {l}"),
                    None => src.to_owned(),
                };
                let impact = f
                    .context
                    .as_ref()
                    .map(|c| c.impact.as_str())
                    .unwrap_or("If this is a real credential, it could grant access to the service or data it protects.");
                let fp: String = f.fingerprint.chars().take(12).collect();
                list = list.push(
                    container(
                        column![
                            row![
                                text(kind_label)
                                    .font(fonts::UI_SEMIBOLD)
                                    .size(14)
                                    .color(t.fail),
                                space::horizontal(),
                                text(loc).font(fonts::MONO).size(12.5).color(t.ink_3),
                            ],
                            text(impact).font(fonts::UI).size(13.5).color(t.ink_2),
                            row![
                                text(&f.preview).font(fonts::MONO).size(13.5).color(t.ink),
                                space::horizontal(),
                                text(fp).font(fonts::MONO).size(12.5).color(t.ink_3),
                            ],
                        ]
                        .spacing(4),
                    )
                    .padding([8, 10])
                    .width(Fill)
                    .style(theme::notice_box(NoticeTone::Error)),
                );
            }
            body = body.push(list);
            body = body.push(
                text("Redacting replaces detected matches with placeholders before sending. Sending unredacted text may include it in later requests.")
                    .font(fonts::PROSE)
                    .size(14.5)
                    .color(t.ink_2),
            );
        }

        ApprovalRequest::Tool { name, arguments } if name == "web_fetch" => {
            let host = quack_config::url_host(arguments);
            let mut banner = column![
                row![
                    text("Web page fetch").font(fonts::UI_BOLD).size(12.5),
                    text(if host.is_empty() {
                        "Outbound HTTP request".to_owned()
                    } else {
                        format!("Host: {host}")
                    })
                    .font(fonts::UI_SEMIBOLD)
                    .size(14),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            ]
            .spacing(4);
            banner = banner.push(
                text("• Downloads readable text from this URL (private/loopback IPs are blocked unless allow_private = true).")
                    .font(fonts::UI)
                    .size(13.5),
            );
            body = body.push(
                container(banner)
                    .padding([9, 12])
                    .width(Fill)
                    .style(theme::notice_box(NoticeTone::Sky)),
            );
            body = body.push(
                container(
                    text(arguments)
                        .font(fonts::MONO)
                        .size(14)
                        .color(t.term_text)
                        .width(Fill)
                        .wrapping(text::Wrapping::WordOrGlyph),
                )
                .padding([10, 12])
                .width(Fill)
                .style(theme::terminal_box),
            );
        }

        ApprovalRequest::Tool { arguments, .. } => {
            body = body.push(
                container(
                    text(arguments)
                        .font(fonts::MONO)
                        .size(14)
                        .color(t.term_text)
                        .width(Fill)
                        .wrapping(text::Wrapping::WordOrGlyph),
                )
                .padding([10, 12])
                .width(Fill)
                .style(theme::terminal_box),
            );
        }
    }

    // Action buttons row.
    let mut actions = row![].spacing(8).align_y(Alignment::Center);

    if matches!(approval.request, ApprovalRequest::EgressSecrets { .. }) {
        actions = actions.push(
            button(
                row![
                    text("Redact & send").font(fonts::UI_SEMIBOLD).size(14.5),
                    kbd_chip("⏎", true, t),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding([7, 14])
            .style(theme::btn_primary)
            .on_press(Message::ApproveRedactAndSend),
        );
        actions = actions.push(
            button(text("Send unredacted").font(fonts::UI_MEDIUM).size(14.5))
                .padding([7, 12])
                .style(theme::btn_default)
                .on_press(Message::ApproveOnce),
        );
    } else {
        let primary_label = if matches!(approval.request, ApprovalRequest::Edit { .. }) {
            "Approve change"
        } else {
            "Allow"
        };
        actions = actions.push(
            button(
                row![
                    text(primary_label).font(fonts::UI_SEMIBOLD).size(14.5),
                    kbd_chip("⏎", true, t),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding([7, 14])
            .style(theme::btn_primary)
            .on_press(Message::ApproveOnce),
        );
    }

    if !approval.always.is_empty() {
        actions = actions.push(
            button(
                text("Allow for this session")
                    .font(fonts::UI_MEDIUM)
                    .size(14),
            )
            .padding([7, 12])
            .style(theme::btn_default)
            .on_press(Message::ApproveSession),
        );
        actions = actions.push(
            button(text("Always allow…").font(fonts::UI_MEDIUM).size(14))
                .padding([7, 12])
                .style(theme::btn_default)
                .on_press(Message::ToggleApprovalSave),
        );
    }

    actions = actions.push(
        button(
            row![
                text("Not this").font(fonts::UI_SEMIBOLD).size(14),
                kbd_chip("esc", false, t),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .padding([7, 12])
        .style(theme::btn_danger)
        .on_press(Message::DenyApproval),
    );

    actions = actions.push(
        button(text("Tell quack why…").font(fonts::UI_MEDIUM).size(13.5))
            .padding([7, 10])
            .style(theme::btn_ghost)
            .on_press(Message::ToggleApprovalFeedback),
    );

    let mut actions_block = column![actions.wrap()].spacing(12).width(Fill);

    if forms.approval_save_open && !approval.always.is_empty() {
        let scope = forms.approval_scope();
        let rules_preview = approval.always.join(", ");
        let save_box = container(
            column![
                text(format!("Save allow rule: {rules_preview}"))
                    .font(fonts::MONO)
                    .size(13)
                    .color(t.ink_2),
                row![
                    button(text("Project (.quack)").font(fonts::UI_MEDIUM).size(13.5))
                        .padding([4, 10])
                        .style(theme::btn_pill(scope == WriteScope::Project))
                        .on_press(Message::SetApprovalSaveScope(WriteScope::Project)),
                    button(text("User (global)").font(fonts::UI_MEDIUM).size(13.5))
                        .padding([4, 10])
                        .style(theme::btn_pill(scope == WriteScope::User))
                        .on_press(Message::SetApprovalSaveScope(WriteScope::User)),
                    space::horizontal(),
                    button(text("Save & allow").font(fonts::UI_SEMIBOLD).size(13.5))
                        .padding([5, 12])
                        .style(theme::btn_primary)
                        .on_press(Message::ApproveAlways(scope)),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            ]
            .spacing(8),
        )
        .padding([10, 12])
        .width(Fill)
        .style(theme::soft_card);
        actions_block = actions_block.push(save_box);
    }

    body = body.push(actions_block);

    if forms.approval_feedback_open {
        let fb = row![
            text_input(
                "Explain what quack should do instead…",
                &forms.approval_feedback
            )
            .id(APPROVAL_FEEDBACK_ID)
            .font(fonts::PROSE)
            .size(15)
            .padding([7, 10])
            .style(theme::field_input)
            .on_input(Message::ApprovalFeedbackChanged)
            .on_submit(Message::SubmitApprovalFeedback),
            button(text("Send & deny").font(fonts::UI_SEMIBOLD).size(14))
                .padding([7, 12])
                .style(theme::btn_danger)
                .on_press(Message::SubmitApprovalFeedback),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        body = body.push(fb);
    }

    body = body.push(
        row![
            icons::clock(12.0, Some(t.ink_3)),
            text("Waiting for your decision — Enter approves, Esc denies.")
                .font(fonts::PROSE_ITALIC)
                .size(14)
                .color(t.ink_3),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    );

    // Double-mounted Specimen Plate: dark outer border (12px) + 5px inset pale ring (8px).
    let inner_ring = container(body)
        .padding([16, 18])
        .width(Fill)
        .style(theme::specimen_plate_inner);

    let outer = container(inner_ring)
        .padding(5)
        .max_width(740)
        .width(Fill)
        .style(theme::specimen_plate_outer);

    outer.into()
}

// ---------------------------------------------------------------------------
// Questions Card (ask_user — sky-soft panel)
// ---------------------------------------------------------------------------

pub fn questions_card<'a>(
    pending: &'a PendingQuestions,
    forms: &'a UiForms,
    theme: &Theme,
) -> Element<'a, Message> {
    let t = Tokens::from_theme(theme);

    let mut col = column![
        text("quack has a question")
            .font(fonts::PROSE_SEMIBOLD)
            .size(21)
            .color(t.sky_ink),
    ]
    .spacing(12)
    .width(Fill);

    for (qi, q) in pending.questions.iter().enumerate() {
        let mut q_col = column![].spacing(6).width(Fill);
        if !q.header.is_empty() {
            q_col = q_col.push(kicker(&q.header, t.sky_ink));
        }
        q_col = q_col.push(
            text(&q.question)
                .font(fonts::PROSE_SEMIBOLD)
                .size(16)
                .color(t.ink),
        );

        let picked = forms.question_picked.get(&qi).copied();
        for (oi, opt) in q.options.iter().enumerate() {
            let selected = picked == Some(oi);
            let recommended = q.recommended == Some(oi);
            let mut opt_col = column![
                row![
                    text(&opt.label)
                        .font(fonts::UI_SEMIBOLD)
                        .size(14.5)
                        .color(t.ink)
                        .wrapping(text::Wrapping::WordOrGlyph),
                    if recommended {
                        badge("recommended", t.duck_soft, t.duck_line, t.duck_ink, false)
                    } else {
                        space::horizontal().width(0).into()
                    },
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            ]
            .spacing(2)
            .width(Fill);
            if let Some(desc) = &opt.description {
                opt_col = opt_col.push(
                    text(desc)
                        .font(fonts::UI)
                        .size(13.5)
                        .color(t.ink_2)
                        .width(Fill)
                        .wrapping(text::Wrapping::WordOrGlyph),
                );
            }
            let label_row = row![
                field_mark(
                    (oi + 1).to_string(),
                    if selected { t.duck_line } else { t.sky },
                    selected.then_some(t.duck),
                    if selected { t.duck_deep_ink } else { t.sky_ink },
                    18.0
                ),
                opt_col,
            ]
            .spacing(10)
            .width(Fill)
            .align_y(Alignment::Center);

            q_col = q_col.push(
                button(label_row)
                    .width(Fill)
                    .padding([8, 10])
                    .style(move |th, status| {
                        let base = theme::btn_default(th, status);
                        if selected {
                            button::Style {
                                border: Border {
                                    color: t.sky_ink,
                                    width: 1.5,
                                    radius: Radius::from(9.0),
                                },
                                ..base
                            }
                        } else {
                            base
                        }
                    })
                    .on_press(Message::SelectQuestionOption(qi, oi)),
            );
        }

        let current_txt = forms
            .question_text
            .get(&qi)
            .map(String::as_str)
            .unwrap_or("");
        q_col = q_col.push(
            text_input(
                if q.options.is_empty() {
                    "Type your answer…"
                } else {
                    "Or type a custom answer…"
                },
                current_txt,
            )
            .font(fonts::PROSE)
            .size(15)
            .padding([7, 10])
            .style(theme::field_input)
            .on_input(move |v| Message::QuestionTextChanged(qi, v)),
        );

        col = col.push(q_col);
    }

    col = col.push(
        row![
            button(text("Submit answers").font(fonts::UI_SEMIBOLD).size(14.5))
                .padding([7, 14])
                .style(theme::btn_primary)
                .on_press(Message::SubmitQuestions(false)),
            button(text("Skip & stop asking").font(fonts::UI_MEDIUM).size(14))
                .padding([7, 12])
                .style(theme::btn_default)
                .on_press(Message::SubmitQuestions(true)),
        ]
        .spacing(8),
    );

    let card = container(col)
        .padding([16, 18])
        .max_width(720)
        .width(Fill)
        .style(theme::questions_card);

    card.into()
}

// ---------------------------------------------------------------------------
// Step Limit Pause Plate
// ---------------------------------------------------------------------------

pub fn step_limit_plate<'a>(prompt: &'a StepLimitPrompt, theme: &Theme) -> Element<'a, Message> {
    let t = Tokens::from_theme(theme);
    let inner = container(
        column![
            text(format!("Paused at {} model steps", prompt.limit))
                .font(fonts::PROSE_SEMIBOLD)
                .size(21)
                .color(t.ink),
            text("This turn hit agent.max_steps. Continue to grant another batch of steps, or stop here to review.")
                .font(fonts::PROSE)
                .size(15.5)
                .color(t.ink_2),
            row![
                button(text("Continue turn").font(fonts::UI_SEMIBOLD).size(14.5))
                    .padding([7, 14])
                    .style(theme::btn_primary)
                    .on_press(Message::ContinueStepLimit(true)),
                button(text("Stop here").font(fonts::UI_SEMIBOLD).size(14.5))
                    .padding([7, 12])
                    .style(theme::btn_danger)
                    .on_press(Message::ContinueStepLimit(false)),
            ]
            .spacing(8),
        ]
        .spacing(12),
    )
    .padding([16, 18])
    .width(Fill)
    .style(theme::specimen_plate_inner);

    let outer = container(inner)
        .padding(5)
        .max_width(680)
        .width(Fill)
        .style(theme::specimen_plate_outer);

    outer.into()
}

// ---------------------------------------------------------------------------
// Project Trust Gate
// ---------------------------------------------------------------------------

pub fn trust_gate<'a>(trust: &'a ProjectTrustPrompt, theme: &Theme) -> Element<'a, Message> {
    let t = Tokens::from_theme(theme);
    let heading = if trust.changed {
        "Workspace .quack/ config changed"
    } else {
        "Review workspace .quack/ configuration"
    };

    let card = container(
        container(
            column![
                kicker("WORKSPACE TRUST", t.duck_ink),
                text(heading)
                    .font(fonts::PROSE_SEMIBOLD)
                    .size(23)
                    .color(t.ink),
                text(&trust.path)
                    .font(fonts::MONO)
                    .size(14)
                    .color(t.sky_ink),
                container(text(&trust.summary).font(fonts::PROSE).size(15.5).color(t.ink))
                    .padding([10, 12])
                    .width(Fill)
                    .style(theme::soft_card),
                text("Project configs can define MCP servers, hooks, and tool rules. Untrusted configs execute nothing until you decide.")
                    .font(fonts::UI)
                    .size(14)
                    .color(t.ink_2),
                row![
                    button(text("Trust project").font(fonts::UI_SEMIBOLD).size(14.5))
                        .padding([7, 14])
                        .style(theme::btn_primary)
                        .on_press(Message::TrustProject("trusted".to_owned())),
                    button(text("Settings only").font(fonts::UI_MEDIUM).size(14.5))
                        .padding([7, 12])
                        .style(theme::btn_default)
                        .on_press(Message::TrustProject("settings-only".to_owned())),
                    button(text("Ignore .quack/").font(fonts::UI_MEDIUM).size(14.5))
                        .padding([7, 12])
                        .style(theme::btn_danger)
                        .on_press(Message::TrustProject("ignored".to_owned())),
                    button(text("Decide later").font(fonts::UI_MEDIUM).size(14.5))
                        .padding([7, 12]).style(theme::btn_ghost).on_press(Message::DeferProjectTrust),
                ]
                .spacing(8)
                .wrap(),
            ]
            .spacing(12),
        )
        .padding([18, 20])
        .width(Fill)
        .style(theme::specimen_plate_inner),
    )
    .padding(5)
    .max_width(640)
    .width(Fill)
    .style(theme::specimen_plate_outer);

    container(card)
        .width(Fill)
        .height(Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .padding(24)
        .into()
}

// ---------------------------------------------------------------------------
// First-Run Setup & Providers Surface
// ---------------------------------------------------------------------------

pub fn setup_panel<'a>(
    session: &'a SessionState,
    forms: &'a UiForms,
    theme: &Theme,
) -> Element<'a, Message> {
    let t = Tokens::from_theme(theme);

    let section_gap = Padding {
        bottom: 14.0,
        ..Padding::ZERO
    };

    let intro_slot = container(
        column![
            row![
                column![
                    kicker("PROVIDERS & MODELS", t.sky_ink),
                    text("Connect a local server or hosted provider")
                        .font(fonts::PROSE_SEMIBOLD)
                        .size(24)
                        .color(t.ink),
                ]
                .spacing(4)
                .width(Fill),
                if session.current_model.is_some() {
                    button(text("Back to notes").font(fonts::UI_MEDIUM).size(14))
                        .padding([6, 12])
                        .style(theme::btn_default)
                        .on_press(Message::ToggleSetup(false))
                        .into()
                } else {
                    Element::from(space::horizontal().width(0))
                },
            ]
            .align_y(Alignment::Center),
            text("Keys are stored in the OS credential store (or a user-only key file) and never leave your machine except to the provider you configure.")
                .font(fonts::PROSE)
                .size(15.5)
                .color(t.ink_2),
        ]
        .spacing(14)
        .width(Fill),
    )
    .width(Fill)
    .padding(section_gap);

    // 0. Quick-pick already available models (if any provider is ready).
    let ready_models: Vec<(&str, &str)> = session
        .providers
        .iter()
        .filter(|p| p.available && !p.models.is_empty())
        .flat_map(|p| {
            p.models
                .iter()
                .take(4)
                .map(move |m| (p.id.as_str(), m.id.as_str()))
        })
        .take(12)
        .collect();
    let ready_slot: Element<'a, Message> = if !ready_models.is_empty() {
        let mut chips = row![].spacing(6);
        for (pid, mid) in ready_models {
            let full = format!("{pid}/{mid}");
            let is_cur = session.current_model.as_deref() == Some(full.as_str());
            chips = chips.push(
                button(text(full).font(fonts::MONO).size(13))
                    .padding([5, 10])
                    .style(if is_cur {
                        theme::btn_primary
                    } else {
                        theme::btn_default
                    })
                    .on_press(Message::SelectModel {
                        provider: pid.to_owned(),
                        model: mid.to_owned(),
                    }),
            );
        }
        container(
            container(column![kicker("READY TO USE RIGHT NOW", t.ok), chips.wrap(),].spacing(8))
                .padding([10, 12])
                .width(Fill)
                .style(theme::raised_card),
        )
        .width(Fill)
        .padding(section_gap)
        .into()
    } else {
        container(column![]).width(Fill).into()
    };

    // 1. Local servers detection (loopback only).
    let mut local_col = column![
        row![
            kicker("LOCAL SERVERS (LOOPBACK)", t.ink_3),
            space::horizontal(),
            button(
                row![
                    icons::refresh(12.0, Some(t.ink_2)),
                    text(if session.setup_working {
                        "Scanning…"
                    } else {
                        "Scan localhost"
                    })
                    .font(fonts::UI_MEDIUM)
                    .size(13.5),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding([5, 10])
            .style(theme::btn_default)
            .on_press_maybe((!session.setup_working).then_some(Message::DetectServers)),
        ]
        .align_y(Alignment::Center),
    ]
    .spacing(8);

    if session.detected_servers.is_empty() {
        local_col = local_col.push(
            text("Click Scan localhost to detect running Ollama, llama.cpp, vLLM, or LM Studio servers.")
                .font(fonts::UI)
                .size(14)
                .color(t.ink_3),
        );
    } else {
        for srv in &session.detected_servers {
            let first_model = srv.models.first().map(|m| m.id.clone()).unwrap_or_default();
            let mut srv_col = column![
                row![
                    text(&srv.name)
                        .font(fonts::PROSE_SEMIBOLD)
                        .size(16)
                        .color(t.ink),
                    text(&srv.base_url)
                        .font(fonts::MONO)
                        .size(13.5)
                        .color(t.ink_3),
                    space::horizontal(),
                    if let Some(cfg) = &srv.configured {
                        badge(format!("configured: {cfg}"), t.ok_soft, t.ok, t.ok, true)
                    } else {
                        badge("detected", t.duck_soft, t.duck_line, t.duck_ink, false)
                    },
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            ]
            .spacing(6);

            if !srv.note.is_empty() {
                srv_col = srv_col.push(text(&srv.note).font(fonts::UI).size(13.5).color(t.ink_2));
            }
            if !srv.models.is_empty() {
                let mut mrow = row![].spacing(6);
                for m in srv.models.iter().take(6) {
                    let id = srv.id.clone();
                    let url = srv.base_url.clone();
                    let api = srv.api.clone();
                    let mid = m.id.clone();
                    mrow = mrow.push(
                        button(text(&m.id).font(fonts::MONO).size(13))
                            .padding([4, 9])
                            .style(theme::btn_primary)
                            .on_press(Message::AddDetectedServer {
                                id,
                                base_url: url,
                                api,
                                model: mid,
                            }),
                    );
                }
                srv_col = srv_col.push(mrow.wrap());
            } else if !first_model.is_empty() {
                let id = srv.id.clone();
                let url = srv.base_url.clone();
                let api = srv.api.clone();
                srv_col = srv_col.push(
                    button(text("Use server").font(fonts::UI_SEMIBOLD).size(13.5))
                        .padding([5, 10])
                        .style(theme::btn_primary)
                        .on_press(Message::AddDetectedServer {
                            id,
                            base_url: url,
                            api,
                            model: first_model,
                        }),
                );
            }
            local_col = local_col.push(
                container(srv_col)
                    .padding([10, 12])
                    .width(Fill)
                    .style(theme::raised_card),
            );
        }
    }
    let local_slot = container(local_col).width(Fill).padding(section_gap);

    // 2. Hosted services (API key or browser subscription sign-in).
    let srv_slot: Element<'a, Message> = if !session.services.is_empty() {
        let mut srv_header = column![kicker("HOSTED SERVICES", t.ink_3)]
            .spacing(8)
            .width(Fill);

        if let Some((id, err)) = &session.sign_in_error {
            srv_header = srv_header.push(
                container(
                    text(format!("Sign-in failed for {id}: {err}"))
                        .font(fonts::UI)
                        .size(14)
                        .color(t.fail),
                )
                .padding([8, 12])
                .width(Fill)
                .style(theme::notice_box(NoticeTone::Error)),
            );
        }

        let mut srv_section = column![srv_header].spacing(8).width(Fill);

        for svc in &session.services {
            let sid = svc.id.clone();
            let draft_key = forms
                .service_keys
                .get(&svc.id)
                .map(String::as_str)
                .unwrap_or("");
            let is_signing = session.signing_in.as_ref().is_some_and(|s| s.id == svc.id);

            let action_area: Element<'a, Message> = if svc.subscription {
                if is_signing {
                    let url = session.signing_in.as_ref().and_then(|s| s.url.clone());
                    let mut r = row![
                        text("Waiting for browser sign-in…")
                            .font(fonts::UI)
                            .size(13.5)
                            .color(t.duck_ink),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center);
                    if let Some(u) = url {
                        r = r.push(
                            button(text("Open link").font(fonts::UI_MEDIUM).size(13.5))
                                .padding([4, 9])
                                .style(theme::btn_default)
                                .on_press(Message::OpenExternalUrl(u)),
                        );
                    }
                    r = r.push(
                        button(text("Cancel").font(fonts::UI_MEDIUM).size(13.5))
                            .padding([4, 9])
                            .style(theme::btn_danger)
                            .on_press(Message::CancelSignIn),
                    );
                    r.into()
                } else {
                    button(
                        text(if svc.ready {
                            "Sign in again"
                        } else {
                            "Sign in in browser"
                        })
                        .font(fonts::UI_SEMIBOLD)
                        .size(13.5),
                    )
                    .padding([5, 11])
                    .style(if svc.ready {
                        theme::btn_default
                    } else {
                        theme::btn_primary
                    })
                    .on_press(Message::StartSignIn(sid))
                    .into()
                }
            } else {
                let sid_input = sid.clone();
                let sid_save = sid.clone();
                row![
                    text_input(svc.env.as_deref().unwrap_or("API key…"), draft_key,)
                        .secure(true)
                        .font(fonts::MONO)
                        .size(13.5)
                        .padding([5, 9])
                        .width(Length::Fixed(220.0))
                        .style(theme::field_input)
                        .on_input(move |v| Message::ServiceKeyChanged(sid_input.clone(), v))
                        .on_submit(Message::SaveServiceKey(sid.clone())),
                    button(text("Save key").font(fonts::UI_SEMIBOLD).size(13.5))
                        .padding([5, 10])
                        .style(theme::btn_primary)
                        .on_press_maybe(
                            (!draft_key.trim().is_empty())
                                .then_some(Message::SaveServiceKey(sid_save))
                        ),
                ]
                .spacing(6)
                .align_y(Alignment::Center)
                .into()
            };

            let status_badge = if svc.ready {
                badge("ready", t.ok_soft, t.ok, t.ok, false)
            } else {
                badge(&svc.group, t.bg_soft, t.rule_soft, t.ink_3, false)
            };

            srv_section = srv_section.push(
                container(
                    row![
                        column![
                            row![
                                text(&svc.name)
                                    .font(fonts::PROSE_SEMIBOLD)
                                    .size(15.5)
                                    .color(t.ink),
                                status_badge,
                            ]
                            .spacing(8)
                            .align_y(Alignment::Center),
                            text(&svc.base_url)
                                .font(fonts::MONO)
                                .size(12.5)
                                .color(t.ink_3),
                        ]
                        .spacing(2)
                        .width(Fill),
                        action_area,
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                )
                .padding([9, 12])
                .width(Fill)
                .style(theme::tool_card),
            );
        }

        container(
            column![hairline(t.rule_soft), srv_section]
                .spacing(14)
                .width(Fill),
        )
        .width(Fill)
        .padding(section_gap)
        .into()
    } else {
        container(column![]).width(Fill).into()
    };

    // 3. Custom OpenAI-compatible server URL.
    let custom_section = column![
        hairline(t.rule_soft),
        kicker("CUSTOM OPENAI-COMPATIBLE SERVER", t.ink_3),
        row![
            text_input("https://host/v1", &forms.custom_url)
                .font(fonts::MONO)
                .size(14)
                .padding([7, 10])
                .width(Fill)
                .style(theme::field_input)
                .on_input(Message::CustomUrlChanged),
            text_input("Optional API key", &forms.custom_key)
                .secure(true)
                .font(fonts::MONO)
                .size(14)
                .padding([7, 10])
                .width(Length::Fixed(200.0))
                .style(theme::field_input)
                .on_input(Message::CustomKeyChanged),
            button(text("Add server").font(fonts::UI_SEMIBOLD).size(14))
                .padding([7, 12])
                .style(theme::btn_primary)
                .on_press_maybe(
                    (!forms.custom_url.trim().is_empty() && !session.setup_working)
                        .then_some(Message::AddCustomServer)
                ),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    ]
    .spacing(8);
    let custom_slot = container(custom_section).width(Fill).padding(section_gap);

    // 4. Advanced connection settings (per-provider HTTP/1.1 & no_proxy).
    let mut adv_col = column![
        hairline(t.rule_soft),
        button(
            row![
                if forms.setup_advanced_open {
                    icons::chevron_down(13.0, Some(t.ink_3))
                } else {
                    icons::chevron_right(13.0, Some(t.ink_3))
                },
                kicker(
                    "ADVANCED CONNECTION SETTINGS (HTTP VERSION & PROXY)",
                    t.ink_3
                ),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .padding([4, 2])
        .style(theme::btn_ghost)
        .on_press(Message::ToggleSetupAdvanced),
    ]
    .spacing(8);

    if forms.setup_advanced_open {
        if session.provider_connections.is_empty() {
            adv_col = adv_col.push(
                text("No configured provider files found yet.")
                    .font(fonts::PROSE_ITALIC)
                    .size(14)
                    .color(t.ink_3),
            );
        } else {
            let mut prov_row = row![].spacing(6);
            for conn in &session.provider_connections {
                let selected = forms.advanced_conn_provider == conn.id;
                prov_row = prov_row.push(
                    button(text(&conn.id).font(fonts::MONO).size(13))
                        .padding([4, 10])
                        .style(theme::btn_pill(selected))
                        .on_press(Message::SelectAdvancedProvider(conn.id.clone())),
                );
            }
            let cur_http = forms.advanced_http();
            let can_save = !forms.advanced_conn_provider.trim().is_empty();
            let adv_card = container(
                column![
                    text("Choose provider:")
                        .font(fonts::UI_MEDIUM)
                        .size(13.5)
                        .color(t.ink_2),
                    prov_row.wrap(),
                    row![
                        text("HTTP version:")
                            .font(fonts::UI_MEDIUM)
                            .size(13.5)
                            .color(t.ink_2),
                        button(text("Inherit").font(fonts::UI_MEDIUM).size(13))
                            .padding([4, 10])
                            .style(theme::btn_pill(cur_http == ProviderHttpVersion::Inherit))
                            .on_press(Message::SetAdvancedHttpVersion(
                                ProviderHttpVersion::Inherit,
                            )),
                        button(text("HTTP/1.1 only").font(fonts::UI_MEDIUM).size(13))
                            .padding([4, 10])
                            .style(theme::btn_pill(cur_http == ProviderHttpVersion::Http1Only))
                            .on_press(Message::SetAdvancedHttpVersion(
                                ProviderHttpVersion::Http1Only,
                            )),
                        button(text("Negotiate (H2)").font(fonts::UI_MEDIUM).size(13))
                            .padding([4, 10])
                            .style(theme::btn_pill(cur_http == ProviderHttpVersion::Negotiate))
                            .on_press(Message::SetAdvancedHttpVersion(
                                ProviderHttpVersion::Negotiate,
                            )),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center)
                    .wrap(),
                    row![
                        column![
                            text("Direct connection (no_proxy)")
                                .font(fonts::UI_MEDIUM)
                                .size(14)
                                .color(t.ink),
                            text("Bypass configured HTTP proxy when talking to this provider.")
                                .font(fonts::UI)
                                .size(13)
                                .color(t.ink_3),
                        ]
                        .width(Fill),
                        toggler(forms.advanced_conn_no_proxy)
                            .on_toggle(Message::ToggleAdvancedNoProxy),
                    ]
                    .align_y(Alignment::Center),
                    row![
                        space::horizontal(),
                        button(text("Save connection").font(fonts::UI_SEMIBOLD).size(13.5))
                            .padding([5, 12])
                            .style(theme::btn_primary)
                            .on_press_maybe(can_save.then_some(Message::SaveProviderConnection)),
                    ],
                ]
                .spacing(10),
            )
            .padding([10, 12])
            .width(Fill)
            .style(theme::tool_card);
            adv_col = adv_col.push(adv_card);
        }
    }
    let mut expert = column![
        hairline(t.rule_soft),
        button(
            row![
                if forms.setup_env_open {
                    icons::chevron_down(13.0, Some(t.ink_3))
                } else {
                    icons::chevron_right(13.0, Some(t.ink_3))
                },
                text("Expert setup: environment variables")
                    .font(fonts::UI_MEDIUM)
                    .size(14)
                    .color(t.ink_2),
            ]
            .spacing(6)
            .align_y(Alignment::Center)
        )
        .padding([4, 2])
        .style(theme::btn_ghost)
        .on_press(Message::ToggleSetupEnvironment),
    ]
    .spacing(6);
    if forms.setup_env_open {
        expert = expert.push(text("Set the provider’s environment variable in your shell, then launch quack from that shell. To use a .env file, load it into the shell first.")
            .font(fonts::UI).size(14).color(t.ink_2));
        let keys: Vec<_> = session
            .services
            .iter()
            .filter_map(|service| {
                service
                    .env
                    .as_ref()
                    .map(|env| format!("{} · {env}", service.name))
            })
            .collect();
        if !keys.is_empty() {
            expert = expert.push(
                text(keys.join("\n"))
                    .font(fonts::MONO)
                    .size(13)
                    .color(t.ink_3),
            );
        }
    }
    if let Some(info) = &session.info {
        for (key, label, value) in [
            (
                "catalog.refresh",
                "Refresh the model catalog in the background",
                info.egress.catalog_refresh,
            ),
            (
                "updates.check",
                "Check for quack updates in the background",
                info.egress.updates_check,
            ),
        ] {
            let enabled = info
                .settings
                .iter()
                .any(|setting| setting.key == key && !setting.locked);
            expert = expert.push(
                row![
                    text(label)
                        .font(fonts::UI)
                        .size(14)
                        .color(t.ink_2)
                        .width(Fill),
                    toggler(value).on_toggle_maybe(enabled.then_some(move |next| {
                        Message::SettingsToggleBool {
                            key: key.to_owned(),
                            next,
                        }
                    })),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }
    }
    let content = column![
        intro_slot,
        ready_slot,
        local_slot,
        srv_slot,
        custom_slot,
        adv_col,
        container(expert).padding([12, 0]),
    ]
    .width(Fill);

    scrollable(center_x(container(content).max_width(760).width(Fill).padding(24)).width(Fill))
        .height(Fill)
        .style(theme::scrollable_paper)
        .into()
}
