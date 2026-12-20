// SPDX-License-Identifier: MPL-2.0
//! Magnify the already decoded article image. Keep the underlying reader
//! mounted so closing the viewer never recreates its scroll position.
use super::*;
use cosmic::iced::advanced::text::{Ellipsize, EllipsizeHeightLimit};
use cosmic::iced::{
    Event, Point, Rectangle, Vector,
    advanced::{
        self, Clipboard, Layout, Renderer as _, Shell, Widget,
        image::Renderer as _,
        layout,
        widget::{Tree, tree},
    },
    mouse,
};

#[derive(Debug, Clone)]
pub struct Photo {
    handle: Handle,
    url: String,
    label: String,
    zoom: f32,
    pan: Vector,
    area: Cell<Size>,
    focus: usize,
}

// Stable IDs let the accessibility adapter label controls inside the overlay.
const CONTROLS: [&str; 5] = [
    "photo-control:Save image",
    "photo-control:Zoom out",
    "photo-control:Fit image",
    "photo-control:Zoom in",
    "photo-control:Close image",
];
fn control(i: usize) -> widget::Id {
    widget::Id::new(CONTROLS[i])
}
fn tool(i: usize, icon_name: &'static str, tip: &'static str, msg: Msg) -> Element<'static, Msg> {
    button::icon(icon::from_name(icon_name))
        .id(control(i))
        .name(tip)
        .tooltip(tip)
        .on_press(msg)
        .into()
}
impl Photo {
    pub fn focus_id(&mut self, back: Option<bool>) -> widget::Id {
        if let Some(reverse) = back {
            self.focus =
                (self.focus + if reverse { CONTROLS.len() - 1 } else { 1 }) % CONTROLS.len();
        }
        control(self.focus)
    }
    pub fn new(handle: Handle, label: String, url: String) -> Self {
        Self {
            handle,
            label,
            url,
            zoom: 1.,
            pan: Vector::ZERO,
            area: Cell::new(Size::ZERO),
            focus: 0,
        }
    }
    pub fn adjust(&mut self, delta: i16) {
        if delta == 0 {
            self.zoom = 1.;
            self.pan = Vector::ZERO;
        } else {
            let zoom = (self.zoom * 1.25_f32.powi(delta.signum() as i32)).clamp(1., 8.);
            self.pan *= zoom / self.zoom;
            self.zoom = zoom;
            if self.zoom == 1. {
                self.pan = Vector::ZERO;
            }
        }
    }
    fn extent(&self, area: Size) -> Size {
        let Handle::Rgba { width, height, .. } = &self.handle else {
            return area;
        };
        let scale = (area.width / (*width).max(1) as f32)
            .min(area.height / (*height).max(1) as f32)
            * self.zoom;
        Size::new(*width as f32 * scale, *height as f32 * scale)
    }
    fn clamp(&self, area: Size, pan: Vector) -> Vector {
        let image = self.extent(area);
        let x = ((image.width - area.width) * 0.5).max(0.);
        let y = ((image.height - area.height) * 0.5).max(0.);
        Vector::new(pan.x.clamp(-x, x), pan.y.clamp(-y, y))
    }
    pub fn arrow(&mut self, x: f32, y: f32) {
        self.move_by(Vector::new(x * 56., y * 56.), self.area.get());
    }
    pub fn move_by(&mut self, delta: Vector, area: Size) {
        self.pan = self.clamp(area, self.clamp(area, self.pan) + delta);
    }
    pub fn view(&self, width: f32) -> Element<'_, Msg> {
        let mut bar = widget::Row::new().align_y(Alignment::Center).spacing(6);
        if width >= 560. {
            bar = bar.push(
                text::body(self.label.as_str())
                    .width(Length::Fill)
                    .ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(1))),
            );
        }
        let save = button::standard(if width < 445. {
            "Save…"
        } else {
            "Save Image…"
        })
        .id(control(0))
        .name("Save image")
        .tooltip("Save image (Ctrl+S)")
        .on_press(Msg::SaveImage);
        bar = bar
            .push(save)
            .push(tool(
                1,
                "zoom-out-symbolic",
                "Zoom out (Ctrl+−)",
                Msg::Zoom(-1),
            ))
            .push(
                button::text(format!("{:.0}%", self.zoom * 100.))
                    .id(control(2))
                    .tooltip("Fit image (Ctrl+0)")
                    .on_press(Msg::Zoom(0)),
            )
            .push(tool(
                3,
                "zoom-in-symbolic",
                "Zoom in (Ctrl++)",
                Msg::Zoom(1),
            ))
            .push(tool(
                4,
                "window-close-symbolic",
                "Close image (Esc)",
                Msg::Back,
            ));
        let canvas = Element::new(self);
        let panel = widget::Column::new()
            .spacing(8)
            .padding(10)
            .align_x(Alignment::Center)
            .push(bar)
            .push(canvas)
            .push(text::caption(
                "Scroll to zoom   ·   Drag to pan   ·   Esc to close",
            ));
        cosmic::iced::widget::opaque(
            widget::container(panel)
                .id(widget::Id::new("photo-viewer"))
                .width(Length::Fill)
                .height(Length::Fill)
                .class(theme::Container::Primary),
        )
    }
}

