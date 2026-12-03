//! Collapsible 344px Pond Right Context Rail:
//! Context gauge + segments, Plan river + circled field-mark checklist,
//! Modified files + diff + undo, Usage metrics + sparkline, Sub-agents, LSP,
//! Loaded/Available Skills, MCP usage, and Memory.

use iced::widget::{button, column, container, row, scrollable, space, stack, text};
use iced::{Alignment, Color, Element, Fill, Length, Padding, Theme};
use quack_protocol::LspServerState;

use crate::assets::fonts;
use crate::domain::{
    PlanStepState, compact_tokens, compute_spark_details, format_usd, summarize_plan,
};
use crate::icons;
use crate::messages::{Message, ModalKind, UiForms};
use crate::session::SessionState;
use crate::theme::{self, Tokens};
use crate::widgets::{
    canvas::{context_gauge, plan_river, pond_ripple, usage_sparkline},
    field_mark, hairline, kicker, status_dot,
};

pub fn view<'a>(
    session: &'a SessionState,
    forms: &'a UiForms,
    river_phase: f32,
    theme: &Theme,
) -> Element<'a, Message> {
    let t = Tokens::from_theme(theme);
    let disabled = !session.can_interact();

    let mut sections = column![].spacing(18).width(Fill);

    // -----------------------------------------------------------------------
    // 1. CONTEXT
    // -----------------------------------------------------------------------
    let mut ctx_sec = column![].spacing(8).width(Fill);
    let metrics = session.context_metrics();
    let pct_el: Element<'a, Message> = match metrics {
        Some((fill, _, near, _, _)) => text(format!("{}%", (fill * 100.0).round() as u32))
            .font(fonts::MONO_BOLD)
            .size(13)
            .color(if near { t.duck } else { t.cloth_dim })
            .into(),
        None => space::horizontal().width(0).into(),
    };
    ctx_sec = ctx_sec.push(
        row![kicker("CONTEXT", t.cloth_mut), space::horizontal(), pct_el]
            .align_y(Alignment::Center),
    );

    if let Some((fill, threshold, near, used, base)) = metrics {
        ctx_sec = ctx_sec.push(
            button(
                column![
                    context_gauge(fill, threshold, near, true, t),
                    text(format!(
                        "{} of {} tokens",
                        compact_tokens(u64::from(used)),
                        compact_tokens(u64::from(base))
                    ))
                    .font(fonts::MONO)
                    .size(12.5)
                    .color(t.cloth_dim)
                    .width(Fill)
                    .wrapping(text::Wrapping::WordOrGlyph),
                ]
                .spacing(5)
                .width(Fill),
            )
            .width(Fill)
            .padding([6, 4])
            .style(theme::btn_pond_row(false))
            .on_press(Message::ToggleContextDrawer),
        );

        if session.context_drawer_open {
            let mut seg_col = column![].spacing(5).width(Fill);
            if let Some(report) = &session.context_report {
                for seg in &report.segments {
                    seg_col = seg_col.push(
                        row![
                            text(&seg.name)
                                .font(fonts::UI_MEDIUM)
                                .size(13)
                                .color(t.cloth_dim)
                                .width(Fill)
                                .wrapping(text::Wrapping::WordOrGlyph),
                            text(compact_tokens(u64::from(seg.tokens)))
                                .font(fonts::MONO)
                                .size(12.5)
                                .color(t.cloth_ink),
                        ]
                        .spacing(6)
                        .width(Fill)
                        .align_y(Alignment::Start),
                    );
                }
            } else {
                seg_col = seg_col.push(
                    text("Reading context segments…")
                        .font(fonts::PROSE_ITALIC)
                        .size(13)
                        .color(t.cloth_mut)
                        .width(Fill)
                        .wrapping(text::Wrapping::WordOrGlyph),
                );
            }
            seg_col = seg_col.push(
                row![
                    button(text("Compact now").font(fonts::UI_MEDIUM).size(12.5))
                        .padding([4, 9])
                        .style(theme::btn_pond_mini)
                        .on_press_maybe((!disabled).then_some(Message::CompactContext)),
                    button(text("Inspect…").font(fonts::UI_MEDIUM).size(12.5))
                        .padding([4, 9])
                        .style(theme::btn_pond_mini)
                        .on_press(Message::OpenModal(ModalKind::Context)),
                ]
                .spacing(6),
            );
            ctx_sec = ctx_sec.push(
                container(seg_col)
                    .padding([8, 9])
                    .width(Fill)
                    .style(theme::pond_card),
            );
        }
    } else {
        ctx_sec = ctx_sec.push(
            text("no context yet — send a message")
                .font(fonts::PROSE_ITALIC)
                .size(13.5)
                .color(t.cloth_mut)
                .width(Fill)
                .wrapping(text::Wrapping::WordOrGlyph),
        );
    }

    // Speed & cache hit readout.
    let speed_tps = session
        .speed
        .and_then(|s| s.tokens_per_sec)
        .or_else(|| session.stats.as_ref().and_then(|s| s.tokens_per_sec));
    let cache_pct = session
        .stats
        .as_ref()
        .and_then(|s| {
            (s.prompt_tokens > 0 && s.cache_reported > 0)
                .then(|| ((s.cached_tokens * 100) / s.prompt_tokens).min(100) as u8)
        })
        .or(session.cache_hit_percent);

    if speed_tps.is_some() || cache_pct.is_some() {
        let mut parts = Vec::new();
        if let Some(tps) = speed_tps {
            parts.push(format!("{tps:.0} tok/s"));
        }
        if let Some(pct) = cache_pct {
            parts.push(format!("{pct}% cache hit"));
        }
        ctx_sec = ctx_sec.push(
            text(parts.join(" · "))
                .font(fonts::MONO)
                .size(12.5)
                .color(t.cloth_mut)
                .width(Fill)
                .wrapping(text::Wrapping::WordOrGlyph),
        );
    }

    if let Some(profile) = session
        .current_profile
        .as_deref()
        .filter(|p| !p.is_empty() && *p != "empty")
    {
        ctx_sec = ctx_sec.push(
            row![
                text("profile")
                    .font(fonts::MONO)
                    .size(12)
                    .color(t.cloth_mut),
                space::horizontal(),
                button(
                    text(profile)
                        .font(fonts::MONO)
                        .size(12.5)
                        .color(t.cloth_dim)
                        .wrapping(text::Wrapping::WordOrGlyph),
                )
                .padding([2, 6])
                .style(theme::btn_pond_mini)
                .on_press(Message::OpenModal(ModalKind::Profiles)),
            ]
            .spacing(6)
            .width(Fill)
            .align_y(Alignment::Center),
        );
    }
    sections = sections.push(ctx_sec);

    // -----------------------------------------------------------------------
    // 2. PLAN (PlanRiver + circled field-mark checklist)
    // -----------------------------------------------------------------------
    let plan = summarize_plan(&session.plan);
    if plan.total > 0 {
        let mut plan_sec = column![
            row![
                kicker("PLAN", t.cloth_mut),
                text(format!("{}/{}", plan.done, plan.total))
                    .font(fonts::MONO)
                    .size(12.5)
                    .color(if plan.complete {
                        t.cloth_ok
                    } else {
                        t.cloth_dim
                    }),
                if plan.complete {
                    Element::from(crate::widgets::badge(
                        "Complete",
                        t.cloth_deep,
                        t.cloth_ok,
                        t.cloth_ok,
                        false,
                    ))
                } else {
                    Element::from(space::horizontal().width(0))
                },
                space::horizontal(),
                text(format!("{}%", plan.percent))
                    .font(fonts::MONO_BOLD)
                    .size(12.5)
                    .color(if plan.complete {
                        t.cloth_ok
                    } else {
                        t.cloth_dim
                    }),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
            plan_river(
                plan.fraction,
                plan.complete,
                plan.current.is_some(),
                river_phase,
                false,
                t,
            ),
        ]
        .spacing(7)
        .width(Fill);

        let mut steps_col = column![].spacing(6).width(Fill);
        for (i, step) in plan.steps.into_iter().enumerate() {
            let (mark_label, ring, fill_col, fg, text_col) = match step.state {
                PlanStepState::Done => (
                    "✓".to_owned(),
                    t.cloth_ok,
                    Some(t.cloth_ok),
                    t.cloth_deep,
                    t.cloth_mut,
                ),
                PlanStepState::Doing => ((i + 1).to_string(), t.duck, None, t.duck, t.cloth_ink),
                PlanStepState::Pending => (
                    (i + 1).to_string(),
                    t.cloth_mut,
                    None,
                    t.cloth_mut,
                    t.cloth_dim,
                ),
            };
            let mut step_row = row![
                field_mark(mark_label, ring, fill_col, fg, 18.0),
                text(step.text)
                    .font(fonts::UI)
                    .size(13.5)
                    .color(text_col)
                    .width(Fill)
                    .wrapping(text::Wrapping::WordOrGlyph),
            ]
            .spacing(7)
            .width(Fill)
            .align_y(Alignment::Start);

            if step.state == PlanStepState::Doing {
                step_row = step_row.push(
                    container(
                        text("now")
                            .font(fonts::MONO_BOLD)
                            .size(11.5)
                            .color(t.duck_deep_ink),
                    )
                    .padding([1, 5])
                    .style(move |_theme: &Theme| container::Style {
                        background: Some(iced::Background::Color(t.duck)),
                        border: iced::Border {
                            radius: iced::border::Radius::from(999.0),
                            ..Default::default()
                        },
                        ..Default::default()
                    }),
                );
            }
            steps_col = steps_col.push(step_row);
        }
        plan_sec = plan_sec.push(steps_col);
        sections = sections.push(hairline(t.pond_border()));
        sections = sections.push(plan_sec);
    }

    // -----------------------------------------------------------------------
    // 3. FILES (modified files + diff review + Reveal + Undo last)
    // -----------------------------------------------------------------------
    if !session.edited_files.is_empty() {
        let mut files_sec = column![
            row![
                kicker("FILES", t.cloth_mut),
                text(session.edited_files.len().to_string())
                    .font(fonts::MONO)
                    .size(12.5)
                    .color(t.cloth_dim),
                space::horizontal(),
                button(text("Review").font(fonts::UI_MEDIUM).size(12.5))
                    .padding([2, 7])
                    .style(theme::btn_pond_mini)
                    .on_press_maybe((!session.awaiting_decision()).then_some(
                        Message::OpenDiffReview {
                            scope: quack_protocol::DiffScope::LastTurn,
                            path: None,
                        }
                    )),
                button(text("Tour").font(fonts::UI_MEDIUM).size(12.5))
                    .padding([2, 7])
                    .style(theme::btn_pond_mini)
                    .on_press_maybe((!disabled).then_some(Message::OpenTour {
                        scope: quack_protocol::DiffScope::LastTurn,
                        regenerate: false,
                    })),
                button(text("Undo last").font(fonts::UI_MEDIUM).size(12.5))
                    .padding([2, 7])
                    .style(theme::btn_pond_mini)
                    .on_press_maybe((!disabled).then_some(Message::UndoLastEdit)),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        ]
        .spacing(6)
        .width(Fill);

        for file in &session.edited_files {
            let open_path = file.path.clone();
            let reveal_path = file.path.clone();
            files_sec = files_sec.push(
                row![
                    button(
                        row![
                            text(&file.path)
                                .font(fonts::MONO)
                                .size(13)
                                .color(t.cloth_ink)
                                .width(Fill)
                                .wrapping(text::Wrapping::WordOrGlyph),
                            text(format!("+{}", file.adds))
                                .font(fonts::MONO)
                                .size(12.5)
                                .color(t.cloth_ok),
                            text(format!("−{}", file.dels))
                                .font(fonts::MONO)
                                .size(12.5)
                                .color(t.cloth_fail),
                        ]
                        .spacing(5)
                        .width(Fill)
                        .align_y(Alignment::Start),
                    )
                    .width(Fill)
                    .padding([5, 7])
                    .style(theme::btn_pond_row(false))
                    .on_press_maybe(
                        (!session.awaiting_decision()).then_some(Message::OpenDiff(open_path))
                    ),
                    button(icons::arrow_up_right(11.0, Some(t.cloth_mut)))
                        .padding([5, 6])
                        .style(theme::btn_pond_row(false))
                        .on_press_maybe(
                            (!session.closed).then_some(Message::RevealFile(reveal_path, false))
                        ),
                ]
                .spacing(2)
                .width(Fill)
                .align_y(Alignment::Start),
            );
        }
        sections = sections.push(hairline(t.pond_border()));
        sections = sections.push(files_sec);
    }

    // -----------------------------------------------------------------------
    // 4. USAGE (cost, turns, sent, cache hit, speed + sparkline)
    // -----------------------------------------------------------------------
    if let Some(stats) = &session.stats {
        let mut usage_sec = column![
            row![
                kicker("USAGE", t.cloth_mut),
                space::horizontal(),
                button(text("Details").font(fonts::UI_MEDIUM).size(12.5))
                    .padding([2, 7])
                    .style(theme::btn_pond_mini)
                    .on_press(Message::OpenModal(ModalKind::Stats)),
            ]
            .align_y(Alignment::Center),
        ]
        .spacing(6)
        .width(Fill);

        let cost_str = stats.cost.map(format_usd).unwrap_or_else(|| "—".to_owned());
        let cache_str = if stats.prompt_tokens > 0 && stats.cache_reported > 0 {
            format!(
                "{}%",
                ((stats.cached_tokens * 100) / stats.prompt_tokens).min(100)
            )
        } else {
            "—".to_owned()
        };

        let mut kv = column![
            kv_row("cost", cost_str, t),
            kv_row("turns", stats.turns.to_string(), t),
            kv_row(
                "tokens",
                compact_tokens(stats.prompt_tokens + stats.completion_tokens),
                t,
            ),
            kv_row("cache hit", cache_str, t),
        ]
        .spacing(4);

        if let Some(tps) = stats.tokens_per_sec {
            kv = kv.push(kv_row("speed", format!("{tps:.0} tok/s"), t));
        }
        if let Some(spd) = session.speed {
            kv = kv.push(kv_row("TTFT", format!("{} ms", spd.ttft_ms), t));
        }
        usage_sec = usage_sec.push(kv);

        let details = compute_spark_details(&stats.history, 24);
        if details.len() > 1 {
            let bars = details.iter().map(|d| d.geometry).collect();
            let footer: Element<'a, Message> =
                match forms.rail_spark_hover.and_then(|idx| details.get(idx)) {
                    Some(d) => {
                        let mut parts = vec![
                            format!("#{}", d.index),
                            format!("{} tok", compact_tokens(u64::from(d.total_tokens))),
                        ];
                        if let Some(pct) = d.cache_hit_pct {
                            parts.push(format!("{pct}% cached"));
                        }
                        if let Some(tps) = d.tokens_per_sec {
                            parts.push(format!("{tps:.0} t/s"));
                        }
                        text(parts.join(" · "))
                            .font(fonts::MONO)
                            .size(12.5)
                            .color(t.cloth_ink)
                            .width(Fill)
                            .wrapping(text::Wrapping::WordOrGlyph)
                            .into()
                    }
                    None => row![
                        status_dot(t.sky, 6.0),
                        text("cached").font(fonts::MONO).size(12).color(t.cloth_mut),
                        space::horizontal().width(6),
                        status_dot(t.duck, 6.0),
                        text("fresh").font(fonts::MONO).size(12).color(t.cloth_mut),
                        space::horizontal().width(6),
                        status_dot(t.cloth_ok, 6.0),
                        text("out").font(fonts::MONO).size(12).color(t.cloth_mut),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center)
                    .into(),
                };
            usage_sec = usage_sec.push(
                container(
                    column![
                        usage_sparkline(
                            bars,
                            forms.rail_spark_hover,
                            true,
                            30.0,
                            t,
                            Message::HoverRailSpark,
                        ),
                        footer,
                    ]
                    .spacing(4)
                    .width(Fill),
                )
                .padding([4, 2])
                .width(Fill),
            );
        }

        sections = sections.push(hairline(t.pond_border()));
        sections = sections.push(usage_sec);
    }

    // -----------------------------------------------------------------------
    // 5. SUB-AGENTS
    // -----------------------------------------------------------------------
    if !session.agents.is_empty() {
        let mut ag_sec = column![
            row![
                kicker("SUB-AGENTS", t.cloth_mut),
                text(session.agents.len().to_string())
                    .font(fonts::MONO)
                    .size(12.5)
                    .color(t.cloth_dim),
                space::horizontal(),
                button(text("Inspect").font(fonts::UI_MEDIUM).size(12.5))
                    .padding([2, 7])
                    .style(theme::btn_pond_mini)
                    .on_press(Message::OpenModal(ModalKind::Tasks)),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        ]
        .spacing(6)
        .width(Fill);

        for run in session.agents.iter().rev().take(4) {
            let dot = match run.ok {
                None => t.duck,
                Some(true) => t.cloth_ok,
                Some(false) => t.cloth_fail,
            };
            ag_sec = ag_sec.push(
                container(
                    column![
                        row![
                            aligned_dot(dot, 6.0, 5.5),
                            text(&run.agent)
                                .font(fonts::PROSE_SEMIBOLD)
                                .size(14)
                                .color(t.cloth_ink)
                                .width(Fill)
                                .wrapping(text::Wrapping::WordOrGlyph),
                            text(format!("{} calls", run.tool_calls))
                                .font(fonts::MONO)
                                .size(12)
                                .color(t.cloth_mut),
                        ]
                        .spacing(6)
                        .width(Fill)
                        .align_y(Alignment::Start),
                        text(&run.description)
                            .font(fonts::UI)
                            .size(13)
                            .color(t.cloth_dim)
                            .width(Fill)
                            .wrapping(text::Wrapping::WordOrGlyph),
                    ]
                    .spacing(3)
                    .width(Fill),
                )
                .padding([6, 8])
                .width(Fill)
                .style(theme::pond_card),
            );
        }
        sections = sections.push(hairline(t.pond_border()));
        sections = sections.push(ag_sec);
    }

    // -----------------------------------------------------------------------
    // 6. ACTIVE LSP SERVERS
    // -----------------------------------------------------------------------
    let active_lsp: Vec<_> = session
        .lsp_servers
        .iter()
        .filter(|s| !matches!(s.state, LspServerState::Idle | LspServerState::NotInstalled))
        .collect();
    if !active_lsp.is_empty() {
        let mut lsp_sec = column![
            row![
                kicker("LSP", t.cloth_mut),
                space::horizontal(),
                button(text("Diagnostics").font(fonts::UI_MEDIUM).size(12.5))
                    .padding([2, 7])
                    .style(theme::btn_pond_mini)
                    .on_press(Message::OpenModal(ModalKind::Diagnostics)),
            ]
            .align_y(Alignment::Center),
        ]
        .spacing(5)
        .width(Fill);

        for srv in active_lsp {
            let dot = match srv.state {
                LspServerState::Ready => t.cloth_ok,
                LspServerState::Starting | LspServerState::Indexing => t.duck,
                LspServerState::Failed | LspServerState::Exited => t.cloth_fail,
                _ => t.cloth_mut,
            };
            lsp_sec = lsp_sec.push(
                row![
                    aligned_dot(dot, 6.0, 5.5),
                    text(&srv.id)
                        .font(fonts::MONO)
                        .size(13)
                        .color(t.cloth_ink)
                        .width(Fill)
                        .wrapping(text::Wrapping::WordOrGlyph),
                    text(srv.state.label())
                        .font(fonts::MONO)
                        .size(12)
                        .color(t.cloth_mut),
                ]
                .spacing(6)
                .width(Fill)
                .align_y(Alignment::Start),
            );
        }
        sections = sections.push(hairline(t.pond_border()));
        sections = sections.push(lsp_sec);
    }

    // -----------------------------------------------------------------------
    // 7. SKILLS
    // -----------------------------------------------------------------------
    if !session.skills.is_empty()
        || !session.loaded_skills.is_empty()
        || !session.compat_folders.is_empty()
    {
        let loaded_set = session.loaded_skill_set();
        let mut sk_head = row![
            kicker("SKILLS", t.cloth_mut),
            text(format!(
                "{}/{}",
                session.loaded_skills.len(),
                session.skills.len()
            ))
            .font(fonts::MONO)
            .size(12.5)
            .color(t.cloth_dim),
            space::horizontal(),
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        if !session.compat_folders.is_empty() {
            sk_head = sk_head.push(
                button(text("Import").font(fonts::UI_MEDIUM).size(12.5))
                    .padding([2, 7])
                    .style(theme::btn_pond_mini)
                    .on_press(Message::OpenModal(ModalKind::Compat)),
            );
        }
        if !session.skills.is_empty() {
            sk_head = sk_head.push(
                button(
                    text(if session.skills_drawer_open {
                        "Hide"
                    } else {
                        "All"
                    })
                    .font(fonts::UI_MEDIUM)
                    .size(12.5),
                )
                .padding([2, 7])
                .style(theme::btn_pond_mini)
                .on_press(Message::ToggleSkillsDrawer),
            );
        }

        let mut sk_sec = column![sk_head].spacing(5).width(Fill);

        for loaded in &session.loaded_skills {
            sk_sec = sk_sec.push(
                row![
                    aligned_dot(t.cloth_ok, 6.0, 5.5),
                    text(loaded)
                        .font(fonts::MONO)
                        .size(13)
                        .color(t.cloth_ink)
                        .width(Fill)
                        .wrapping(text::Wrapping::WordOrGlyph),
                ]
                .spacing(6)
                .width(Fill)
                .align_y(Alignment::Start),
            );
        }

        if session.skills_drawer_open {
            for sk in session
                .skills
                .iter()
                .filter(|s| !loaded_set.contains(s.name.as_str()))
                .take(12)
            {
                let cmd = format!("/{}", sk.name);
                sk_sec = sk_sec.push(
                    button(
                        text(&sk.name)
                            .font(fonts::MONO)
                            .size(12.5)
                            .color(t.cloth_dim)
                            .width(Fill)
                            .wrapping(text::Wrapping::WordOrGlyph),
                    )
                    .width(Fill)
                    .padding([3, 6])
                    .style(theme::btn_pond_row(false))
                    .on_press(Message::InsertSlash(cmd)),
                );
            }
        }
        sections = sections.push(hairline(t.pond_border()));
        sections = sections.push(sk_sec);
    }

    // -----------------------------------------------------------------------
    // 8. MCP
    // -----------------------------------------------------------------------
    let used = session.used_mcp_servers.len();
    let unused = session.unused_mcp_servers().count();
    if used + unused > 0 {
        let mut head = row![
            kicker("MCP", t.cloth_mut),
            text(format!("{used}/{} used", used + unused))
                .font(fonts::MONO)
                .size(12.5)
                .color(t.cloth_dim),
            space::horizontal(),
        ]
        .spacing(6)
        .align_y(Alignment::Center);
        if unused > 0 {
            let toggle = if session.mcp_drawer_open {
                "Hide unused"
            } else {
                "Show unused"
            };
            head = head.push(
                button(text(toggle).font(fonts::UI_MEDIUM).size(12.5))
                    .padding([2, 7])
                    .style(theme::btn_pond_mini)
                    .on_press(Message::ToggleMcpDrawer),
            );
        }
        let mut mcp = column![head].spacing(5).width(Fill);
        for (server, used) in session.visible_mcp_servers() {
            mcp = mcp.push(
                row![
                    text(server)
                        .font(fonts::MONO)
                        .size(13)
                        .color(t.cloth_ink)
                        .width(Fill)
                        .wrapping(text::Wrapping::WordOrGlyph),
                    text(if used { "Used" } else { "Unused" })
                        .font(fonts::UI_MEDIUM)
                        .size(12)
                        .color(if used { t.cloth_ok } else { t.cloth_mut }),
                ]
                .spacing(6)
                .width(Fill)
                .align_y(Alignment::Start),
            );
        }
        sections = sections.push(hairline(t.pond_border())).push(mcp);
    }

    // -----------------------------------------------------------------------
    // 9. MEMORY
    // -----------------------------------------------------------------------
    let mut mem_sec = column![
        row![
            kicker("MEMORY", t.cloth_mut),
            text(session.memory_notes.len().to_string())
                .font(fonts::MONO)
                .size(12.5)
                .color(t.cloth_dim),
            space::horizontal(),
            button(text("Manage").font(fonts::UI_MEDIUM).size(12.5))
                .padding([2, 7])
                .style(theme::btn_pond_mini)
                .on_press(Message::OpenModal(ModalKind::Memory)),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    ]
    .spacing(5)
    .width(Fill);

    if session.memory_notes.is_empty() {
        mem_sec = mem_sec.push(
            text("No saved notes yet.")
                .font(fonts::PROSE_ITALIC)
                .size(13)
                .color(t.cloth_mut)
                .width(Fill)
                .wrapping(text::Wrapping::WordOrGlyph),
        );
    } else {
        for note in session.memory_notes.iter().take(4) {
            mem_sec = mem_sec.push(
                row![
                    text(&note.name)
                        .font(fonts::UI)
                        .size(13)
                        .color(t.cloth_dim)
                        .width(Fill)
                        .wrapping(text::Wrapping::WordOrGlyph),
                    text(&note.scope)
                        .font(fonts::MONO)
                        .size(11.5)
                        .color(t.cloth_mut),
                ]
                .spacing(6)
                .width(Fill)
                .align_y(Alignment::Start),
            );
        }
    }
    sections = sections.push(hairline(t.pond_border()));
    sections = sections.push(mem_sec);

    container(stack![
        pond_ripple(t),
        scrollable(container(sections).padding([16, 14]).width(Fill))
            .width(Fill)
            .height(Fill)
            .direction(scrollable::Direction::Vertical(
                scrollable::Scrollbar::new()
                    .width(6)
                    .scroller_width(6)
                    .spacing(4),
            ))
            .style(theme::scrollable_pond),
    ])
    .width(Length::Fixed(344.0))
    .height(Fill)
    .style(theme::pond_rail)
    .into()
}

fn aligned_dot<'a>(color: Color, size: f32, top: f32) -> Element<'a, Message> {
    container(status_dot(color, size))
        .padding(Padding {
            top,
            ..Padding::ZERO
        })
        .into()
}

fn kv_row<'a>(k: &'a str, v: String, t: Tokens) -> Element<'a, Message> {
    row![
        text(k).font(fonts::MONO).size(12.5).color(t.cloth_mut),
        space::horizontal(),
        text(v).font(fonts::MONO_MEDIUM).size(13).color(t.cloth_ink),
    ]
    .align_y(Alignment::Center)
    .width(Fill)
    .into()
}
