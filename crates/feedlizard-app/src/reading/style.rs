// SPDX-License-Identifier: MPL-2.0
use super::*;
use cosmic::iced::Color;

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Density {
    Compact,
    #[default]
    Regular,
    Relaxed,
}

impl Density {
    pub const ALL: [Self; 3] = [Self::Compact, Self::Regular, Self::Relaxed];

    fn parse(value: &str) -> Self {
        match value {
            "compact" => Self::Compact,
            "relaxed" => Self::Relaxed,
            _ => Self::Regular,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Compact => "compact",
            Self::Regular => "regular",
            Self::Relaxed => "relaxed",
        }
    }
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageTurn {
    #[default]
    Lightweight,
    Realistic,
    Instant,
}

impl PageTurn {
    pub const ALL: [Self; 3] = [Self::Lightweight, Self::Realistic, Self::Instant];

    pub(super) fn effective(self, reduced_motion: bool) -> Self {
        if reduced_motion { Self::Instant } else { self }
    }
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReaderStyle {
    pub serif: bool,
    pub sepia: bool,
    pub spacing: Density,
    pub margins: Density,
    pub turn: PageTurn,
}

// Some font databases map the generic Serif to a missing family. Choose
// from the renderer’s own inventory so measurement and drawing agree.
pub(crate) fn serif_font() -> Font {
    static FACE: std::sync::OnceLock<Font> = std::sync::OnceLock::new();
    *FACE.get_or_init(|| {
        let system = cosmic::iced::advanced::graphics::text::font_system()
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for family in [
            "Source Serif 4",
            "Noto Serif",
            "Liberation Serif",
            "DejaVu Serif",
            "Nimbus Roman",
            "Times New Roman",
        ] {
            if system
                .db()
                .faces()
                .any(|face| face.families.iter().any(|(name, _)| name == family))
            {
                return Font::with_name(family);
            }
        }
        Font {
            family: cosmic::iced::font::Family::Serif,
            ..Font::DEFAULT
        }
    })
}

impl ReaderStyle {
    pub fn parse(value: &str) -> Self {
        let mut fields = value.split_whitespace();
        Self {
            serif: fields.next() == Some("serif"),
            sepia: fields.next() == Some("sepia"),
            spacing: Density::parse(fields.next().unwrap_or_default()),
            margins: Density::parse(fields.next().unwrap_or_default()),
            turn: match fields.next() {
                Some("realistic") => PageTurn::Realistic,
                Some("instant") => PageTurn::Instant,
                _ => PageTurn::Lightweight,
            },
        }
    }

    pub fn encode(self) -> String {
        format!(
            "{} {} {} {}{}",
            if self.serif { "serif" } else { "sans" },
            if self.sepia { "sepia" } else { "system" },
            self.spacing.name(),
            self.margins.name(),
            // Leave existing profiles byte-for-byte unchanged at the default.
            match self.turn {
                PageTurn::Lightweight => "",
                PageTurn::Realistic => " realistic",
                PageTurn::Instant => " instant",
            }
        )
    }

    pub(super) fn margin(self, width: f32) -> u16 {
        let standard = match width {
            w if w < 440. => 16,
            w if w < 660. => 26,
            _ => 38,
        };
        match self.margins {
            Density::Compact => standard * 2 / 3,
            Density::Regular => standard,
            Density::Relaxed => standard * 3 / 2,
        }
    }

    pub(super) fn max_width(self) -> f32 {
        match self.margins {
            Density::Compact => 810.,
            Density::Regular => 720.,
            Density::Relaxed => 595.,
        }
    }

    pub(super) fn paper(self) -> theme::Container<'static> {
        if !self.sepia {
            return theme::Container::Primary;
        }
        theme::Container::custom(|_| cosmic::iced::widget::container::Style {
            background: Some(Color::from_rgb8(248, 240, 221).into()),
            text_color: Some(Color::from_rgb8(55, 41, 29)),
            icon_color: Some(Color::from_rgb8(55, 41, 29)),
            border: cosmic::iced::Border::default().rounded(10),
            ..Default::default()
        })
    }

    pub(super) fn link(self) -> Color {
        if self.sepia {
            Color::from_rgb8(139, 64, 26)
        } else {
            theme::active().cosmic().accent_text_color().into()
        }
    }

    pub(super) fn page_theme(self) -> Option<cosmic::Theme> {
        self.sepia.then(cosmic::Theme::light)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn defaults_match_existing_libraries_and_invalid_values_are_safe() {
        let regular = ReaderStyle::default();
        assert_eq!(ReaderStyle::parse(""), regular);
        assert_eq!(ReaderStyle::parse("broken ??? wrong invalid"), regular);
        let wide = ReaderStyle::parse("serif sepia relaxed relaxed");
        assert_eq!(ReaderStyle::parse(&wide.encode()), wide);
        assert_eq!(wide.turn, PageTurn::Lightweight);
        for turn in PageTurn::ALL {
            let style = ReaderStyle { turn, ..wide };
            assert_eq!(ReaderStyle::parse(&style.encode()), style);
            assert_eq!(turn.effective(true), PageTurn::Instant);
            assert_eq!(turn.effective(false), turn);
        }
        assert!(wide.margin(340.) > regular.margin(340.));
        assert!(wide.max_width() < regular.max_width());
    }
}