// Keep magnified pixels inside the viewport on both GPU and software renderers.
impl Widget<Msg, cosmic::Theme, cosmic::Renderer> for &Photo {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Option<Point>>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(None::<Point>)
    }
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }
    fn layout(
        &mut self,
        _: &mut Tree,
        _: &cosmic::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.area.set(limits.max());
        layout::Node::new(limits.max())
    }
    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &cosmic::Renderer,
        _: &mut dyn Clipboard,
        shell: &mut Shell<'_, Msg>,
        _: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let drag = tree.state.downcast_mut::<Option<Point>>();
        let Event::Mouse(event) = event else { return };
        match event {
            mouse::Event::ButtonPressed(mouse::Button::Left) if cursor.is_over(bounds) => {
                *drag = cursor.position();
            }
            mouse::Event::ButtonReleased(mouse::Button::Left) | mouse::Event::CursorLeft => {
                *drag = None;
                return;
            }
            mouse::Event::CursorMoved { position } if drag.is_some() => {
                if let Some(prev) = drag.replace(*position) {
                    shell.publish(Msg::Pan(*position - prev, bounds.size()));
                }
            }
            mouse::Event::WheelScrolled { delta } if cursor.is_over(bounds) => {
                let y = match delta {
                    mouse::ScrollDelta::Lines { y, .. } | mouse::ScrollDelta::Pixels { y, .. } => {
                        *y
                    }
                };
                if y != 0. {
                    shell.publish(Msg::Zoom(if y > 0. { 1 } else { -1 }));
                }
            }
            _ => return,
        }
        shell.capture_event();
    }
    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Rectangle,
        _: &cosmic::Renderer,
    ) -> mouse::Interaction {
        if tree.state.downcast_ref::<Option<Point>>().is_some() {
            mouse::Interaction::Grabbing
        } else if cursor.is_over(layout.bounds()) && self.zoom > 1. {
            mouse::Interaction::Grab
        } else {
            mouse::Interaction::default()
        }
    }
    fn draw(
        &self,
        _: &Tree,
        renderer: &mut cosmic::Renderer,
        _: &cosmic::Theme,
        _: &advanced::renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let Some(clip) = bounds.intersection(viewport) else {
            return;
        };
        let size = self.extent(bounds.size());
        let pan = self.clamp(bounds.size(), self.pan);
        let rect = Rectangle {
            x: bounds.x + (bounds.width - size.width) * 0.5 + pan.x,
            y: bounds.y + (bounds.height - size.height) * 0.5 + pan.y,
            ..Rectangle::with_size(size)
        };
        renderer.with_layer(clip, |r| {
            r.draw_image(advanced::image::Image::new(self.handle.clone()), rect, clip)
        });
    }
}

struct Export {
    bytes: Vec<u8>,
    name: String,
}

