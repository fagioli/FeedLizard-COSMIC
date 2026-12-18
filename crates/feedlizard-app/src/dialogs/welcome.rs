use super::*;
use cosmic::iced::{ContentFit, Size};
use std::sync::LazyLock;

// Reuse an image ID across frames and across the two welcome surfaces.
static ROOM: LazyLock<w::image::Handle> = LazyLock::new(|| {
    w::image::Handle::from_bytes(&include_bytes!("../../../../data/reading-room.jpg")[..])
});
static ICON: LazyLock<w::image::Handle> = LazyLock::new(|| {
    w::image::Handle::from_bytes(
        &include_bytes!("../../../../data/io.github.feedlizard.FeedLizard.png")[..],
    )
});

// Keep COSMIC's focus rings, contrast and pressed states. The larger corner
// radius on a normal single-line button is too round for two lines of text.
pub(super) fn action_style(primary: bool) -> cosmic::theme::Button {
    use cosmic::theme::Button;
    use w::button::Catalog;
    let class = move || {
        if primary {
            Button::Suggested
        } else {
            Button::Standard
        }
    };
    let shape = |theme: &cosmic::Theme, style: button::Style| button::Style {
        border_radius: theme.cosmic().corner_radii.radius_m.into(),
        ..style
    };
    Button::Custom {
        active: Box::new(move |f, t| shape(t, t.active(f, false, &class()))),
        hovered: Box::new(move |f, t| shape(t, t.hovered(f, false, &class()))),
        pressed: Box::new(move |f, t| shape(t, t.pressed(f, false, &class()))),
        disabled: Box::new(move |t| shape(t, t.disabled(&class()))),
    }
}

fn action(
    icon: &'static str,
    title: &'static str,
    subtitle: impl Into<String>,
    msg: Msg,
    brief: bool,
) -> Element<'static, Msg> {
    let primary = matches!(msg, Msg::Discover);
    let subtitle = subtitle.into();
    let mut label = w::Column::new()
        .width(Fill)
        .push(text::heading(title).size(16));
    if !brief {
        label = label.push(text::caption(subtitle.clone()).size(13));
    }
    let row = w::Row::new()
        .align_y(Alignment::Center)
        .spacing(14)
        .push(w::icon(crate::symbols::symbol(icon)).size(22))
        .push(label)
        .push(w::icon::from_name("go-next-symbolic").size(16));
    button::custom(row)
        .class(action_style(primary))
        .name(title)
        .description(subtitle)
        .padding([if brief { 8 } else { 11 }, 16])
        .width(Fill)
        .on_press(msg)
        .into()
}

#[derive(Debug)]
struct WelcomeLayout {
    art: f32,
    brief: bool,
    spacing: u16,
}

impl WelcomeLayout {
    fn new(size: Size) -> Self {
        // COSMIC commonly gives a floating window two thirds of the work area.
        // Reserve the controls' width first and scale only the artwork.
        let art = if size.width >= 660. && size.height >= 310. {
            (size.width - 420.)
                .min((size.width - 88.) * 0.48)
                .min(size.height - 52.)
                .min(454.)
        } else {
            0.
        };
        Self {
            art,
            brief: size.height < 366. || size.width < 360.,
            spacing: if size.height < 366. {
                6
            } else if size.height < 465. {
                10
            } else {
                14
            },
        }
    }
}

pub fn welcome(size: Size) -> Element<'static, Msg> {
    let layout = WelcomeLayout::new(size);
    let brief = layout.brief;
    let heading = if brief {
        text::title3("FeedLizard")
    } else {
        text::title1("FeedLizard")
    };
    let mut title = w::Row::new().align_y(Alignment::Center).spacing(12);
    if layout.art == 0. && size.height >= 320. {
        title = title.push(w::image(ICON.clone()).width(46).height(46));
    }
    title = title.push(heading);
    let mut content = w::Column::new()
        .spacing(layout.spacing)
        .padding(6)
        .width(Fill)
        .max_width(432.)
        .push(title);
    if !brief {
        content = content.push(text::body("Follow your favorite sites and read offline."));
    }
    let topics = ENTRIES.chunk_by(|a, b| a.category == b.category).count();
    content = content
        .push(action(
            "discover-symbolic",
            "Discover Feeds",
            format!("Browse {} feeds across {topics} topics", ENTRIES.len()),
            Msg::Discover,
            brief,
        ))
        .push(action(
            "list-add-symbolic",
            "Add a Feed",
            "Enter a website or feed address",
            Msg::Add,
            brief,
        ))
        .push(action(
            "folder-open-symbolic",
            "Import OPML",
            "Bring your subscriptions and folders",
            Msg::Import,
            brief,
        ))
        .push(
            w::container(
                button::text("Restore from Nostr…")
                    .leading_icon(w::icon::from_name("changes-prevent-symbolic"))
                    .on_press(Msg::Nostr),
            )
            .center_x(Fill),
        );
    let panel = w::container(w::scrollable(w::container(content).center_x(Fill))).center(Fill);
    if layout.art == 0. {
        return w::container(panel).padding([0, 12]).center(Fill).into();
    }
    let room = w::image(ROOM.clone())
        .width(layout.art)
        .height(layout.art)
        .border_radius(22.)
        .content_fit(ContentFit::Contain);
    let panel_width = (size.width - layout.art - 88.).min(432.);
    let pair = w::Row::new()
        .width(layout.art + 32. + panel_width)
        .align_y(Alignment::Center)
        .spacing(32)
        .push(room)
        .push(panel.width(panel_width));
    w::container(pair).center(Fill).into()
}

