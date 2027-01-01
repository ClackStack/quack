//! Field-notes transcript view capped at 76ch (`760px`), with incremental
//! streaming Markdown, collapsible field thoughts (1px neutral rule), user notes
//! (1px vermilion edge + inline Rewind / Try another model), expandable tool
//! cards (live timers, todo checklists, ask_user Q→A, linked sub-agents,
//! collapsed tail preview, inline diffs), compat discovery banner, and hover Copy.

use std::time::Instant;

use iced::border::Radius;
use iced::widget::{
    button, center_x, column, container, hover, right, row, scrollable, space, stack, text,
};
use iced::{Alignment, Background, Border, Color, Element, Fill, Length, Padding, Theme};

use crate::assets::fonts;
use crate::domain::{
    DiffLineKind, PlanStepState, compact_snippet, compact_tokens, format_duration_ms,
    parse_ask_user_detail, parse_diff, parse_plan_steps,
};
use crate::icons;
use crate::messages::{Message, ModalKind, UiForms};
use crate::session::{AgentRun, SessionState, ShowReasoningMode, TranscriptItem};
use crate::theme::{self, NoticeTone, Tokens};
use crate::widgets::markdown::CodeHighlights;
use crate::widgets::{badge, copy_button, hairline, status_dot, v_hairline};

pub const TRANSCRIPT_SCROLL_ID: &str = "quack-transcript-scroll";