impl Photo {
    fn export(&self) -> Result<Export, String> {
        let original = feedlizard_image::cached_original(&crate::desktop::image_cache(), &self.url)
            .and_then(|bytes| {
                use image::ImageFormat::*;
                let ext = match image::guess_format(&bytes).ok()? {
                    Png => "png",
                    Jpeg => "jpg",
                    WebP => "webp",
                    Gif => "gif",
                    Avif => "avif",
                    Ico => "ico",
                    _ => return None,
                };
                Some((bytes, ext))
            });
        let (bytes, ext) = if let Some(source) = original {
            source
        } else {
            // The renderer still owns a full, unzoomed version if the
            // disk cache has evicted this picture.
            let Handle::Rgba {
                width,
                height,
                pixels,
                ..
            } = &self.handle
            else {
                return Err("Image unavailable".into());
            };
            let mut png = Vec::new();
            use image::ImageEncoder;
            image::codecs::png::PngEncoder::new(&mut png)
                .write_image(
                    pixels.as_ref(),
                    *width,
                    *height,
                    image::ExtendedColorType::Rgba8,
                )
                .map_err(|e| format!("Could not encode image. {e}"))?;
            (png, "png")
        };
        Ok(Export {
            bytes,
            name: filename(&self.url, ext),
        })
    }
    pub async fn save(self) -> Result<Option<String>, String> {
        use ashpd::desktop::file_chooser::SaveFileRequest;
        let file = tokio::task::spawn_blocking(move || self.export())
            .await
            .map_err(|e| e.to_string())??;
        let result = SaveFileRequest::default()
            .title("Save image")
            .accept_label("Save")
            .current_name(file.name.as_str())
            .send()
            .await
            .and_then(|r| r.response());
        let files = match result {
            Ok(f) => f,
            // GTK can return Other when Escape dismisses a native picker.
            // No file was selected. Transport and I/O failures are reported separately.
            Err(ashpd::Error::Response(_)) => return Ok(None),
            Err(e) => return Err(format!("Couldn’t open the save dialog. {e}")),
        };
        let Some(uri) = files.uris().first() else {
            return Ok(None);
        };
        let path = Url::parse(uri.as_str())
            .ok()
            .and_then(|u| u.to_file_path().ok())
            .ok_or("Choose a local folder to save the image.")?;
        tokio::task::spawn_blocking(move || {
            save_new(&path, &file.bytes)?;
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            Ok(Some(format!("Saved {name}")))
        })
        .await
        .map_err(|e| e.to_string())?
    }
}

fn filename(url: &str, ext: &str) -> String {
    let url = Url::parse(url).ok();
    let segment = url
        .as_ref()
        .and_then(|u| u.path_segments()?.next_back())
        .unwrap_or("");
    let stem = segment.rsplit_once('.').map_or(segment, |(stem, _)| stem);
    let short: String = stem
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .take(80)
        .collect();
    let short = short.trim_matches(['-', '_']);
    format!(
        "{}.{ext}",
        if short.is_empty() {
            "FeedLizard"
        } else {
            short
        }
    )
}

fn save_new(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    // Some document portals grant access to just this new filename.
    let mut options = std::fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            "File already exists. Choose a new name.".to_owned()
        } else {
            format!("Couldn’t save the image. {e}")
        }
    })?;
    if let Err(e) = file.write_all(bytes).and_then(|_| file.sync_all()) {
        let _ = std::fs::remove_file(path);
        return Err(format!("Couldn’t save the image. {e}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saving_without_cache_keeps_pixels_and_never_overwrites() {
        let photo = Photo::new(
            Handle::from_rgba(2, 1, vec![255; 8]),
            "Photo".into(),
            "https://example.invalid/photos/lake.webp?account=private".into(),
        );
        let export = photo.export().unwrap();
        assert_eq!(export.name, "lake.png");
        assert_eq!(
            image::load_from_memory(&export.bytes)
                .unwrap()
                .to_rgba8()
                .into_raw(),
            vec![255; 8]
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(export.name);
        save_new(&path, &export.bytes).unwrap();
        assert!(save_new(&path, b"no").is_err());
        assert_eq!(std::fs::read(path).unwrap(), export.bytes);
    }
    #[test]
    fn viewer_cycles_focus_and_suggests_safe_file_names() {
        let mut photo = Photo::new(
            Handle::from_rgba(1, 1, vec![0; 4]),
            "Test".into(),
            String::new(),
        );
        assert_eq!(photo.focus_id(None), control(0));
        assert_eq!(photo.focus_id(Some(true)), control(4));
        assert_eq!(photo.focus_id(Some(false)), control(0));
        assert_eq!(
            filename("https://example.org/grokbot.webp?w=1600", "jpg"),
            "grokbot.jpg"
        );
        assert_eq!(filename("https://example.org/", "png"), "FeedLizard.png");
    }
    #[test]
    fn viewer_never_pans_past_the_image_and_reset_recenters() {
        let mut image = Photo::new(
            Handle::from_rgba(2, 1, vec![255; 8]),
            "Lake".into(),
            String::new(),
        );
        let size = Size::new(500., 400.);
        for _ in 0..40 {
            image.adjust(1);
        }
        assert_eq!(image.zoom, 8.);
        image.move_by(Vector::new(4000., -4000.), size);
        assert_eq!(image.pan, Vector::new(1750., -800.));
        image.adjust(0);
        assert_eq!(image.extent(size), Size::new(500., 250.));
        assert_eq!(image.pan, Vector::ZERO);
    }
}