pub fn reader_welcome() -> Element<'static, Msg> {
    let key = |key: &'static str| {
        w::container(text::caption_heading(key))
            .class(cosmic::theme::Container::Card)
            .padding([4, 8])
    };
    let hints = w::Row::new()
        .spacing(6)
        .align_y(Alignment::Center)
        .push(key("J"))
        .push(key("K"))
        .push(text::caption("Browse"))
        .push(w::space::horizontal().width(4.0))
        .push(key("Enter"))
        .push(text::caption("Read"));
    let body = w::Column::new()
        .align_x(Alignment::Center)
        .spacing(14)
        .push(
            w::image(ROOM.clone())
                .width(160.0)
                .height(160.0)
                .border_radius(26.0),
        )
        .push(text::title4("Choose an article"))
        .push(hints);
    w::container(body).center(Fill).padding(12).into()
}

pub fn empty(scope: &OwnedScope, searching: bool, has_articles: bool) -> Element<'static, Msg> {
    let (icon, title, hint, action) = if searching {
        (
            "system-search-symbolic",
            "No matches",
            "Try a different word or a shorter phrase.",
            None,
        )
    } else {
        match scope {
            OwnedScope::Filtered(_) => (
                "filters-symbolic",
                "No matching articles",
                "Try fewer keywords, a wider date range or another source.",
                None,
            ),
            OwnedScope::Today => (
                "today-symbolic",
                "A quiet day so far",
                "New articles dated today will appear here.",
                Some(("Refresh Feeds", Msg::Refresh)),
            ),
            OwnedScope::Later => (
                "later-symbolic",
                "Save a story for later",
                "Press L or choose the bookmark to keep an article here, even after you’ve read it.",
                Some(("Browse Library", Msg::Library)),
            ),
            OwnedScope::Continue => (
                "continue-symbolic",
                "Nothing in progress",
                "Scroll partway through a story or turn a page. You’ll find it here when you come back.",
                Some(("Browse Library", Msg::Library)),
            ),
            OwnedScope::Starred => (
                "non-starred-symbolic",
                "No starred articles",
                "Press S while reading to keep an article here.",
                None,
            ),
            OwnedScope::Folder(_) => (
                "folder-symbolic",
                "No articles here",
                "Choose this folder in Manage Feed, then refresh.",
                Some(("Refresh Feeds", Msg::Refresh)),
            ),
            OwnedScope::Unread if has_articles => (
                "object-select-symbolic",
                "All caught up",
                "You’ve read everything in your inbox.",
                Some(("Browse Library", Msg::Library)),
            ),
            _ => (
                "view-refresh-symbolic",
                "No articles yet",
                "Check your subscriptions for new stories.",
                Some(("Refresh Feeds", Msg::Refresh)),
            ),
        }
    };
    let mut body = w::Column::new()
        .align_x(Alignment::Center)
        .spacing(10)
        .max_width(285.0)
        .push(crate::symbols::symbol(icon).icon().size(38))
        .push(text::title4(title).center())
        .push(text::body(hint).center());
    if let Some((label, action)) = action {
        body = body.push(button::standard(label).on_press(action));
    }
    w::container(body).center(Fill).padding(16).into()
}

#[test]
fn welcome_reserves_room_for_actions_before_illustration() {
    let floating = WelcomeLayout::new(Size::new(852., 418.));
    assert!(floating.art > 300. && !floating.brief);
    for w in [360., 640., 660., 720., 852., 1280.] {
        for h in [280., 310., 360., 418., 720.] {
            let layout = WelcomeLayout::new(Size::new(w, h));
            if layout.art > 0. {
                assert!(w - layout.art - 88. >= 332.);
                assert!(layout.art <= h - 52.);
            } else {
                assert!(h < 310. || w < 660.);
            }
            assert_eq!(layout.brief, h < 366.);
        }
    }
}
