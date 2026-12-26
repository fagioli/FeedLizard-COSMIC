// SPDX-License-Identifier: MPL-2.0
use super::{Action, Applet, Handle, Message, Notice, Status};
use cosmic::iced::{
    self, Alignment, Border, Color,
    Length::{Fill, Shrink},
    Rectangle,
    advanced::text::{Ellipsize, EllipsizeHeightLimit, Shaping},
    widget::container::Style,
    window::Id,
};
use cosmic::surface::action::{app_popup, destroy_popup};
use cosmic::widget::{self, Column, Row, button, icon, text};
use cosmic::{Element, Theme, theme};
use feedlizard_integration::IntegrationState;

pub fn logo() -> Handle {
    // Decode once. Keep enough detail for a large panel at double scale.
    let image = image::load_from_memory(include_bytes!(
        "../../../data/io.github.feedlizard.FeedLizard.png"
    ))
    .expect("bundled FeedLizard icon")
    .thumbnail(144, 144)
    .into_rgba8();
    Handle::from_rgba(image.width(), image.height(), image.into_raw())
}

fn count(n: i64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

// Bound the row width for large collections. Accessible names retain the total.
fn row_count(n: i64) -> String {
    match n {
        1_000_000_000_000.. => "999B+".into(),
        1_000_000_000.. => format!("{}B+", n / 1_000_000_000),
        10_000_000.. => format!("{}M+", n / 1_000_000),
        _ => count(n),
    }
}

fn badge(n: i64) -> Option<String> {
    match n {
        1..=99 => Some(n.to_string()),
        100.. => Some("99+".into()),
        _ => None,
    }
}

impl Status {
    pub(super) fn panel_badge(&self) -> Option<String> {
        match self {
            Self::Live(_, state) => badge(state.total_unread),
            Self::Offline | Self::Unavailable => None,
        }
    }
}

fn description(n: i64) -> String {
    match n {
        0 => "All caught up".into(),
        1 => "1 unread article".into(),
        _ => format!("{} unread articles", count(n)),
    }
}

fn pill(theme: &Theme) -> Style {
    let accent = &theme.cosmic().accent_button;
    Style {
        background: Some(Color::from(accent.base).into()),
        text_color: Some(accent.on.into()),
        border: Border::default().rounded(30),
        ..Style::default()
    }
}

fn inbox_style() -> theme::Button {
    fn style(theme: &Theme, alpha: f32, focus: bool) -> button::Style {
        let c = theme.cosmic();
        let accent = Color::from(c.accent.base);
        button::Style {
            background: Some(Color { a: alpha, ..accent }.into()),
            border_radius: c.corner_radii.radius_m.into(),
            outline_width: if focus { 2. } else { 0. },
            outline_color: accent,
            icon_color: Some(c.accent_text_color().into()),
            ..button::Style::new()
        }
    }
    theme::Button::Custom {
        active: Box::new(|focus, t| style(t, 0.11, focus)),
        hovered: Box::new(|focus, t| style(t, 0.18, focus)),
        pressed: Box::new(|focus, t| style(t, 0.26, focus)),
        disabled: Box::new(|t| style(t, 0.07, false)),
    }
}

impl Applet {
    fn mark(&self, size: u16) -> Element<'static, Message> {
        widget::image(self.logo.clone())
            .width(size)
            .height(size)
            .into()
    }

    pub(super) fn panel(&self) -> Element<'_, Message> {
        let ctx = &self.core.applet;
        let horizontal = ctx.is_horizontal();
        let size = ctx.suggested_size(false).0;
        let (major, minor) = ctx.suggested_padding(false);
        let label = match &self.status {
            Status::Live(_, state) => {
                format!("FeedLizard · {}", description(state.total_unread))
            }
            Status::Offline => "Open FeedLizard".into(),
            Status::Unavailable => "FeedLizard · Counts unavailable".into(),
        };
        let indicator = self.status.panel_badge().map(|value| {
            let compact = !horizontal && size <= 24;
            widget::container(text::caption_heading(value).size(if compact { 10. } else { 12. }))
                .padding([0, if compact { 3 } else { 5 }])
                .center_y(18)
                .class(theme::Container::custom(pill))
        });
        let mut padding = major;
        let content: Element<'_, Message> = if horizontal {
            Row::new()
                .spacing(5)
                .align_y(Alignment::Center)
                .push(self.mark(size))
                .push_maybe(indicator)
                .into()
        } else {
            if indicator.is_some() {
                padding = minor;
            }
            Column::new()
                .spacing(2)
                .align_x(Alignment::Center)
                .push(self.mark(size))
                .push_maybe(indicator)
                .into()
        };
        let popup = self.popup;
        let toggle = button::custom(content)
            .name(label)
            .class(theme::Button::AppletIcon)
            .padding(if horizontal {
                [minor, padding]
            } else {
                [padding, minor]
            })
            .on_press_with_rectangle(move |offset, bounds| {
                if let Some(id) = popup {
                    return Message::Surface(destroy_popup(id));
                }
                Message::Surface(app_popup::<Applet>(
                    |_| Default::default(),
                    move |app: &mut Applet| {
                        let id = Id::unique();
                        app.popup = Some(id);
                        app.activation = None;
                        app.notice = None;
                        let mut settings = app.core.applet.get_popup_settings(
                            app.core.main_window_id().unwrap_or(Id::RESERVED),
                            id,
                            None,
                            None,
                            None,
                        );
                        settings.positioner.anchor_rect = Rectangle {
                            x: (bounds.x - offset.x).round() as i32,
                            y: (bounds.y - offset.y).round() as i32,
                            width: bounds.width.round() as i32,
                            height: bounds.height.round() as i32,
                        };
                        settings
                    },
                    Some(Box::new(|app: &Applet| {
                        Element::from(app.core.applet.popup_container(app.menu()))
                            .map(cosmic::Action::App)
                    })),
                ))
            });
        // libcosmic b713738's Wayland tooltip passes its own state to
        // Button::a11y_nodes, which panics when the panel is inspected.
        // The button itself exposes the complete label and unread count.
        ctx.autosize_window(toggle).into()
    }

    fn action(&self, action: Action) -> Option<Message> {
        self.pending
            .is_none()
            .then(|| Message::Invoke(action, self.status.owner().map(str::to_owned)))
    }

    fn menu(&self) -> Element<'_, Message> {
        let mut header = Row::new()
            .height(32)
            .spacing(10)
            .align_y(Alignment::Center)
            .push(self.mark(30))
            .push(text::heading("FeedLizard").size(16).width(Fill));
        let running = self.status.owner().is_some();
        if matches!(&self.status,Status::Live(_,s) if s.refreshing) {
            header = header
                .push(text::caption_heading("Refreshing…").class(theme::Text::Accent))
                .push(widget::indeterminate_circular().size(15.));
        } else if running && self.notice == Some(Notice::RefreshRequested) {
            header = header
                .push(text::caption_heading("Refresh requested").class(theme::Text::Accent))
                .push(icon::from_name("object-select-symbolic").size(16));
        } else if running {
            header = header.push(
                button::icon(icon::from_name("view-refresh-symbolic").size(16))
                    .name("Refresh feeds")
                    .tooltip("Refresh feeds")
                    .on_press_maybe(self.action(Action::Refresh)),
            );
        }
        let mut body = Column::new()
            .width(Fill)
            .padding(12)
            .spacing(10)
            .push(widget::container(header).padding([2, 4]));
        match &self.status {
            Status::Live(_, state) => {
                body = body.push(self.inbox(state));
                if !state.headlines.is_empty() {
                    let mut latest = Column::new()
                        .spacing(6)
                        .push(text::caption_heading("Latest unread").class(theme::Text::Accent));
                    for title in &state.headlines {
                        latest = latest.push(text::caption(title.as_str()));
                    }
                    body = body.push(widget::scrollable(latest).height(110));
                }
                if state.supports_later {
                    body = body.push(
                        button::text("Read Later")
                            .leading_icon(
                                icon::from_svg_bytes(
                                    include_bytes!("../../../data/icons/later.svg").as_slice(),
                                )
                                .symbolic(true),
                            )
                            .on_press_maybe(self.action(Action::Later)),
                    );
                }
            }
            status => {
                let help = if *status == Status::Offline {
                    "Open the reader to see live unread counts."
                } else {
                    "Unread counts are unavailable. Reconnecting…"
                };
                body = body.push(widget::container(text::body(help)).padding([2, 4]));
            }
        }
        if let Some(Notice::Error(message)) = self.notice {
            body = body.push(
                widget::container(text::caption_heading(message).class(theme::Text::Accent))
                    .padding([0, 4]),
            );
        }
        let open = if running {
            Action::Open
        } else {
            Action::Launch
        };
        let title = if self.pending == Some(open) {
            "Opening…"
        } else {
            "Open FeedLizard"
        };
        let launch = button::custom(
            Row::new()
                .align_y(Alignment::Center)
                .spacing(8)
                .push(text::heading(title).width(Fill))
                .push(
                    icon::from_svg_bytes(
                        include_bytes!("../../../data/icons/external.svg").as_slice(),
                    )
                    .symbolic(true)
                    .icon()
                    .size(16),
                ),
        )
        .class(if running {
            theme::Button::Text
        } else {
            theme::Button::Suggested
        })
        .name(title)
        .padding([8, 12])
        .width(Fill)
        .on_press_maybe(self.action(open));
        if running {
            body = body.push(widget::divider::horizontal::default());
        }
        body.push(launch).into()
    }

    fn inbox<'a>(&self, state: &'a IntegrationState) -> Element<'a, Message> {
        let n = state.total_unread;
        let mut row = Row::new().spacing(10).align_y(Alignment::Center);
        if n == 0 {
            row = row
                .push(icon::from_name("object-select-symbolic").size(20))
                .push(text::heading("All caught up").width(Fill));
        } else {
            row = row
                .push(
                    text::title3(row_count(n))
                        .size(if n > 999_999 { 18. } else { 24. })
                        .class(theme::Text::Accent),
                )
                .push(
                    text::heading(if n == 1 {
                        "unread article"
                    } else {
                        "unread articles"
                    })
                    .width(Fill),
                );
        }
        let summary = button::custom(
            widget::container(row.push(icon::from_name("go-next-symbolic").size(16))).center_y(36),
        )
        .name(format!("Open Unread · {}", description(n)))
        .class(inbox_style())
        .width(Fill)
        .padding([10, 14])
        .on_press_maybe(self.action(Action::Unread));
        let mut rows = Column::new().width(Fill).push(summary);
        if !state.folders.is_empty() {
            rows = rows.push(widget::container(text::caption_heading("Folders")).padding(
                iced::Padding {
                    top: 14.,
                    bottom: 4.,
                    left: 10.,
                    right: 10.,
                },
            ));
        }
        for folder in &state.folders {
            let name = folder.name.split_whitespace().collect::<Vec<_>>().join(" ");
            let row = Row::new()
                .align_y(Alignment::Center)
                .spacing(12)
                .push(icon::from_name("folder-symbolic").size(16))
                .push(
                    text::body(name.clone())
                        .width(Fill)
                        .shaping(Shaping::Advanced)
                        .ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(1))),
                )
                .push(
                    text::heading(row_count(folder.unread))
                        .width(Shrink)
                        .class(theme::Text::Accent),
                );
            rows = rows.push(
                button::custom(row)
                    .id(widget::Id::new(format!("folder-{}", folder.id)))
                    .name(format!("{name} · {}", description(folder.unread)))
                    .padding([8, 10])
                    .width(Fill)
                    .class(theme::Button::ListItem([8.; 4]))
                    .on_press_maybe(self.action(Action::Folder(folder.id))),
            );
        }
        rows.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_accessibility_exposes_the_button_with_and_without_a_badge() {
        use cosmic::{Application, app::Core};
        use iced::advanced::{Layout, layout::Limits, mouse::Cursor, widget::Tree};

        let (mut applet, _startup) = Applet::init(Core::default(), ());
        let renderer = cosmic::Renderer::new(iced::Font::default(), iced::Pixels(14.));
        for (status, expected) in [
            (Status::Offline, "Open FeedLizard"),
            (
                Status::Live(
                    ":1.7".into(),
                    IntegrationState {
                        headlines: vec![],
                        refreshing: false,
                        supports_later: true,
                        protocol_version: 1,
                        total_unread: 124,
                        folders: vec![],
                    },
                ),
                "FeedLizard · 124 unread articles",
            ),
        ] {
            applet.status = status;
            let mut panel = applet.panel();
            let mut tree = Tree::new(panel.as_widget());
            let node = panel
                .as_widget_mut()
                .layout(&mut tree, &renderer, &Limits::NONE);
            let mut nodes =
                panel
                    .as_widget()
                    .a11y_nodes(Layout::new(&node), &tree, Cursor::Unavailable);
            assert_eq!(nodes.root_mut()[0].node_mut().label(), Some(expected));

            let mut menu = applet.menu();
            let mut tree = Tree::new(menu.as_widget());
            let limits = Limits::new(iced::Size::ZERO, iced::Size::new(360., 640.));
            let node = menu.as_widget_mut().layout(&mut tree, &renderer, &limits);
            let nodes = menu
                .as_widget()
                .a11y_nodes(Layout::new(&node), &tree, Cursor::Unavailable);
            assert!(!nodes.root().is_empty());
        }
    }

    #[test]
    fn compact_counts_keep_exact_accessible_descriptions() {
        assert_eq!(badge(0), None);
        assert_eq!(description(0), "All caught up");
        assert_eq!(badge(1).as_deref(), Some("1"));
        assert_eq!(description(1), "1 unread article");
        assert_eq!(badge(99).as_deref(), Some("99"));
        assert_eq!(badge(100).as_deref(), Some("99+"));
        assert_eq!(description(12004), "12,004 unread articles");
        assert_eq!(count(i64::MAX), "9,223,372,036,854,775,807");
        assert_eq!(row_count(1_234_567), "1,234,567");
        assert_eq!(row_count(25_000_123), "25M+");
        assert_eq!(row_count(i64::MAX), "999B+");
    }
}
