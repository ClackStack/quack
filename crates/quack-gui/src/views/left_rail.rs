//! Full-height Pond Left Rail: brand head, `[ Projects | Jobs ]` tab switcher,
//! open project cards containing their jobs, and urgency-ordered Jobs triage view.

use std::collections::{HashMap, HashSet};

use iced::widget::{button, column, container, image, row, scrollable, space, stack, text};
use iced::{Alignment, Color, Element, Fill, Length, Padding, Theme};
use quack_protocol::ExportFormat;

use crate::assets::{self, fonts};
use crate::domain::{
    JobCategory, describe_job, format_usd, project_jobs, project_name, shorten_home, sort_jobs,
    summarize_jobs,
};
use crate::icons;
use crate::messages::{Message, RailTab};
use crate::session::SessionState;
use crate::theme::{self, Tokens};
use crate::widgets::{
    badge,
    canvas::{plan_river, pond_ripple},
    hairline, kicker, status_dot,
};
use crate::{RecentFolder, TabId};

#[allow(clippy::too_many_arguments)]
pub fn view<'a>(
    active: &'a SessionState,
    sessions: &'a [SessionState],
    recent: &'a [RecentFolder],
    collapsed_projects: &'a HashSet<TabId>,
    rail_tab: RailTab,
    job_filter: Option<JobCategory>,
    opening: bool,
    river_phase: f32,
    theme: &Theme,
) -> Element<'a, Message> {
    let t = Tokens::from_theme(theme);
    let counts = summarize_jobs(sessions);
    let projects = project_groups(sessions);

    // Brand mark: bundled icon.png (27px) beside Bitter 700 19px wordmark.
    let version = active
        .info
        .as_ref()
        .map(|i| i.version.as_str())
        .unwrap_or("");
    let brand = row![
        image(assets::duck_icon())
            .width(Length::Fixed(27.0))
            .height(Length::Fixed(27.0)),
        text("quack")
            .font(fonts::PROSE_BOLD)
            .size(21)
            .color(t.cloth_ink),
        space::horizontal(),
        text(version)
            .font(fonts::MONO)
            .size(12.5)
            .color(t.cloth_mut),
    ]
    .spacing(9)
    .align_y(Alignment::Center);

    // Two-way [ Projects | Jobs ] tab switcher.
    let projects_tab = button(
        row![
            text("Projects").font(fonts::UI_SEMIBOLD).size(14),
            badge(
                projects.len().to_string(),
                t.cloth_deep,
                t.pond_border(),
                t.cloth_dim,
                true,
            ),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    )
    .width(Fill)
    .padding([6, 8])
    .style(theme::btn_pond_tab(rail_tab == RailTab::Projects))
    .on_press(Message::SetRailTab(RailTab::Projects));

    let jobs_badge_bg = if counts.input > 0 {
        t.duck
    } else if counts.error > 0 {
        t.cloth_fail
    } else {
        t.cloth_deep
    };
    let jobs_badge_fg = if counts.input > 0 || counts.error > 0 {
        t.duck_deep_ink
    } else {
        t.cloth_dim
    };
    let jobs_count_display = if counts.attention > 0 {
        counts.attention
    } else {
        counts.total
    };

    let jobs_tab = button(
        row![
            text("Jobs").font(fonts::UI_SEMIBOLD).size(14),
            badge(
                jobs_count_display.to_string(),
                jobs_badge_bg,
                Color::TRANSPARENT,
                jobs_badge_fg,
                true,
            ),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    )
    .width(Fill)
    .padding([6, 8])
    .style(theme::btn_pond_tab(rail_tab == RailTab::Jobs))
    .on_press(Message::SetRailTab(RailTab::Jobs));

    let tab_bar = container(row![projects_tab, jobs_tab].spacing(4))
        .padding(3)
        .width(Fill)
        .style(theme::pond_tabs_track);

    let panel_body: Element<'a, Message> = match rail_tab {
        RailTab::Projects => {
            projects_panel(active, &projects, recent, collapsed_projects, opening, t)
        }
        RailTab::Jobs => jobs_panel(active.tab, sessions, job_filter, river_phase, t),
    };

    let content = column![
        brand,
        tab_bar,
        scrollable(panel_body)
            .width(Fill)
            .height(Fill)
            .direction(scrollable::Direction::Vertical(
                scrollable::Scrollbar::new()
                    .width(6)
                    .scroller_width(6)
                    .spacing(4),
            ))
            .style(theme::scrollable_pond),
    ]
    .spacing(12)
    .padding([16, 12])
    .width(Fill)
    .height(Fill);

    container(stack![pond_ripple(t), content])
        .width(Length::Fixed(356.0))
        .height(Fill)
        .style(theme::pond_rail)
        .into()
}