pub fn view<'a>(
    session: &'a SessionState,
    forms: &'a UiForms,
    highlights: &'a CodeHighlights,
    now: Instant,
    pond_phase: f32,
    theme: &Theme,
) -> Element<'a, Message> {
    let t = Tokens::from_theme(theme);

    let update_banner: Option<Element<'a, Message>> = if let Some(upd) = &session.update_notice
        && !forms.update_banner_dismissed
    {
        Some(render_update_banner(upd, t))
    } else {
        None
    };

    let compat_banner: Option<Element<'a, Message>> =
        if !session.compat_folders.is_empty() && !forms.compat_banner_dismissed {
            Some(render_compat_banner(session, t))
        } else {
            None
        };

    if session.items.is_empty() {
        let mut col = column![].width(Fill).height(Fill);
        for banner in [update_banner, compat_banner].into_iter().flatten() {
            col = col.push(
                center_x(
                    container(banner)
                        .max_width(760)
                        .width(Fill)
                        .padding(Padding {
                            top: 14.0,
                            right: 24.0,
                            bottom: 0.0,
                            left: 24.0,
                        }),
                )
                .width(Fill),
            );
        }
        col = col.push(empty_state(session, pond_phase, t));
        return col.into();
    }

    let mut list = column![].spacing(16).width(Fill);

    if let Some(banner) = compat_banner {
        list = list.push(banner);
    }

    for item in &session.items {
        if matches!(item, TranscriptItem::Reasoning { .. })
            && session.show_reasoning == ShowReasoningMode::Hidden
        {
            continue;
        }
        list = list.push(render_item(item, session, forms, highlights, now, theme, t));
    }

    // Live activity strip at the bottom while queued or actively running.
    if !session.pending_steers.is_empty() {
        let preview = compact_snippet(&session.pending_steers.join(" · "), 120);
        list = list.push(
            container(
                row![
                    status_dot(t.warn, 7.0),
                    text(format!("Steer queued for next step — {preview}"))
                        .font(fonts::PROSE_ITALIC)
                        .size(14.5)
                        .color(t.beak_ink)
                        .width(Fill)
                        .wrapping(text::Wrapping::WordOrGlyph),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .padding([8, 12])
            .width(Fill)
            .style(theme::notice_box(NoticeTone::Warn)),
        );
    }
    if let Some(reason) = &session.queued_reason {
        list = list.push(
            container(
                row![
                    status_dot(t.sky, 7.0),
                    text(format!("Queued — waiting for {reason}"))
                        .font(fonts::PROSE_ITALIC)
                        .size(15)
                        .color(t.sky_ink),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .padding([8, 12])
            .width(Fill)
            .style(theme::notice_box(NoticeTone::Sky)),
        );
    } else if session.is_busy() {
        let elapsed_ms = session
            .turn_started_at
            .map(|st| now.saturating_duration_since(st).as_millis() as u64)
            .unwrap_or(0);
        let activity_label = if let Some(tool) = session.active_tool_summary() {
            format!("Running {tool}…")
        } else if session.turn_pending {
            "Waiting for model…".to_owned()
        } else {
            "Working…".to_owned()
        };
        let mut activity = row![
            container(status_dot(t.duck, 7.0)).padding(Padding {
                top: 6.0,
                ..Padding::ZERO
            }),
            text(activity_label)
                .font(fonts::PROSE_ITALIC)
                .size(15)
                .color(t.ink_3)
                .width(Fill)
                .wrapping(text::Wrapping::WordOrGlyph),
        ]
        .spacing(8)
        .width(Fill)
        .align_y(Alignment::Start);
        if elapsed_ms >= 1_000 {
            activity = activity.push(
                container(
                    text(format_duration_ms(elapsed_ms))
                        .font(fonts::MONO)
                        .size(13)
                        .color(t.ink_3)
                        .wrapping(text::Wrapping::None),
                )
                .padding(Padding {
                    top: 1.5,
                    ..Padding::ZERO
                }),
            );
        }
        list = list.push(activity);
    }

    let centered = center_x(container(list).max_width(760).width(Fill).padding(Padding {
        top: 20.0,
        right: 24.0,
        bottom: 24.0,
        left: 24.0,
    }))
    .width(Fill);

    let scroll = scrollable(centered)
        .id(TRANSCRIPT_SCROLL_ID)
        .height(Fill)
        .width(Fill)
        .on_scroll(move |viewport| Message::TranscriptScrolled(session.tab, viewport))
        .style(theme::scrollable_paper);

    let jump_overlay: Element<'a, Message> = if !session.transcript_pinned {
        let label = if session.is_busy() {
            "↓ Jump to live output"
        } else {
            "↓ Jump to latest"
        };
        container(
            button(text(label).font(fonts::UI_SEMIBOLD).size(13))
                .padding([6, 14])
                .style(theme::btn_primary)
                .on_press(Message::JumpToLatest),
        )
        .width(Fill)
        .height(Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::End)
        .padding(Padding {
            bottom: 14.0,
            ..Padding::ZERO
        })
        .into()
    } else {
        container(row![]).into()
    };

    let transcript = stack![scroll, jump_overlay].width(Fill).height(Fill);
    if let Some(banner) = update_banner {
        column![container(banner).padding([8, 18]), transcript]
            .height(Fill)
            .into()
    } else {
        transcript.into()
    }
}

fn render_update_banner<'a>(
    upd: &'a crate::session::UpdateNotice,
    t: Tokens,
) -> Element<'a, Message> {
    container(
        row![
            status_dot(t.duck, 7.0),
            text(format!(
                "quack {} is available (running {}).",
                upd.latest, upd.current
            ))
            .font(fonts::UI_MEDIUM)
            .size(14)
            .color(t.sky_ink)
            .width(Fill),
            button(text("Open release").font(fonts::UI_SEMIBOLD).size(13))
                .padding([4, 10])
                .style(theme::btn_primary)
                .on_press_maybe(upd.url.clone().map(Message::OpenExternalUrl)),
            button(text("Dismiss").font(fonts::UI_MEDIUM).size(13))
                .padding([4, 6])
                .style(theme::btn_ghost)
                .on_press(Message::DismissUpdateBanner),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .padding([8, 12])
    .width(Fill)
    .style(theme::notice_box(NoticeTone::Sky))
    .into()
}

fn render_compat_banner<'a>(session: &'a SessionState, t: Tokens) -> Element<'a, Message> {
    let count = session.compat_folders.len();
    let sample = session
        .compat_folders
        .first()
        .map(|f| f.path.as_str())
        .unwrap_or("");
    let headline = if count == 1 {
        format!("Found a compatible skills/commands folder ({sample})")
    } else {
        format!("Found {count} compatible skills/commands folders ({sample}, …)")
    };

    container(
        row![
            status_dot(t.sky, 7.0),
            text(headline)
                .font(fonts::UI_MEDIUM)
                .size(14)
                .color(t.sky_ink)
                .width(Fill),
            button(text("Review & import…").font(fonts::UI_SEMIBOLD).size(13))
                .padding([4, 10])
                .style(theme::btn_primary)
                .on_press(Message::OpenModal(ModalKind::Compat)),
            button(icons::close(12.0, Some(t.sky_ink)))
                .padding([4, 6])
                .style(theme::btn_ghost)
                .on_press(Message::DismissCompatBanner),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .padding([8, 12])
    .width(Fill)
    .style(theme::notice_box(NoticeTone::Sky))
    .into()
}

fn empty_state<'a>(session: &'a SessionState, pond_phase: f32, t: Tokens) -> Element<'a, Message> {
    let (heading, lead) = if session.starting {
        (
            "Opening the survey…",
            session
                .startup_detail
                .as_deref()
                .unwrap_or("Loading workspace configuration and tools."),
        )
    } else if session.closed {
        (
            "Workspace engine stopped",
            session
                .closed_reason
                .as_deref()
                .unwrap_or("Reopen the workspace from the rail to continue."),
        )
    } else if session.current_model.is_none() {
        (
            "No model selected yet",
            "Open Providers above to scan local servers or connect an API key.",
        )
    } else {
        (
            "Ready for field notes",
            "Ask a question, describe a change, or use /help and @file#symbol mentions below.",
        )
    };

    let mut body = column![
        super::welcome::welcome_duck(t, pond_phase),
        text(heading)
            .font(fonts::PROSE_SEMIBOLD)
            .size(23)
            .color(t.ink),
        text(lead)
            .font(fonts::PROSE)
            .size(16.5)
            .color(t.ink_2)
            .center(),
    ]
    .spacing(10)
    .align_x(Alignment::Center)
    .max_width(480);

    if !session.starting && !session.closed && session.current_model.is_some() {
        let hints = row![
            hint_chip("Shift+Tab", "Plan / Edit", t),
            hint_chip("Ctrl+K", "Commands", t),
            hint_chip("Ctrl+T", "Field thoughts", t),
            hint_chip("Esc×2", "Rewind", t),
        ]
        .spacing(8)
        .wrap();
        body = body.push(space::vertical().height(6));
        body = body.push(hints);
    }

    container(body)
        .width(Fill)
        .height(Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .padding(24)
        .into()
}

fn hint_chip<'a>(key: &'a str, label: &'a str, t: Tokens) -> Element<'a, Message> {
    container(
        row![
            text(key).font(fonts::MONO).size(12.5).color(t.sky_ink),
            text(label).font(fonts::UI).size(13).color(t.ink_2),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    )
    .padding([4, 9])
    .style(theme::soft_card)
    .into()
}

fn render_item<'a>(
    item: &'a TranscriptItem,
    session: &'a SessionState,
    forms: &'a UiForms,
    highlights: &'a CodeHighlights,
    now: Instant,
    theme: &Theme,
    t: Tokens,
) -> Element<'a, Message> {
    match item {
        TranscriptItem::User {
            id,
            text: body,
            files,
            images,
        } => {
            let mut inner = column![
                text("YOU").font(fonts::UI_SEMIBOLD).size(12).color(t.fail),
                text(body)
                    .font(fonts::PROSE)
                    .size(16.5)
                    .line_height(1.58)
                    .color(t.ink)
                    .width(Fill)
                    .wrapping(text::Wrapping::WordOrGlyph),
            ]
            .spacing(6)
            .width(Fill);

            if !files.is_empty() || !images.is_empty() {
                let mut chips = row![].spacing(6);
                for f in files {
                    chips = chips.push(file_chip(format!("@{f}"), t));
                }
                for img in images {
                    chips = chips.push(file_chip(format!("img:{img}"), t));
                }
                inner = inner.push(chips.wrap());
            }

            if session.can_interact() {
                let rewind_open = forms.inline_rewind_item == Some(*id);
                let action_row = row![
                    button(
                        text(if rewind_open {
                            "Hide restore"
                        } else {
                            "Restore to here…"
                        })
                        .font(fonts::UI_MEDIUM)
                        .size(12.5)
                    )
                    .padding([2, 7])
                    .style(theme::btn_ghost)
                    .on_press(Message::ToggleInlineRewind(*id)),
                    button(text("Try another model").font(fonts::UI_MEDIUM).size(12.5))
                        .padding([2, 7])
                        .style(theme::btn_ghost)
                        .on_press(Message::TryAnotherModel),
                ]
                .spacing(6)
                .align_y(Alignment::Center);
                inner = inner.push(action_row);

                if rewind_open && let Some(back) = session.user_message_back_index(*id) {
                    let changed_files: Vec<&str> = session
                        .rewind_points
                        .iter()
                        .find(|p| p.back == back)
                        .map(|p| p.files.iter().map(String::as_str).collect())
                        .unwrap_or_default();

                    let mut rewind_btns = row![
                        button(text("Conversation").font(fonts::UI_MEDIUM).size(12.5))
                            .padding([3, 8])
                            .style(theme::btn_default)
                            .on_press(Message::RewindTo {
                                back,
                                conversation: true,
                                files: false,
                                force: false,
                            }),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center);

                    if !changed_files.is_empty() {
                        rewind_btns = rewind_btns.push(
                            button(text("Files only").font(fonts::UI_MEDIUM).size(12.5))
                                .padding([3, 8])
                                .style(theme::btn_default)
                                .on_press(Message::RewindTo {
                                    back,
                                    conversation: false,
                                    files: true,
                                    force: false,
                                }),
                        );
                        rewind_btns = rewind_btns.push(
                            button(
                                text("Conversation & files")
                                    .font(fonts::UI_SEMIBOLD)
                                    .size(12.5),
                            )
                            .padding([3, 9])
                            .style(theme::btn_primary)
                            .on_press(Message::RewindTo {
                                back,
                                conversation: true,
                                files: true,
                                force: false,
                            }),
                        );
                    }
                    rewind_btns = rewind_btns.push(
                        button(text("Cancel").font(fonts::UI).size(12.5))
                            .padding([3, 7])
                            .style(theme::btn_ghost)
                            .on_press(Message::ToggleInlineRewind(*id)),
                    );

                    let note = if changed_files.is_empty() {
                        "Restore conversation to before this message.".to_owned()
                    } else {
                        format!("Files changed since: {}", changed_files.join(", "))
                    };

                    inner = inner.push(
                        container(
                            column![
                                text(note)
                                    .font(fonts::MONO)
                                    .size(12)
                                    .color(t.ink_3)
                                    .width(Fill)
                                    .wrapping(text::Wrapping::WordOrGlyph),
                                rewind_btns.wrap(),
                            ]
                            .spacing(5),
                        )
                        .padding([6, 8])
                        .width(Fill)
                        .style(theme::soft_card),
                    );
                }
            }

            // 1px vermilion left hairline (`DESIGN.md`: The 1px Edge Rule).
            let card = container(
                row![
                    v_hairline(t.fail),
                    container(inner).padding([10, 14]).width(Fill),
                ]
                .height(Length::Shrink),
            )
            .width(Fill)
            .style(move |_theme: &Theme| container::Style {
                background: Some(Background::Color(t.user_row)),
                border: Border {
                    color: t.rule_soft,
                    width: 1.0,
                    radius: Radius::from(8.0),
                },
                ..Default::default()
            });

            let copy_text = body.clone();
            hover(
                card,
                right(
                    container(copy_button(t, move || {
                        Message::CopyText(copy_text.clone(), "Copied prompt".to_owned())
                    }))
                    .padding(8),
                ),
            )
        }

        TranscriptItem::Steer { text: body, .. } => container(
            row![
                text("! STEER")
                    .font(fonts::UI_SEMIBOLD)
                    .size(11.5)
                    .color(t.beak_ink),
                text(body)
                    .font(fonts::PROSE)
                    .size(15.5)
                    .line_height(1.5)
                    .color(t.ink)
                    .width(Fill)
                    .wrapping(text::Wrapping::WordOrGlyph),
            ]
            .spacing(10)
            .align_y(Alignment::Start),
        )
        .padding([10, 14])
        .width(Fill)
        .style(theme::notice_box(NoticeTone::Warn))
        .into(),
        TranscriptItem::Assistant {
            text: raw,
            markdown,
            streaming,
            ..
        } => {
            let mut byline = row![
                text("QUACK")
                    .font(fonts::UI_SEMIBOLD)
                    .size(12)
                    .color(t.sky_ink),
            ]
            .spacing(6)
            .align_y(Alignment::Center);

            if *streaming {
                byline = byline.push(status_dot(t.duck, 6.0));
                byline = byline.push(
                    text("writing…")
                        .font(fonts::MONO)
                        .size(12.5)
                        .color(t.duck_ink),
                );
            }

            let rendered = markdown.view(theme, highlights).map(Message::Markdown);
            let block = column![byline, rendered].spacing(6).width(Fill);

            let raw_copy = raw.clone();
            hover(
                container(block).width(Fill),
                right(
                    container(copy_button(t, move || {
                        Message::CopyText(raw_copy.clone(), "Copied reply".to_owned())
                    }))
                    .padding(2),
                ),
            )
        }

        TranscriptItem::Reasoning {
            id,
            text: thoughts,
            streaming,
            expanded,
        } => {
            let label = if *streaming {
                "Field thoughts · thinking…"
            } else {
                "Field thoughts"
            };
            let chevron = if *expanded {
                icons::chevron_down(12.0, Some(t.ink_3))
            } else {
                icons::chevron_right(12.0, Some(t.ink_3))
            };
            let toggle = button(
                row![
                    chevron,
                    text(label).font(fonts::UI_SEMIBOLD).size(13).color(t.ink_3),
                ]
                .spacing(5)
                .align_y(Alignment::Center),
            )
            .padding([3, 6])
            .style(theme::btn_ghost)
            .on_press(Message::ToggleReasoning(*id));

            if *expanded {
                let body = row![
                    v_hairline(t.rule),
                    container(
                        text(thoughts)
                            .font(fonts::PROSE_ITALIC)
                            .size(15)
                            .line_height(1.5)
                            .color(t.ink_2)
                            .width(Fill)
                            .wrapping(text::Wrapping::WordOrGlyph),
                    )
                    .padding([2, 10])
                    .width(Fill),
                ]
                .height(Length::Shrink);

                column![toggle, body].spacing(4).width(Fill).into()
            } else {
                toggle.into()
            }
        }

        TranscriptItem::Tool {
            id,
            call_id,
            name,
            action,
            result,
            ok,
            output,
            detail,
            open,
            started_at,
            duration_ms,
        } => {
            let live_ms = if ok.is_none() {
                started_at.map(|st| now.saturating_duration_since(st).as_millis() as u64)
            } else {
                *duration_ms
            };
            let linked_agent = session.find_agent_for_call(call_id).map(|(_, run)| run);
            render_tool_card(
                *id,
                call_id,
                name,
                action,
                result,
                *ok,
                output,
                detail.as_deref(),
                *open,
                live_ms,
                linked_agent,
                t,
            )
        }

        TranscriptItem::System {
            tone, text: msg, ..
        } => container(
            text(msg)
                .font(fonts::UI)
                .size(14.5)
                .width(Fill)
                .wrapping(text::Wrapping::WordOrGlyph),
        )
        .padding([8, 12])
        .width(Fill)
        .style(theme::notice_box(*tone))
        .into(),

        TranscriptItem::Compacted { summary, .. } => row![
            hairline(t.rule_soft),
            container(text(summary).font(fonts::MONO).size(13).color(t.ink_3)).padding([2, 10]),
            hairline(t.rule_soft),
        ]
        .align_y(Alignment::Center)
        .width(Fill)
        .into(),

        TranscriptItem::Pruned {
            removed_tokens,
            items,
            ..
        } => {
            let label = format!(
                "Context pruned · freed ~{} tokens ({} item{})",
                compact_tokens(u64::from(*removed_tokens)),
                items.len(),
                if items.len() == 1 { "" } else { "s" }
            );
            container(
                text(label)
                    .font(fonts::MONO)
                    .size(13)
                    .color(t.ink_3)
                    .width(Fill)
                    .wrapping(text::Wrapping::WordOrGlyph),
            )
            .padding([6, 10])
            .width(Fill)
            .style(theme::soft_card)
            .into()
        }

        TranscriptItem::TurnSummary {
            text: meta,
            diff_summary,
            ..
        } => {
            let line = row![
                hairline(t.rule_soft),
                container(text(meta).font(fonts::MONO).size(12.5).color(t.ink_3)).padding([0, 8]),
                hairline(t.rule_soft),
            ]
            .align_y(Alignment::Center)
            .width(Fill);
            if let Some(ds) = diff_summary {
                let label = format!(
                    "Review {} file{} (+{} −{})",
                    ds.files,
                    if ds.files == 1 { "" } else { "s" },
                    ds.adds,
                    ds.dels
                );
                let actions = row![
                    space::horizontal(),
                    button(text(label).font(fonts::UI_MEDIUM).size(12.5))
                        .padding([3, 10])
                        .style(theme::btn_pill(false))
                        .on_press_maybe(session.can_interact().then_some(
                            Message::OpenDiffReview {
                                scope: quack_protocol::DiffScope::LastTurn,
                                path: None,
                            }
                        )),
                    button(text("Walkthrough").font(fonts::UI_MEDIUM).size(12.5))
                        .padding([3, 10])
                        .style(theme::btn_pill(false))
                        .on_press_maybe(session.can_interact().then_some(Message::OpenTour {
                            scope: quack_protocol::DiffScope::LastTurn,
                            regenerate: false,
                        })),
                    space::horizontal(),
                ]
                .spacing(8)
                .width(Fill);
                column![line, actions].spacing(6).width(Fill).into()
            } else {
                line.into()
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_tool_card<'a>(
    id: u64,
    call_id: &'a str,
    name: &'a str,
    action: &'a str,
    result: &'a str,
    ok: Option<bool>,
    output: &'a str,
    detail: Option<&'a str>,
    open: bool,
    elapsed_ms: Option<u64>,
    linked_agent: Option<&'a AgentRun>,
    t: Tokens,
) -> Element<'a, Message> {
    let dot_col = match ok {
        None => t.duck,
        Some(true) => t.ok,
        Some(false) => t.fail,
    };
    let border_col = match ok {
        None => t.duck_line,
        Some(true) => t.rule,
        Some(false) => t.fail,
    };

    let has_body =
        !output.is_empty() || detail.is_some_and(|d| !d.is_empty()) || linked_agent.is_some();

    let mut labels = column![
        text(action)
            .font(fonts::MONO)
            .size(14)
            .color(t.ink)
            .width(Fill)
            .wrapping(text::Wrapping::WordOrGlyph)
    ]
    .spacing(3)
    .width(Fill);
    let result = result.trim();
    if !result.is_empty() && result != action.trim() {
        labels = labels.push(
            text(result)
                .font(fonts::MONO)
                .size(12.5)
                .color(if ok == Some(false) { t.fail } else { t.ink_3 })
                .width(Fill)
                .wrapping(text::Wrapping::WordOrGlyph),
        );
    }

    let mut header_row = row![
        container(status_dot(dot_col, 7.0)).padding(Padding {
            top: 5.5,
            ..Padding::ZERO
        }),
        labels,
    ]
    .spacing(8)
    .width(Fill)
    .align_y(Alignment::Start);

    if name == "web_fetch" {
        header_row = header_row.push(badge("WEB", t.sky_soft, t.sky, t.sky_ink, true));
    }

    if let Some(run) = linked_agent {
        let cid = call_id.to_owned();
        header_row = header_row.push(badge(&run.agent, t.sky_soft, t.sky, t.sky_ink, true));
        header_row = header_row.push(
            button(
                text(format!("Inspect ({})", run.steps.len()))
                    .font(fonts::MONO)
                    .size(12)
                    .wrapping(text::Wrapping::None),
            )
            .padding([2, 7])
            .style(theme::btn_default)
            .on_press(Message::OpenTaskRunForCall(cid)),
        );
    }

    if let Some(ms) = elapsed_ms
        && ms >= 1_000
    {
        header_row = header_row.push(
            container(
                text(format_duration_ms(ms))
                    .font(fonts::MONO)
                    .size(12.5)
                    .color(if ok.is_none() { t.duck_ink } else { t.ink_3 })
                    .wrapping(text::Wrapping::None),
            )
            .padding(Padding {
                top: 1.5,
                ..Padding::ZERO
            }),
        );
    }

    if has_body {
        header_row = header_row.push(
            container(if open {
                icons::chevron_down(13.0, Some(t.ink_3))
            } else {
                icons::chevron_right(13.0, Some(t.ink_3))
            })
            .padding(Padding {
                top: 2.5,
                ..Padding::ZERO
            }),
        );
    }

    let head_btn = button(header_row)
        .width(Fill)
        .padding([8, 12])
        .style(theme::btn_ghost)
        .on_press_maybe(has_body.then_some(Message::ToggleTool(id)));

    let mut card_col = column![head_btn].width(Fill);

    // Linked sub-agent latest-step preview strip when collapsed.
    if !open && let Some(run) = linked_agent {
        let fetched: Vec<&str> = run
            .steps
            .iter()
            .filter(|s| s.ok == Some(true))
            .filter_map(|s| s.summary.strip_prefix("web_fetch "))
            .collect();
        if !fetched.is_empty() {
            let preview = if fetched.len() == 1 {
                format!("Fetched page: {}", fetched[0])
            } else {
                format!(
                    "Fetched {} pages: {} (+{} more)",
                    fetched.len(),
                    fetched[0],
                    fetched.len() - 1
                )
            };
            card_col = card_col.push(
                container(
                    text(compact_snippet(&preview, 140))
                        .font(fonts::MONO)
                        .size(12.5)
                        .color(t.sky_ink)
                        .width(Fill)
                        .wrapping(text::Wrapping::WordOrGlyph),
                )
                .width(Fill)
                .padding(Padding {
                    top: 0.0,
                    right: 12.0,
                    bottom: 4.0,
                    left: 27.0,
                }),
            );
        }
        let step_preview = run
            .steps
            .last()
            .map(crate::session::AgentStep::label)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                if run.summary.is_empty() {
                    run.description.as_str().into()
                } else {
                    run.summary.as_str().into()
                }
            });
        if !step_preview.is_empty() {
            card_col = card_col.push(
                container(
                    text(compact_snippet(&step_preview, 130))
                        .font(fonts::MONO)
                        .size(12.5)
                        .color(t.ink_3)
                        .width(Fill)
                        .wrapping(text::Wrapping::WordOrGlyph),
                )
                .width(Fill)
                .padding(Padding {
                    top: 0.0,
                    right: 12.0,
                    bottom: 7.0,
                    left: 27.0,
                }),
            );
        }
    }

    // In-flight web_fetch preview strip so active page fetches are obvious immediately.
    if !open && linked_agent.is_none() && name == "web_fetch" && ok.is_none() {
        let host = action
            .split_once(' ')
            .map(|(_, u)| quack_config::url_host(u))
            .unwrap_or_default();
        let fetching = if host.is_empty() {
            "Fetching web page…".to_owned()
        } else {
            format!("Fetching web page from {host}…")
        };
        card_col = card_col.push(
            container(
                text(fetching)
                    .font(fonts::MONO)
                    .size(12.5)
                    .color(t.sky_ink)
                    .width(Fill)
                    .wrapping(text::Wrapping::WordOrGlyph),
            )
            .width(Fill)
            .padding(Padding {
                top: 0.0,
                right: 12.0,
                bottom: 7.0,
                left: 27.0,
            }),
        );
    }

    // Structured collapsed preview for `todo`, `ask_user`, `web_fetch`, or finished output tail.
    let body_text = detail.filter(|d| !d.is_empty()).unwrap_or(output);
    if !open && linked_agent.is_none() && ok.is_some() && !body_text.is_empty() {
        if name == "todo" {
            let steps = parse_plan_steps(body_text);
            if !steps.is_empty() {
                card_col = card_col.push(render_todo_list(&steps, 4, t));
            }
        } else if name == "ask_user" {
            let pairs = parse_ask_user_detail(body_text);
            if !pairs.is_empty() {
                card_col = card_col.push(render_qa_pairs(&pairs, 3, t));
            }
        } else if name == "web_fetch" && ok == Some(true) {
            card_col = card_col.push(render_web_fetch_preview(body_text, t));
        } else if parse_diff(body_text).is_empty()
            && let Some(tail) = body_text
                .lines()
                .rev()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .filter(|l| *l != result && *l != action.trim())
        {
            card_col = card_col.push(
                container(
                    text(compact_snippet(tail, 150))
                        .font(fonts::MONO)
                        .size(12.5)
                        .color(t.ink_3)
                        .width(Fill)
                        .wrapping(text::Wrapping::WordOrGlyph),
                )
                .width(Fill)
                .padding(Padding {
                    top: 0.0,
                    right: 12.0,
                    bottom: 7.0,
                    left: 27.0,
                }),
            );
        }
    }

    if open && has_body {
        let body_el: Element<'a, Message> = if let Some(run) = linked_agent {
            render_agent_inline_trace(run, t)
        } else if name == "todo" && !parse_plan_steps(body_text).is_empty() {
            let steps = parse_plan_steps(body_text);
            render_todo_list(&steps, 40, t)
        } else if name == "ask_user" && !parse_ask_user_detail(body_text).is_empty() {
            let pairs = parse_ask_user_detail(body_text);
            render_qa_pairs(&pairs, 20, t)
        } else {
            let parsed = parse_diff(body_text);
            if !parsed.is_empty() {
                let mut diff_col = column![].spacing(4).width(Fill);
                for file in parsed {
                    let open_path = file.path.clone();
                    diff_col = diff_col.push(
                        row![
                            text(format!("{}  +{} −{}", file.path, file.adds, file.dels))
                                .font(fonts::MONO_MEDIUM)
                                .size(13)
                                .color(t.sky_ink)
                                .width(Fill)
                                .wrapping(text::Wrapping::WordOrGlyph),
                            button(text("Full diff…").font(fonts::UI_MEDIUM).size(12))
                                .padding([2, 7])
                                .style(theme::btn_default)
                                .on_press(Message::OpenDiff(open_path)),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                    );
                    for hunk in file.hunks {
                        diff_col = diff_col.push(
                            text(hunk.header)
                                .font(fonts::MONO)
                                .size(12.5)
                                .color(t.ink_3)
                                .width(Fill)
                                .wrapping(text::Wrapping::WordOrGlyph),
                        );
                        for line in hunk.lines.into_iter().take(120) {
                            let (prefix, bg, fg) = match line.kind {
                                DiffLineKind::Add => ("+", Some(t.add_wash()), t.ok),
                                DiffLineKind::Remove => ("−", Some(t.del_wash()), t.fail),
                                DiffLineKind::Context => (" ", None, t.ink_2),
                            };
                            let row_text = format!("{prefix}{}", line.text);
                            diff_col = diff_col.push(
                                container(
                                    text(row_text)
                                        .font(fonts::MONO)
                                        .size(13.5)
                                        .color(fg)
                                        .width(Fill)
                                        .wrapping(text::Wrapping::WordOrGlyph),
                                )
                                .width(Fill)
                                .padding([1, 6])
                                .style(move |_theme: &Theme| container::Style {
                                    background: bg.map(Background::Color),
                                    ..Default::default()
                                }),
                            );
                        }
                    }
                }
                container(diff_col).padding([6, 10]).width(Fill).into()
            } else {
                let preview: String = if body_text.len() > 6_000 {
                    let head: String = body_text.chars().take(5_500).collect();
                    format!("{head}\n… (output truncated for display)")
                } else {
                    body_text.to_owned()
                };
                container(
                    scrollable(
                        container(
                            text(preview)
                                .font(fonts::MONO)
                                .size(13.5)
                                .color(t.term_text)
                                .width(Fill)
                                .wrapping(text::Wrapping::WordOrGlyph),
                        )
                        .width(Fill)
                        .padding([8, 10]),
                    )
                    .width(Fill)
                    .height(Length::Shrink)
                    .style(theme::scrollable_pond),
                )
                .max_height(280)
                .width(Fill)
                .style(theme::terminal_box)
                .into()
            }
        };

        card_col = card_col.push(hairline(t.rule_soft));
        card_col = card_col.push(container(body_el).padding(8).width(Fill));
        let copy = if output.is_empty() { body_text } else { output };
        if !copy.is_empty() {
            card_col = card_col.push(
                right(
                    button(text("Copy output").font(fonts::UI_MEDIUM).size(12.5))
                        .padding([3, 8])
                        .style(theme::btn_ghost)
                        .on_press_with(move || {
                            Message::CopyText(copy.to_owned(), "Copied tool output".to_owned())
                        }),
                )
                .padding([0, 8]),
            );
        }
    }

    container(card_col)
        .width(Fill)
        .style(move |_theme: &Theme| container::Style {
            background: Some(Background::Color(t.bg_panel)),
            text_color: Some(t.ink),
            border: Border {
                color: border_col,
                width: 1.0,
                radius: Radius::from(9.0),
            },
            ..Default::default()
        })
        .into()
}

