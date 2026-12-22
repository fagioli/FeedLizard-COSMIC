// SPDX-License-Identifier: MPL-2.0
//! The filled and outlined star must stay distinct on every icon theme.
//! Symbolic artwork inherits COSMIC's foreground, including high contrast.
use cosmic::widget::icon::{self, Handle};

pub fn symbol(name: &'static str) -> Handle {
    let bytes: &'static [u8] = match name {
        "finished-symbolic" => include_bytes!("../../../data/icons/finished.svg"),
        "starred-symbolic" => include_bytes!("../../../data/icons/star.svg"),
        "non-starred-symbolic" => include_bytes!("../../../data/icons/star-outline.svg"),
        "filters-symbolic" => include_bytes!("../../../data/icons/filters.svg"),
        "magazine-symbolic" => include_bytes!("../../../data/icons/magazine.svg"),
        "rows-symbolic" => include_bytes!("../../../data/icons/rows.svg"),
        "smart-symbolic" => include_bytes!("../../../data/icons/smart.svg"),
        "today-symbolic" => include_bytes!("../../../data/icons/today.svg"),
        "later-symbolic" => include_bytes!("../../../data/icons/later.svg"),
        "saved-symbolic" => include_bytes!("../../../data/icons/saved.svg"),
        "continue-symbolic" => include_bytes!("../../../data/icons/continue.svg"),
        "discover-symbolic" => include_bytes!("../../../data/icons/compass.svg"),
        "view-list-symbolic" => include_bytes!("../../../data/icons/library.svg"),
        "external-link-symbolic" => include_bytes!("../../../data/icons/external.svg"),
        _ => return icon::from_name(name).handle(),
    };
    icon::from_svg_bytes(bytes).symbolic(true)
}