fn project_groups(sessions: &[SessionState]) -> Vec<Vec<&SessionState>> {
    let mut indices = HashMap::new();
    let mut groups = Vec::<Vec<_>>::new();
    for session in sessions {
        let index = *indices.entry(session.workspace_root()).or_insert_with(|| {
            groups.push(Vec::new());
            groups.len() - 1
        });
        groups[index].push(session);
    }
    groups
}

fn projects_panel<'a>(
    active: &'a SessionState,
    projects: &[Vec<&'a SessionState>],
    recent: &'a [RecentFolder],
    collapsed_projects: &'a HashSet<TabId>,
    opening: bool,
    t: Tokens,
) -> Element<'a, Message> {
    let mut col = column![
        kicker("PROJECTS", t.cloth_mut),
        button(
            row![
                icons::folder_plus(14.0, Some(t.cloth_ink)),
                text(if opening {
                    "Opening project…"
                } else {
                    "Open a project…"
                })
                .font(fonts::UI_SEMIBOLD)
                .size(14)
                .color(t.cloth_ink),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .width(Fill)
        .padding([8, 10])
        .style(theme::btn_pond_action)
        .on_press_maybe((!opening).then_some(Message::PickFolder)),
    ]
    .spacing(8)
    .width(Fill);

    // Open workspaces — the active workspace renders as a deep-pond card containing its jobs.
    for project in projects {
        let selected = project.iter().copied().find(|s| s.tab == active.tab);
        let session = selected.unwrap_or_else(|| project.last().expect("nonempty project"));
        let summary = describe_job(session);
        let name = project_name(session.workspace_root());
        let short = shorten_home(session.workspace_root());

        if selected.is_some() {
            let collapsed = collapsed_projects.contains(&project[0].tab);
            col = col.push(active_project_card(
                session, project, &summary, collapsed, opening, t,
            ));
        } else {
            let dot_col = category_color(summary.category, t);
            let tab_id = session.tab;
            let status = if project.len() > 1 {
                format!("{} jobs", project.len())
            } else {
                summary.compact_status.to_owned()
            };
            col = col.push(
                container(
                    row![
                        button(
                            column![
                                row![
                                    aligned_dot(dot_col, 7.0, 6.0),
                                    text(name)
                                        .font(fonts::PROSE_SEMIBOLD)
                                        .size(15)
                                        .color(t.cloth_ink)
                                        .width(Fill)
                                        .wrapping(text::Wrapping::WordOrGlyph),
                                ]
                                .spacing(7)
                                .width(Fill)
                                .align_y(Alignment::Start),
                                text(format!("{short} · {status}"))
                                    .font(fonts::MONO)
                                    .size(12.5)
                                    .color(t.cloth_mut)
                                    .width(Fill)
                                    .wrapping(text::Wrapping::WordOrGlyph),
                            ]
                            .spacing(3)
                            .width(Fill),
                        )
                        .width(Fill)
                        .padding([8, 9])
                        .style(theme::btn_pond_row(false))
                        .on_press(Message::SelectTab(tab_id)),
                        button(icons::close(12.0, Some(t.cloth_mut)))
                            .padding([6, 6])
                            .style(theme::btn_pond_row(false))
                            .on_press(Message::CloseTab(tab_id)),
                    ]
                    .width(Fill)
                    .align_y(Alignment::Center),
                )
                .width(Fill)
                .style(theme::pond_card),
            );
        }
    }

    // Recent closed folders not currently open.
    let unopened: Vec<&RecentFolder> = recent
        .iter()
        .filter(|r| {
            !projects
                .iter()
                .any(|project| project[0].workspace_root() == r.path)
        })
        .take(6)
        .collect();

    if !unopened.is_empty() {
        col = col.push(space::vertical().height(6));
        col = col.push(kicker("RECENT", t.cloth_mut));
        for folder in unopened {
            let name = project_name(&folder.path);
            let short = shorten_home(&folder.path);
            let path = folder.path.clone();
            col = col.push(
                button(
                    row![
                        icons::folder(13.0, Some(t.cloth_mut)),
                        column![
                            text(name)
                                .font(fonts::PROSE_SEMIBOLD)
                                .size(14.5)
                                .color(t.cloth_dim)
                                .width(Fill)
                                .wrapping(text::Wrapping::WordOrGlyph),
                            text(short)
                                .font(fonts::MONO)
                                .size(12)
                                .color(t.cloth_mut)
                                .width(Fill)
                                .wrapping(text::Wrapping::WordOrGlyph),
                        ]
                        .spacing(2)
                        .width(Fill),
                        icons::chevron_right(12.0, Some(t.cloth_mut)),
                    ]
                    .spacing(7)
                    .width(Fill)
                    .align_y(Alignment::Center),
                )
                .width(Fill)
                .padding([7, 8])
                .style(theme::btn_pond_row(false))
                .on_press_maybe((!opening).then_some(Message::OpenFolder {
                    cwd: path,
                    resume_latest: true,
                })),
            );
        }
    }

    col.into()
}

fn active_project_card<'a>(
    session: &'a SessionState,
    project: &[&'a SessionState],
    summary: &crate::domain::JobSummary,
    collapsed: bool,
    opening: bool,
    t: Tokens,
) -> Element<'a, Message> {
    let disabled = !session.can_interact();
    let jobs = project_jobs(
        &session.sessions,
        session.session_id.as_deref(),
        &session.title,
    );

    let chevron = if collapsed {
        icons::chevron_right(13.0, Some(t.cloth_mut))
    } else {
        icons::chevron_down(13.0, Some(t.cloth_mut))
    };
    let short = shorten_home(session.workspace_root());
    let subtitle = if collapsed && project.len() > 1 {
        format!("{short} · {} jobs", project.len())
    } else if collapsed {
        format!("{short} · {}", summary.compact_status)
    } else {
        short
    };

    let head = row![
        button(
            row![
                chevron,
                column![
                    row![
                        aligned_dot(t.duck, 7.0, 6.0),
                        text(project_name(session.workspace_root()))
                            .font(fonts::PROSE_SEMIBOLD)
                            .size(15.5)
                            .color(t.cloth_ink)
                            .width(Fill)
                            .wrapping(text::Wrapping::WordOrGlyph),
                    ]
                    .spacing(7)
                    .width(Fill)
                    .align_y(Alignment::Start),
                    text(subtitle)
                        .font(fonts::MONO)
                        .size(12.5)
                        .color(t.cloth_mut)
                        .width(Fill)
                        .wrapping(text::Wrapping::WordOrGlyph),
                ]
                .spacing(2)
                .width(Fill),
            ]
            .spacing(6)
            .width(Fill)
            .align_y(Alignment::Center),
        )
        .width(Fill)
        .padding([4, 4])
        .style(theme::btn_pond_row(false))
        .on_press(Message::ToggleProjectCollapsed(project[0].tab)),
        button(icons::close(12.0, Some(t.cloth_mut)))
            .padding([5, 6])
            .style(theme::btn_pond_row(false))
            .on_press(Message::CloseTab(session.tab)),
    ]
    .width(Fill)
    .align_y(Alignment::Center);

    if collapsed {
        return container(head)
            .padding([6, 8])
            .width(Fill)
            .style(theme::pond_card)
            .into();
    }

    let job_actions = row![
        button(text("New job").font(fonts::UI_MEDIUM).size(12.5))
            .padding([3, 7])
            .style(theme::btn_pond_mini)
            .on_press_maybe((!opening && session.can_start_job()).then_some(Message::NewJob)),
        button(text("Branch").font(fonts::UI_MEDIUM).size(12.5))
            .padding([3, 7])
            .style(theme::btn_pond_mini)
            .on_press_maybe(
                (!disabled && !session.items.is_empty()).then_some(Message::ForkSession)
            ),
        button(text("Worktree").font(fonts::UI_MEDIUM).size(12.5))
            .padding([3, 7])
            .style(theme::btn_pond_mini)
            .on_press_maybe((!disabled).then_some(Message::ForkWorktree)),
        button(icons::refresh(11.0, Some(t.cloth_dim)))
            .padding([4, 6])
            .style(theme::btn_pond_mini)
            .on_press_maybe((!session.closed).then_some(Message::RefreshSessions)),
    ]
    .spacing(4)
    .align_y(Alignment::Center);

    let mut jobs_col = column![
        row![kicker("JOBS", t.cloth_mut), space::horizontal()],
        job_actions,
    ]
    .spacing(7)
    .width(Fill);

    for job in project {
        let active = job.tab == session.tab;
        let summary = describe_job(job);
        let title = if active {
            match &jobs.open_reference {
                Some(reference) => format!("{} ({reference})", jobs.open_title),
                None => jobs.open_title.clone(),
            }
        } else {
            summary.title
        };
        let dot = category_color(summary.category, t);
        let style = if summary.category == JobCategory::Error {
            theme::pond_job_error
        } else if active {
            theme::pond_job
        } else {
            theme::pond_card
        };
        jobs_col = jobs_col.push(
            container(
                button(
                    column![
                        row![
                            aligned_dot(dot, 7.0, 5.5),
                            text(title)
                                .font(fonts::PROSE_SEMIBOLD)
                                .size(14.5)
                                .color(t.cloth_ink)
                                .width(Fill)
                                .wrapping(text::Wrapping::WordOrGlyph),
                        ]
                        .spacing(6)
                        .width(Fill)
                        .align_y(Alignment::Start),
                        text(summary.status_label)
                            .font(fonts::MONO)
                            .size(12.5)
                            .color(dot)
                            .width(Fill)
                            .wrapping(text::Wrapping::WordOrGlyph),
                    ]
                    .spacing(3)
                    .width(Fill),
                )
                .padding([8, 10])
                .width(Fill)
                .style(theme::btn_pond_row(false))
                .on_press(Message::SelectTab(job.tab)),
            )
            .width(Fill)
            .style(style),
        );
    }

    if !session.items.is_empty() {
        jobs_col = jobs_col.push(
            row![
                text("Field notes")
                    .font(fonts::UI)
                    .size(12.5)
                    .color(t.cloth_mut),
                space::horizontal(),
                button(text("MD").font(fonts::MONO).size(12))
                    .padding([2, 6])
                    .style(theme::btn_pond_mini)
                    .on_press(Message::ExportSession(ExportFormat::Markdown)),
                button(text("JSON").font(fonts::MONO).size(12))
                    .padding([2, 6])
                    .style(theme::btn_pond_mini)
                    .on_press(Message::ExportSession(ExportFormat::Json)),
            ]
            .spacing(4)
            .width(Fill)
            .align_y(Alignment::Center),
        );
    }

    for saved in jobs
        .saved
        .into_iter()
        .filter(|saved| {
            !project
                .iter()
                .any(|job| job.session_id.as_deref() == Some(saved.summary.id.0.as_str()))
        })
        .take(12)
    {
        let label = match saved.reference {
            Some(r) => format!("{} ({r})", saved.display_title),
            None => saved.display_title,
        };
        let meta = format!("{} · {}t", saved.summary.age, saved.summary.turns);
        let id = saved.summary.id;
        jobs_col = jobs_col.push(
            button(
                column![
                    text(label)
                        .font(fonts::PROSE)
                        .size(14)
                        .color(t.cloth_dim)
                        .width(Fill)
                        .wrapping(text::Wrapping::WordOrGlyph),
                    text(meta)
                        .font(fonts::MONO)
                        .size(12)
                        .color(t.cloth_mut)
                        .width(Fill)
                        .wrapping(text::Wrapping::WordOrGlyph),
                ]
                .spacing(2)
                .width(Fill),
            )
            .width(Fill)
            .padding([6, 8])
            .style(theme::btn_pond_row(false))
            .on_press_maybe((!disabled).then_some(Message::ResumeSession(id))),
        );
    }

    container(
        column![head, hairline(t.pond_border()), jobs_col]
            .spacing(10)
            .width(Fill),
    )
    .padding([10, 10])
    .width(Fill)
    .style(theme::pond_card)
    .into()
}