fn render_todo_list<'a>(
    steps: &[crate::domain::PlanStep],
    limit: usize,
    t: Tokens,
) -> Element<'a, Message> {
    let mut col = column![].spacing(4).width(Fill);
    for step in steps.iter().take(limit) {
        let (glyph, col_glyph, col_txt) = match step.state {
            PlanStepState::Done => ("✓", t.ok, t.ink_3),
            PlanStepState::Doing => ("•", t.duck_ink, t.ink),
            PlanStepState::Pending => ("○", t.ink_3, t.ink_2),
        };
        col = col.push(
            row![
                text(glyph)
                    .font(fonts::MONO_BOLD)
                    .size(13.5)
                    .color(col_glyph),
                text(step.text.clone())
                    .font(fonts::UI)
                    .size(13.5)
                    .color(col_txt)
                    .width(Fill)
                    .wrapping(text::Wrapping::WordOrGlyph),
            ]
            .spacing(7)
            .width(Fill)
            .align_y(Alignment::Start),
        );
    }
    if steps.len() > limit {
        col = col.push(
            text(format!("+{} more…", steps.len() - limit))
                .font(fonts::MONO)
                .size(12)
                .color(t.ink_3),
        );
    }
    container(col).padding([4, 12]).width(Fill).into()
}

fn render_qa_pairs<'a>(
    pairs: &[crate::domain::QaPair],
    limit: usize,
    t: Tokens,
) -> Element<'a, Message> {
    let mut col = column![].spacing(6).width(Fill);
    for pair in pairs.iter().take(limit) {
        col = col.push(
            container(
                column![
                    text(format!("Q: {}", pair.question))
                        .font(fonts::UI_MEDIUM)
                        .size(13.5)
                        .color(t.ink_2)
                        .width(Fill)
                        .wrapping(text::Wrapping::WordOrGlyph),
                    text(format!("→ {}", pair.answer))
                        .font(fonts::PROSE_SEMIBOLD)
                        .size(14)
                        .color(t.sky_ink)
                        .width(Fill)
                        .wrapping(text::Wrapping::WordOrGlyph),
                ]
                .spacing(2),
            )
            .padding([5, 9])
            .width(Fill)
            .style(theme::soft_card),
        );
    }
    container(col).padding([4, 10]).width(Fill).into()
}

