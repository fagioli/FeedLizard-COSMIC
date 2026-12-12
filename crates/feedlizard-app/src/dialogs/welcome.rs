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

fn action(
    icon: &'static str,
    title: &'static str,
    subtitle: &'static str,
    msg: Msg,
) -> Element<'static, Msg> {
    let label = w::Column::new()
        .spacing(2)
        .width(Fill)
        .push(text::heading(title))
        .push(text::caption(subtitle));
    let row = w::Row::new()
        .align_y(Alignment::Center)
        .spacing(14)
        .push(w::icon::from_name(icon).size(22))
        .push(label)
        .push(w::icon::from_name("go-next-symbolic").size(16));
    button::custom(row)
        .name(title)
        .description(subtitle)
        .padding([14, 16])
        .width(Fill)
        .on_press(msg)
        .into()
}

pub fn welcome(size: Size) -> Element<'static, Msg> {
    let wide = size.width >= 830.0 && size.height >= 420.;
    let mut content = w::Column::new()
        .spacing(10)
        .padding(if wide { 32 } else { 20 })
        .width(Fill)
        .max_width(465.0);
    if !wide {
        content = content.push(
            w::image(ICON.clone())
                .width(74.0)
                .height(74.0)
                .border_radius(17.0),
        );
    }
    content = content
        .push(text::title1("FeedLizard"))
        .push(text::body("Follow your favorite sites in one quiet place."))
        .push(w::space::vertical().height(12.0))
        .push(action(
            "system-search-symbolic",
            "Discover Feeds",
            "Browse sites by topic",
            Msg::Discover,
        ))
        .push(action(
            "list-add-symbolic",
            "Add a Feed",
            "Enter a website or feed address",
            Msg::Add,
        ))
        .push(action(
            "folder-open-symbolic",
            "Import OPML",
            "Bring your subscriptions and folders",
            Msg::Import,
        ))
        .push(button::text("Restore from Nostr…").on_press(Msg::Nostr));
    let panel = w::container(w::scrollable(w::container(content).center_x(Fill))).center(Fill);
    if wide {
        // Match the frame to the square artwork. This keeps the subject and
        // the navigation separate even with a software renderer.
        let edge = (size.height - 64.).min((size.width - 88.) / 2.).min(510.);
        let room = w::image(ROOM.clone())
            .width(edge)
            .height(edge)
            .border_radius(28.)
            .content_fit(ContentFit::Contain);
        // Constrain the entire pair. A fill-width row would leave the
        // illustration against the left edge on ultrawide displays.
        let panel_width = (size.width - edge - 66.).min(465.);
        let pair = w::Row::new()
            .width(edge + 18. + panel_width)
            .align_y(Alignment::Center)
            .spacing(18)
            .push(room)
            .push(panel.width(panel_width));
        w::container(pair).padding([0, 24]).center(Fill).into()
    } else {
        panel.into()
    }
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