fn jobs_panel<'a>(
    active_tab: TabId,
    sessions: &'a [SessionState],
    filter: Option<JobCategory>,
    river_phase: f32,
    t: Tokens,
) -> Element<'a, Message> {
    let counts = summarize_jobs(sessions);
    let mut filters = row![].spacing(4);
    for (category, label) in [
        (None, "All"),
        (Some(JobCategory::Input), "Input"),
        (Some(JobCategory::Error), "Issues"),
        (Some(JobCategory::Working), "Live"),
        (Some(JobCategory::Ready), "Ready"),
    ] {
        filters = filters.push(
            button(text(label).font(fonts::UI_MEDIUM).size(12.5))
                .padding([4, 6])
                .style(theme::btn_pond_tab(filter == category))
                .on_press(Message::SetJobFilter(category)),
        );
    }
    let mut col = column![
        container(
            text(format!(
                "{} need input · {} issues · {} live · {} ready",
                counts.input, counts.error, counts.working, counts.ready
            ))
            .font(fonts::UI)
            .size(13.5)
            .color(t.cloth_ink)
        )
        .padding([7, 8])
        .width(Fill)
        .style(theme::pond_job),
        filters.wrap(),
    ]
    .spacing(8)
    .width(Fill);
    let jobs: Vec<_> = sort_jobs(sessions)
        .into_iter()
        .filter(|job| filter.is_none_or(|category| category == job.category))
        .collect();

    if jobs.is_empty() {
        col = col.push(
            text("No jobs in this view.")
                .font(fonts::PROSE_ITALIC)
                .size(14.5)
                .color(t.cloth_mut),
        );
        return col.into();
    }

    for job in jobs {
        let session = sessions.iter().find(|s| s.tab == job.tab);
        let is_current = job.tab == active_tab;
        let dot_col = category_color(job.category, t);

        let mut meta_parts = vec![job.project.clone()];
        if let Some(branch) = &job.branch {
            meta_parts.push(branch.clone());
        }
        if let Some(pct) = job.context_pct {
            meta_parts.push(format!("{pct}% ctx"));
        }
        if let Some(cost) = job.cost_usd {
            meta_parts.push(format_usd(cost));
        }

        let open = Message::SelectTab(job.tab);
        let mut summary = column![
            row![
                aligned_dot(dot_col, 7.0, 6.0),
                text(job.title)
                    .font(fonts::PROSE_SEMIBOLD)
                    .size(15)
                    .color(t.cloth_ink)
                    .wrapping(text::Wrapping::WordOrGlyph)
                    .width(Fill),
                badge(job.status_label, t.cloth_deep, dot_col, dot_col, false,),
            ]
            .spacing(6)
            .width(Fill)
            .align_y(Alignment::Start),
            text(meta_parts.join(" · "))
                .font(fonts::MONO)
                .size(12)
                .color(t.cloth_mut)
                .width(Fill)
                .wrapping(text::Wrapping::WordOrGlyph),
            text(job.detail)
                .font(fonts::UI)
                .size(13.5)
                .color(t.cloth_dim)
                .width(Fill)
                .wrapping(text::Wrapping::WordOrGlyph),
        ]
        .spacing(5)
        .width(Fill);
        if job.plan_total > 0 {
            let paddling = session.is_some_and(|s| s.plan.contains("[~]"));
            summary = summary.push(plan_river(
                job.plan_fraction,
                job.plan_done == job.plan_total,
                paddling,
                river_phase,
                true,
                t,
            ));
        }
        let mut card_col = column![
            button(summary)
                .padding(4)
                .width(Fill)
                .style(theme::btn_pond_row(false))
                .on_press(open.clone()),
        ]
        .spacing(5)
        .width(Fill);

        if let Some(session) = session {
            for (index, run) in session.sidebar_agents().rev().take(3) {
                let color = match run.ok {
                    None => t.duck,
                    Some(true) => t.cloth_ok,
                    Some(false) => t.cloth_fail,
                };
                card_col = card_col.push(
                    button(
                        row![
                            status_dot(color, 6.0),
                            text(&run.agent)
                                .font(fonts::UI_MEDIUM)
                                .size(12.5)
                                .color(t.cloth_ink),
                            text(&run.description)
                                .font(fonts::UI)
                                .size(12.5)
                                .color(t.cloth_dim)
                                .width(Fill)
                                .wrapping(text::Wrapping::WordOrGlyph),
                            icons::chevron_right(11.0, Some(t.cloth_mut)),
                        ]
                        .spacing(5)
                        .align_y(Alignment::Center),
                    )
                    .width(Fill)
                    .padding([3, 6])
                    .style(theme::btn_pond_mini)
                    .on_press(Message::OpenJobAgent {
                        tab: job.tab,
                        index,
                    }),
                );
            }
        }

        let mut actions = row![
            button(text(job.action_label).font(fonts::UI_SEMIBOLD).size(13))
                .padding([4, 9])
                .style(if job.category == JobCategory::Input {
                    theme::btn_primary
                } else {
                    theme::btn_pond_mini
                })
                .on_press(open),
        ]
        .spacing(5)
        .width(Fill)
        .align_y(Alignment::Center);

        if job.can_interrupt {
            actions = actions.push(
                button(text("Stop").font(fonts::UI_MEDIUM).size(12.5))
                    .padding([4, 8])
                    .style(theme::btn_pond_mini)
                    .on_press(Message::InterruptTab(job.tab)),
            );
        }
        if job.can_dismiss_issue {
            actions = actions.push(
                button(text("Dismiss").font(fonts::UI_MEDIUM).size(12.5))
                    .padding([4, 8])
                    .style(theme::btn_pond_mini)
                    .on_press(Message::DismissIssue(job.tab)),
            );
        }
        if job.can_reopen {
            actions = actions.push(
                button(text("Reopen").font(fonts::UI_MEDIUM).size(12.5))
                    .padding([4, 8])
                    .style(theme::btn_pond_mini)
                    .on_press(Message::ReopenTab(job.tab)),
            );
        }
        actions = actions.push(space::horizontal());
        actions = actions.push(
            button(text("Close").font(fonts::UI).size(12.5))
                .padding([4, 7])
                .style(theme::btn_pond_mini)
                .on_press(Message::CloseTab(job.tab)),
        );

        card_col = card_col.push(actions);

        let style = if job.category == JobCategory::Error {
            theme::pond_job_error
        } else if is_current {
            theme::pond_job
        } else {
            theme::pond_card
        };

        col = col.push(
            container(card_col)
                .padding([10, 10])
                .width(Fill)
                .style(style),
        );
    }

    col.into()
}