fn render_web_fetch_preview<'a>(detail: &str, t: Tokens) -> Element<'a, Message> {
    let mut fetched = None;
    let mut title = None;
    let mut redirected_from = None;
    let mut status = None;
    for line in detail.lines() {
        if line.is_empty() {
            break;
        }
        if let Some(v) = line.strip_prefix("Fetched: ") {
            fetched = Some(v.trim());
        } else if let Some(v) = line.strip_prefix("Title: ") {
            title = Some(v.trim());
        } else if let Some(v) = line.strip_prefix("Redirected-From: ") {
            redirected_from = Some(v.trim());
        } else if let Some(v) = line.strip_prefix("Status: ") {
            status = Some(v.trim());
        }
    }
    let summary = match (title, status, fetched) {
        (Some(page_title), Some(st), _) => format!("Fetched page \"{page_title}\" · {st}"),
        (None, Some(st), Some(url)) => format!("Fetched page {url} · {st}"),
        (Some(page_title), None, _) => format!("Fetched page \"{page_title}\""),
        (None, None, Some(url)) => format!("Fetched page {url}"),
        (None, Some(st), None) => format!("Fetched page · {st}"),
        (None, None, None) => "Fetched web page".to_owned(),
    };
    let mut col = column![
        text(compact_snippet(&summary, 150))
            .font(fonts::MONO)
            .size(12.5)
            .color(t.sky_ink)
            .width(Fill)
            .wrapping(text::Wrapping::WordOrGlyph),
    ]
    .spacing(3)
    .width(Fill);
    if let (Some(_), Some(final_url)) = (redirected_from, fetched) {
        col = col.push(
            text(compact_snippet(&format!("Redirected → {final_url}"), 150))
                .font(fonts::MONO)
                .size(12.5)
                .color(t.warn)
                .width(Fill)
                .wrapping(text::Wrapping::WordOrGlyph),
        );
    }
    container(col)
        .width(Fill)
        .padding(Padding {
            top: 0.0,
            right: 12.0,
            bottom: 7.0,
            left: 27.0,
        })
        .into()
}

