// SPDX-License-Identifier: MPL-2.0
//! Original outline icons on a shared 24-unit grid. Bundled so the directory
//! is usable offline and doesn't depend on a particular desktop icon theme.
use super::*;

// The fallback keeps new catalog categories usable until an icon is assigned.
fn path(topic: &str) -> Option<&'static str> {
    Some(match topic {
        "Apple" => "M4 17V6Q4 4 6 4H18Q20 4 20 6V17M2 18H22L21 20H3Z",
        "Books & History" => {
            "M3 4H8V21H3ZM3 8H8M8 2H13V21H8M8 17H13M14 6L18 5L22 20L18 21ZM17 17L21 16"
        }
        "Business & Markets" => "M3 3V21H22M6 15L11 10L14 13L21 5M16 5H21V10",
        "Cars & Motorcycles" => {
            "M4 10L6 5Q7 4 9 4H15Q17 4 18 5L20 10M5 10H19Q22 10 22 14V18H2V14Q2 10 5 10ZM4 18V20H6V18M18 18V20H20V18M5 14H7M17 14H19M2 9L4 10M22 9L20 10"
        }
        "Comics & Humor" => {
            "M22 12A10 10 0 1 1 2 12A10 10 0 1 1 22 12ZM8 9V10M16 9V10M7.5 14Q12 20 16.5 14"
        }
        "Design, Architecture & Home" => {
            "M3 21V3H14V21M14 9H21V21M1 21H23M7 7H7.5M10 7H10.5M7 11H7.5M10 11H10.5M7 21V16H10V21M17 13H18M17 17H18"
        }
        "DIY & Making" => {
            "M4 21L2 19L13 8L16 11L6 21ZM8 5Q13 0 17 4L21 8L18 11L12 5ZM18 11L20 13L23 10L21 8"
        }
        "Film, Music & Television" => {
            "M2 5H22V19H2ZM6 5V19M18 5V19M2 10H6M2 14H6M18 10H22M18 14H22M6 12H18"
        }
        "Food & Cooking" => "M3 3V8Q3 11 6.5 11Q10 11 10 8V3M6.5 3V21M19 21V3Q14 5 14 14H19",
        "Gaming" => {
            "M8 6H16Q20 6 21 12L22 17Q22 22 16 16H8Q2 22 2 17L3 12Q4 6 8 6ZM6 11H10M8 9V13M15 12H15.3M17.3 10H17.6"
        }
        "General News" => {
            "M5 21H19Q22 21 22 18V8H18M18 18V3H2V18Q2 21 5 21M18 18Q18 21 20 21M6 7H14M6 11H9V16H6ZM12 11H14M12 15H14"
        }
        "Linux & Open Source" => {
            "M4 3H20Q22 3 22 5V19Q22 21 20 21H4Q2 21 2 19V5Q2 3 4 3ZM6 8L10 12L6 16M13 16H18"
        }
        "Personal Finance" => {
            "M2 5H22V19H2ZM6 5Q6 9 2 9M18 5Q18 9 22 9M2 15Q6 15 6 19M18 19Q18 15 22 15M15 12A3 4 0 1 1 9 12A3 4 0 1 1 15 12Z"
        }
        "Photography" => {
            "M4 7H7L9 4H15L17 7H20Q22 7 22 9V18Q22 20 20 20H4Q2 20 2 18V9Q2 7 4 7ZM16 13A4 4 0 1 1 8 13A4 4 0 1 1 16 13ZM19 10H19.2"
        }
        "Programming & Software" => "M7 6L1.5 12L7 18M17 6L22.5 12L17 18M14 3L10 21",
        "Science" => {
            "M8 3H16M10 3V9L4 18Q2.5 21 6 21H18Q21.5 21 20 18L14 9V3M7 14Q9 13 12 14T17 14M11 17H11.2"
        }
        "Security" => "M12 2L21 6V11Q21 18 12 22Q3 18 3 11V6ZM8 12L11 15L16 9",
        "Sports" => {
            "M22 12A10 10 0 1 1 2 12A10 10 0 1 1 22 12ZM2 12H22M12 2V22M5 5Q12 12 5 19M19 5Q12 12 19 19"
        }
        "Style & Beauty" => "M2 8L7 3H10Q12 7 14 3H17L22 8L19 12L17 10V21H7V10L5 12Z",
        "Technology" => {
            "M4 3H20Q22 3 22 5V15Q22 17 20 17H4Q2 17 2 15V5Q2 3 4 3ZM12 17V21M8 21H16M2 13H22"
        }
        "Travel" => {
            "M2 14L9 12L17 4Q20 1 22 2Q23 4 20 7L12 15L10 22L8 22V16L2 16ZM13 8L4 5L2 7L9 12M16 11L19 20L17 22L12 15"
        }
        _ => return None,
    })
}

fn handle(topic: &str) -> w::icon::Handle {
    let line = path(topic).unwrap_or("M3 5H21M3 12H21M3 19H21");
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24"><path d="{line}" fill="none" stroke="black" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
    );
    w::icon::from_svg_bytes(svg.into_bytes())
}

fn icon(topic: &str) -> w::icon::Icon {
    use std::{collections::HashMap, sync::LazyLock};
    static ICONS: LazyLock<HashMap<&'static str, w::icon::Handle>> = LazyLock::new(|| {
        ENTRIES
            .chunk_by(|a, b| a.category == b.category)
            .map(|group| {
                let name = group[0].category;
                (name, handle(name))
            })
            .collect()
    });
    w::icon(ICONS[topic].clone())
        .size(23)
        .class(cosmic::theme::Svg::custom(|t| {
            cosmic::iced::widget::svg::Style {
                color: Some(t.cosmic().accent_text_color().into()),
            }
        }))
}

pub(super) fn browse(chosen: &[bool]) -> Element<'static, Msg> {
    let mut list = w::Column::new().width(Fill);
    let mut start = 0;
    for group in ENTRIES.chunk_by(|a, b| a.category == b.category) {
        let name = group[0].category;
        let end = start + group.len();
        let picked = chosen[start..end].iter().filter(|&&v| v).count();
        if start > 0 {
            list = list.push(w::container(w::divider::horizontal::light()).padding([0, 12, 0, 49]));
        }
        let row = w::Row::new()
            .align_y(Alignment::Center)
            .spacing(12)
            .push(icon(name))
            .push(text::body(name).size(16).width(Fill))
            .push_maybe((picked > 0).then(|| w::icon::from_name("object-select-symbolic").size(16)))
            .push(text::body(group.len().to_string()))
            .push(w::icon::from_name("go-next-symbolic").size(15));
        list = list.push(
            button::custom(row)
                .class(cosmic::theme::Button::ListItem([8.; 4]))
                .name(name)
                .description(format!("{} feeds, {picked} selected", group.len()))
                .padding([10, 14])
                .width(Fill)
                .on_press(Msg::Topic(Some(name))),
        );
        start = end;
    }
    w::Column::new()
        .width(Fill)
        .spacing(8)
        .push(text::heading("Browse by topic"))
        .push(
            w::container(list)
                .class(cosmic::theme::Container::Card)
                .padding(3),
        )
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_topic_has_a_distinct_icon() {
        let mut icons = std::collections::HashSet::new();
        for topic in ENTRIES.chunk_by(|a, b| a.category == b.category) {
            let name = topic[0].category;
            assert!(icons.insert(path(name).unwrap_or_else(|| panic!("missing icon for {name}"))));
        }
        assert_eq!(icons.len(), 21);
    }
}
