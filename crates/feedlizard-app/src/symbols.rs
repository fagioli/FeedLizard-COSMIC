// SPDX-License-Identifier: MPL-2.0
//! The filled and outlined star must stay distinct on every icon theme.
//! Symbolic artwork inherits COSMIC's foreground, including high contrast.
use cosmic::widget::icon::{self, Handle};

pub fn symbol(name: &'static str) -> Handle {
    let bytes: &'static [u8] = match name {
        "starred-symbolic" => include_bytes!("../../../data/icons/star.svg"),
        "non-starred-symbolic" => include_bytes!("../../../data/icons/star-outline.svg"),
        "discover-symbolic" => include_bytes!("../../../data/icons/compass.svg"),
        "view-list-symbolic" => include_bytes!("../../../data/icons/library.svg"),
        "external-link-symbolic" => include_bytes!("../../../data/icons/external.svg"),
        _ => return icon::from_name(name).handle(),
    };
    icon::from_svg_bytes(bytes).symbolic(true)
}
