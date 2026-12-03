//! Welcome / Recent Folders screen with the illustrative Welcome Pond.

use iced::widget::{
    button, center, column, container, image, row, scrollable, space, stack, text, text_input,
};
use iced::{Alignment, Element, Fill, Length, Padding, Theme};

use crate::RecentFolder;
use crate::assets::{self, fonts};
use crate::domain::{project_name, shorten_home};
use crate::icons;
use crate::messages::Message;
use crate::theme::{self, NoticeTone, ThemePreference, Tokens};
use crate::widgets::canvas::welcome_pond;

pub const MANUAL_PATH_ID: &str = "quack-welcome-manual-path";

pub fn view<'a>(
    recent: &'a [RecentFolder],
    manual_path: &'a str,
    opening: bool,
    open_error: Option<&'a str>,
    theme_pref: ThemePreference,
    pond_phase: f32,
    theme: &Theme,
) -> Element<'a, Message> {
    let t = Tokens::from_theme(theme);

    let top_bar = row![
        space::horizontal(),
        button(
            row![
                if t.is_dark {
                    icons::moon(14.0, Some(t.duck))
                } else {
                    icons::sun(14.0, Some(t.duck_ink))
                },
                text(format!("Theme: {}", theme_pref.label()))
                    .font(fonts::UI_MEDIUM)
                    .size(13.5),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .padding([6, 12])
        .style(theme::btn_default)
        .on_press(Message::CycleTheme),
    ]
    .padding([16, 20]);

    let hero = column![
        welcome_mark(t, pond_phase, 248.0, 104.0),
        text("A terminal coding agent,\nin a window.")
            .font(fonts::PROSE_SEMIBOLD)
            .size(30)
            .line_height(1.18)
            .color(t.ink)
            .center(),
        text(
            "Open a folder to start a session. The engine runs locally; quack only talks to providers you configured."
        )
        .font(fonts::PROSE)
        .size(16.5)
        .line_height(1.55)
        .color(t.ink_2)
        .width(Length::Fixed(480.0))
        .center(),
        row![
            button(
                row![
                    icons::folder_plus(15.0, Some(t.duck_deep_ink)),
                    text(if opening { "Opening…" } else { "Open Folder…" })
                        .font(fonts::UI_SEMIBOLD)
                        .size(15),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .padding([9, 18])
            .style(theme::btn_primary)
            .on_press_maybe((!opening).then_some(Message::PickFolder)),
        ]
        .align_y(Alignment::Center),
        row![
            text_input("…or enter a workspace path", manual_path)
                .id(MANUAL_PATH_ID)
                .font(fonts::MONO)
                .size(14.5)
                .padding([8, 12])
                .width(Length::Fixed(330.0))
                .style(theme::field_input)
                .on_input(Message::ManualPathChanged)
                .on_submit(Message::OpenManualPath),
            button(text("Open").font(fonts::UI_SEMIBOLD).size(14.5))
                .padding([8, 14])
                .style(theme::btn_default)
                .on_press_maybe(
                    (!opening && !manual_path.trim().is_empty()).then_some(Message::OpenManualPath)
                ),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    ]
    .spacing(16)
    .align_x(Alignment::Center);

    let mut content = column![hero].spacing(24).align_x(Alignment::Center);

    if let Some(err) = open_error {
        content = content.push(
            container(text(err).font(fonts::UI).size(14.5).color(t.fail))
                .padding([10, 14])
                .max_width(520)
                .style(theme::notice_box(NoticeTone::Error)),
        );
    }

    if !recent.is_empty() {
        let mut list = column![].spacing(8).width(Length::Fixed(500.0));
        for folder in recent.iter().take(8) {
            let name = project_name(&folder.path);
            let short = shorten_home(&folder.path);
            let path = folder.path.clone();
            list = list.push(
                button(
                    row![
                        icons::folder(15.0, Some(t.sky_ink)),
                        column![
                            text(name)
                                .font(fonts::PROSE_SEMIBOLD)
                                .size(15.5)
                                .color(t.ink),
                            text(short).font(fonts::MONO).size(13.5).color(t.ink_3),
                        ]
                        .spacing(2)
                        .width(Fill),
                        icons::chevron_right(14.0, Some(t.ink_3)),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                )
                .width(Fill)
                .padding([10, 14])
                .style(theme::btn_default)
                .on_press_maybe((!opening).then_some(Message::OpenFolder {
                    cwd: path,
                    resume_latest: true,
                })),
            );
        }

        let recent_section = column![
            text("RECENT FOLDERS")
                .font(fonts::UI_SEMIBOLD)
                .size(12.5)
                .color(t.ink_3),
            list,
            text("Reopening a folder resumes its most recent session.")
                .font(fonts::PROSE_ITALIC)
                .size(14.5)
                .color(t.ink_3),
        ]
        .spacing(10)
        .align_x(Alignment::Center);

        content = content.push(recent_section);
    }

    let body = scrollable(center(container(content).padding([24, 24])).width(Fill))
        .height(Fill)
        .style(theme::scrollable_paper);

    container(column![top_bar, body])
        .width(Fill)
        .height(Fill)
        .style(theme::paper)
        .into()
}

pub(crate) fn welcome_mark(
    t: Tokens,
    phase: f32,
    width: f32,
    height: f32,
) -> Element<'static, Message> {
    container(stack![
        welcome_pond(t.is_dark, phase),
        center(
            image(assets::welcome_logo())
                .width(Length::Fixed(width * 0.75))
                .height(Length::Shrink)
        ),
    ])
    .width(Length::Fixed(width))
    .height(Length::Fixed(height))
    .into()
}

pub(crate) fn welcome_duck(t: Tokens, phase: f32) -> Element<'static, Message> {
    let bob = phase.sin() * 2.5;
    container(stack![
        welcome_pond(t.is_dark, phase),
        center(image(assets::duck_icon()).width(Length::Fixed(60.0))).padding(Padding {
            top: 3.0 + bob,
            bottom: 3.0 - bob,
            ..Padding::ZERO
        }),
    ])
    .width(Length::Fixed(158.0))
    .height(Length::Fixed(84.0))
    .into()
}