fn aligned_dot<'a>(color: Color, size: f32, top: f32) -> Element<'a, Message> {
    container(status_dot(color, size))
        .padding(Padding {
            top,
            ..Padding::ZERO
        })
        .into()
}

fn category_color(category: JobCategory, t: Tokens) -> Color {
    match category {
        JobCategory::Input => t.duck,
        JobCategory::Error => t.cloth_fail,
        JobCategory::Working => t.sky,
        JobCategory::Ready => t.cloth_ok,
    }
}

#[cfg(test)]
mod tests {
    use iced::advanced::layout::{Layout, Limits};
    use iced::advanced::renderer::Headless;
    use iced::advanced::widget::Tree;
    use iced::advanced::{Shell, clipboard};
    use iced::{Event, Pixels, Rectangle, Size, mouse};

    use super::*;

    #[test]
    fn projects_group_sessions_in_the_same_folder() {
        let sessions = [
            SessionState::new(1, "project-a".into()),
            SessionState::new(2, "project-b".into()),
            SessionState::new(3, "project-a".into()),
        ];
        let groups = project_groups(&sessions);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].iter().map(|s| s.tab).collect::<Vec<_>>(), [1, 3]);
    }

    #[test]
    fn clicking_the_title_or_description_selects_the_same_tab_as_open() {
        let renderer = futures::executor::block_on(iced::Renderer::new(
            fonts::UI,
            Pixels(13.5),
            Some("tiny-skia"),
        ))
        .expect("a headless software renderer");
        let mut session = SessionState::new(5, "project-a".into());
        session.title = "A ready job".into();
        session.starting = false;
        session.current_model = Some("mock/tiny".into());
        let sessions = [session];
        let mut panel = jobs_panel(0, &sessions, None, 0.0, Tokens::from_theme(&Theme::Light));
        let mut tree = Tree::new(panel.as_widget());
        let viewport = Rectangle::with_size(Size::new(320.0, 400.0));
        let node = panel.as_widget_mut().layout(
            &mut tree,
            &renderer,
            &Limits::new(Size::ZERO, viewport.size()),
        );
        let layout = Layout::new(&node);
        let card = layout.children().nth(2).expect("one job card");
        let content = card.children().next().expect("card content");
        let summary = content.children().next().expect("summary button");
        let summary = summary.children().next().expect("summary content");
        let title = summary.children().next().expect("title row");
        let title = title.children().nth(1).expect("title text");
        let description = summary.children().nth(2).expect("description");
        let actions = content.children().last().expect("actions");
        let open = actions.children().next().expect("open button");

        for target in [title, description, open] {
            let mut messages = Vec::new();
            for event in [mouse::Event::ButtonPressed, mouse::Event::ButtonReleased] {
                panel.as_widget_mut().update(
                    &mut tree,
                    &Event::Mouse(event(mouse::Button::Left)),
                    layout,
                    mouse::Cursor::Available(target.bounds().center()),
                    &renderer,
                    &mut clipboard::Null,
                    &mut Shell::new(&mut messages),
                    &viewport,
                );
            }
            assert!(matches!(messages.as_slice(), [Message::SelectTab(5)]));
        }
    }
}