fn render_agent_inline_trace<'a>(run: &'a AgentRun, t: Tokens) -> Element<'a, Message> {
    let mut col = column![
        row![
            text(format!("{} · {}", run.agent, run.model))
                .font(fonts::MONO_MEDIUM)
                .size(13)
                .color(t.sky_ink),
            space::horizontal(),
            text(&run.summary)
                .font(fonts::MONO)
                .size(12.5)
                .color(t.ink_3),
        ]
        .spacing(8),
    ]
    .spacing(5)
    .width(Fill);

    for step in run.steps.iter().take(16) {
        let col_s = match step.ok {
            None => t.duck_ink,
            Some(true) => t.ok,
            Some(false) => t.fail,
        };
        let mark = match step.ok {
            None => "…",
            Some(true) => "✓",
            Some(false) => "✗",
        };
        col = col.push(
            text(format!("{mark} {}", step.label()))
                .font(fonts::MONO)
                .size(13)
                .color(col_s)
                .width(Fill)
                .wrapping(text::Wrapping::WordOrGlyph),
        );
    }
    if !run.text.trim().is_empty() {
        col = col.push(
            container(
                text(compact_snippet(&run.text, 500))
                    .font(fonts::PROSE)
                    .size(14)
                    .color(t.ink)
                    .width(Fill)
                    .wrapping(text::Wrapping::WordOrGlyph),
            )
            .padding([7, 10])
            .width(Fill)
            .style(theme::soft_card),
        );
    }
    col.into()
}

fn file_chip<'a>(label: String, t: Tokens) -> Element<'a, Message> {
    container(text(label).font(fonts::MONO).size(13).color(t.sky_ink))
        .padding([2, 7])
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
