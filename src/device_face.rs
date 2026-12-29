//! Device icons, temporary percentages and the tray's volume indicator.
//! Device names always stay in a single fixed GPUI text element.
use super::*;
use crate::PRETENDARD;
use image::{GrayImage, RgbaImage};
use std::cell::RefCell;
use tiny_skia::{FillRule, Mask, PathBuilder, Transform};
use ttf_parser::{Face, GlyphId, OutlineBuilder};

const HEIGHT: f32 = 44.;
const VOLUME_WIDTH: i32 = 216;

// Draw the tray indicator without starting GPUI's graphics or font systems.
// All colors are neutral, so the opaque pixels also work as a Win32 BGRX DIB.
pub(crate) fn volume_bitmap(
    group: &str,
    gain: jack_audio::Gain,
    dark: bool,
    english: bool,
    dpi: u32,
) -> Option<tiny_skia::Pixmap> {
    use tiny_skia::{LineCap, Paint as Ink, Pixmap, Stroke};
    let scale = dpi as f32 / 96.;
    let transform = Transform::from_scale(scale, scale);
    let mut image = Pixmap::new(
        (VOLUME_WIDTH as f32 * scale).round() as u32,
        (HEIGHT * scale).round() as u32,
    )?;
    let palette = Paint::new(dark);
    let gray = |color: Hsla| {
        let v = (Rgba::from(color).r * 255.).round() as u8;
        tiny_skia::Color::from_rgba8(v, v, v, 255)
    };
    image.fill(gray(palette.bg));
    let asset = main_icon_data(if group == "game" { "quick-game" } else { group });
    let tree = resvg::usvg::Tree::from_data(asset, &Default::default()).ok()?;
    let mut icon = Pixmap::new((20. * scale).round() as u32, (20. * scale).round() as u32)?;
    resvg::render(&tree, transform, &mut icon.as_mut());
    for pixel in icon.pixels_mut() {
        let a = pixel.alpha();
        let v = if dark { a } else { 0 };
        *pixel = tiny_skia::PremultipliedColorU8::from_rgba(v, v, v, a)?;
    }
    image.draw_pixmap(
        (14. * scale).round() as i32,
        (12. * scale).round() as i32,
        icon.as_ref(),
        &Default::default(),
        Transform::identity(),
        None,
    );
    let mut ink = Ink::default();
    let level = gain.value.unwrap_or(0).min(100);
    for (amount, alpha) in [
        (100, palette.fill.a),
        (level, if gain.mute { 0.25 } else { 0.90 }),
    ] {
        if amount == 0 {
            continue;
        }
        let mut line = PathBuilder::new();
        line.move_to(48., 22.);
        line.line_to(48. + amount as f32 * 1.02, 22.);
        let mut color = gray(palette.text);
        color.set_alpha(alpha);
        ink.set_color(color);
        image.stroke_path(
            &line.finish()?,
            &ink,
            &Stroke {
                width: 4.,
                line_cap: LineCap::Round,
                ..Default::default()
            },
            transform,
            None,
        );
    }
    let label = if gain.mute {
        if english { "Muted" } else { "음소거" }.to_owned()
    } else {
        format!("{level}%")
    };
    let mut font = Face::parse(
        include_bytes!(concat!(env!("OUT_DIR"), "/JACK Compact.ttf")),
        0,
    )
    .ok()?;
    font.set_variation(ttf_parser::Tag::from_bytes(b"wght"), FontWeight::MEDIUM.0);
    let em = 14. / font.units_per_em() as f32;
    let mut outline = Outline {
        path: PathBuilder::new(),
        x: VOLUME_WIDTH as f32 - 14.,
        y: (HEIGHT + (font.ascender() + font.descender()) as f32 * em) / 2.,
        scale: em,
    };
    for ch in label.chars().rev() {
        let glyph = font.glyph_index(ch)?;
        outline.x -= font.glyph_hor_advance(glyph)? as f32 * em;
        font.outline_glyph(glyph, &mut outline);
    }
    ink.set_color(gray(palette.text));
    image.fill_path(
        &outline.path.finish()?,
        &ink,
        FillRule::Winding,
        transform,
        None,
    );
    Some(image)
}

#[::core::prelude::v1::test]
fn volume_graphics_scale_and_keep_icon_and_status_visible() {
    for group in GROUPS {
        for (dpi, dark, english) in [(96, false, true), (120, true, true), (168, true, false)] {
            for (value, mute) in [(0, false), (100, false), (50, true)] {
                let gain = jack_audio::Gain {
                    value: Some(value),
                    mute,
                };
                let bitmap = volume_bitmap(group, gain, dark, english, dpi).unwrap();
                assert_eq!(bitmap.width(), 216 * dpi / 96);
                assert_eq!(bitmap.height(), 44 * dpi / 96);
                let bg = bitmap.pixels()[0];
                let visible = |x: std::ops::Range<u32>| {
                    bitmap
                        .pixels()
                        .chunks_exact(bitmap.width() as usize)
                        .any(|line| {
                            line[(x.start * dpi / 96) as usize..(x.end * dpi / 96) as usize]
                                .iter()
                                .any(|p| *p != bg)
                        })
                };
                assert!(visible(14..34) && visible(160..203));
            }
        }
    }
}
// Leave three standard deviations of the largest blur on each side.
// This belongs to the paint, never to the ellipsis or hit-test width.
const BLEED: f32 = 6.;
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Pose {
    alpha: f32,
    sigma: f32,
}
impl Pose {
    pub fn fade(alpha: f32) -> Self {
        Self {
            alpha,
            sigma: 2. * (1. - alpha),
        }
    }
}

struct Outline {
    path: PathBuilder,
    x: f32,
    y: f32,
    scale: f32,
}
impl OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.path
            .move_to(self.x + x * self.scale, self.y - y * self.scale)
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.path
            .line_to(self.x + x * self.scale, self.y - y * self.scale)
    }
    fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
        self.path.quad_to(
            self.x + a * self.scale,
            self.y - b * self.scale,
            self.x + x * self.scale,
            self.y - y * self.scale,
        )
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        self.path.cubic_to(
            self.x + a * self.scale,
            self.y - b * self.scale,
            self.x + c * self.scale,
            self.y - d * self.scale,
            self.x + x * self.scale,
            self.y - y * self.scale,
        )
    }
    fn close(&mut self) {
        self.path.close()
    }
}

// DirectWrite can select another face for individual symbols in a device
// name. Composite their coverage into the same plane as the SVG and text.
fn fallback_glyph(
    out: &mut Mask,
    system: &dyn PlatformTextSystem,
    params: RenderGlyphParams,
    x: f32,
    y: f32,
) -> Option<()> {
    let bounds = system.glyph_raster_bounds(&params).ok()?;
    if bounds.size.width.0 <= 0 || bounds.size.height.0 <= 0 {
        return Some(());
    }
    let (size, pixels) = system.rasterize_glyph(&params, bounds).ok()?;
    let channels = if params.is_emoji { 4 } else { 1 };
    let stride = out.width() as usize;
    let left = x.round() as i32 + bounds.origin.x.0;
    let top = y.round() as i32 + bounds.origin.y.0;
    for j in 0..size.height.0 {
        let row = top + j;
        if !(0..out.height() as i32).contains(&row) {
            continue;
        }
        for i in 0..size.width.0 {
            let col = left + i;
            if !(0..stride as i32).contains(&col) {
                continue;
            }
            let index = (j * size.width.0 + i) as usize;
            let alpha = pixels.get((index + 1) * channels - 1)?;
            let dst = &mut out.data_mut()[row as usize * stride + col as usize];
            *dst = (*dst).max(*alpha);
        }
    }
    Some(())
}

fn mask(
    line: &ShapedLine,
    icon: Option<&[u8]>,
    icon_size: f32,
    width: u32,
    dpi: f32,
    renderer: &SvgRenderer,
    fonts: Option<(FontId, &dyn PlatformTextSystem)>,
) -> Option<Mask> {
    // Supersample for consistent glyph edges at fractional DPI.
    let scale = dpi * 2.;
    let mut out = Mask::new(width * 2, (HEIGHT * scale).round() as u32)?;
    let left = if let Some(icon) = icon {
        let svg = renderer.parse_svg(icon).ok()?;
        let side = (icon_size * scale).round() as u32;
        let inset = (BLEED * scale).round() as usize;
        if side as usize + inset > out.width() as usize || side > out.height() {
            return None;
        }
        let dim = size(side.into(), side.into());
        let raster = renderer.render_parsed(&svg, SvgSize::ExactSize(dim)).ok()?;
        let top = (out.height() - side) as usize / 2;
        for (row, src) in out
            .data_mut()
            .chunks_exact_mut(width as usize * 2)
            .skip(top)
            .zip(raster.as_bytes(0)?.chunks_exact(side as usize * 4))
        {
            for (dst, pixel) in row[inset..].iter_mut().zip(src.as_chunks::<4>().0) {
                *dst = pixel[3];
            }
        }
        BLEED + icon_size + 12.
    } else {
        width as f32 / dpi - 4. - f32::from(line.width)
    };
    let mut font = Face::parse(PRETENDARD, 0).ok()?;
    font.set_variation(ttf_parser::Tag::from_bytes(b"wght"), FontWeight::MEDIUM.0);
    let mut outline = Outline {
        path: PathBuilder::new(),
        x: 0.,
        y: 0.,
        scale: f32::from(line.font_size) / font.units_per_em() as f32,
    };
    let baseline = (HEIGHT + f32::from(line.ascent - line.descent)) / 2.;
    for run in &line.runs {
        for glyph in run.glyphs.iter() {
            outline.x = left + f32::from(glyph.position.x);
            outline.y = baseline + f32::from(glyph.position.y);
            if let Some((primary, system)) = fonts
                && run.font_id != primary
            {
                let params = RenderGlyphParams {
                    font_id: run.font_id,
                    glyph_id: glyph.id,
                    font_size: line.font_size,
                    subpixel_variant: point(0, 0),
                    scale_factor: scale,
                    is_emoji: glyph.is_emoji,
                    subpixel_rendering: false,
                    dilation: 0,
                };
                fallback_glyph(
                    &mut out,
                    system,
                    params,
                    outline.x * scale,
                    outline.y * scale,
                )?;
            } else {
                font.outline_glyph(GlyphId(glyph.id.0.try_into().ok()?), &mut outline);
            }
        }
    }
    if let Some(path) = outline.path.finish() {
        out.fill_path(
            &path,
            FillRule::Winding,
            true,
            Transform::from_scale(scale, scale),
        );
    }
    Some(out)
}

fn project(source: &Mask, pose: Pose, dpi: f32) -> Arc<RenderImage> {
    let (width, height) = (source.width() / 2, source.height() / 2);
    let stride = source.width() as usize;
    let data = source.data();
    let mut coverage = GrayImage::from_fn(width, height, |x, y| {
        let i = 2 * (y as usize * stride + x as usize);
        let sum = u16::from(data[i])
            + u16::from(data[i + 1])
            + u16::from(data[i + stride])
            + u16::from(data[i + stride + 1]);
        image::Luma([((sum + 2) / 4) as u8])
    });
    let sigma = pose.sigma * dpi;
    if sigma >= 0.02 {
        coverage = image::imageops::blur(&coverage, sigma);
    }
    let rgba = RgbaImage::from_fn(width, height, |x, y| {
        image::Rgba([255, 255, 255, coverage.get_pixel(x, y)[0]])
    });
    Arc::new(RenderImage::new([image::Frame::new(rgba)]))
}

#[derive(Default)]
pub(super) struct Faces(Rc<RefCell<Vec<Layer>>>);
struct Layer {
    label: SharedString,
    icon: Option<&'static str>,
    dpi: f32,
    width: u32,
    source: Mask,
    frame: Option<(Pose, Arc<RenderImage>)>,
}
impl Faces {
    pub fn begin_frame(&self) {
        // Release temporary masks once the label has settled.
        self.0
            .borrow_mut()
            .retain_mut(|entry| entry.frame.take().is_some());
    }
    pub fn layer(&self, icon: Option<&'static str>, label: String, panel: bool, pose: Pose) -> Div {
        let cache = self.0.clone();
        let icon_size = if panel { 20. } else { 24. };
        let font_size = px(if panel { 15. } else { 17. });
        let data = icon.map(main_icon_data);
        let label: SharedString = label.replace(['\r', '\n'], " ").into();
        let content = canvas(
            move |bounds, win, cx| {
                let dpi = win.scale_factor();
                let width = (f32::from(bounds.size.width) * dpi).round() as u32;
                let mut cache = cache.borrow_mut();
                let index = cache.iter().position(|entry| {
                    entry.label == label
                        && entry.icon == icon
                        && entry.width == width
                        && entry.dpi == dpi
                });
                let entry = if let Some(i) = index {
                    &mut cache[i]
                } else {
                    let mut font = font("Pretendard Variable");
                    font.weight = FontWeight::MEDIUM;
                    let run = TextRun {
                        len: label.len(),
                        font: font.clone(),
                        color: white(),
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    let line = if label.is_empty() {
                        ShapedLine::default()
                    } else {
                        win.text_system()
                            .shape_line(label.clone(), font_size, &[run], None)
                    };
                    let primary = cx.text_system().resolve_font(&font);
                    let system = &cx.global::<crate::DeviceFonts>().0;
                    let Some(source) = mask(
                        &line,
                        data,
                        icon_size,
                        width,
                        dpi,
                        &cx.svg_renderer(),
                        Some((primary, system.as_ref())),
                    ) else {
                        return Err(Box::new(line));
                    };
                    cache.push(Layer {
                        label: label.clone(),
                        icon,
                        dpi,
                        width,
                        source,
                        frame: None,
                    });
                    cache.last_mut().unwrap()
                };
                if let Some((previous, image)) = &entry.frame
                    && *previous == pose
                {
                    return Ok(image.clone());
                }
                let image = project(&entry.source, pose, dpi);
                entry.frame = Some((pose, image.clone()));
                Ok(image)
            },
            move |bounds, layer, win, cx| match layer {
                Ok(image) => {
                    let _ = win.paint_image(bounds, bounds, Corners::default(), image, 0, false);
                }
                Err(line) => {
                    let y = bounds.center().y;
                    let rect = Bounds::new(
                        point(bounds.left() + px(BLEED), y - px(icon_size / 2.)),
                        size(px(icon_size), px(icon_size)),
                    );
                    let left = if let (Some(icon), Some(data)) = (icon, data) {
                        let _ = win.paint_svg(
                            rect,
                            format!("jack-{icon}-{icon_size}").into(),
                            Some(data),
                            Default::default(),
                            white(),
                            cx,
                        );
                        rect.right() + px(12.)
                    } else {
                        bounds.right() - px(4.) - line.width
                    };
                    let _ = line.paint(
                        point(left, y - px(12.)),
                        px(24.),
                        TextAlign::Left,
                        None,
                        win,
                        cx,
                    );
                }
            },
        );
        let layer = div()
            .absolute()
            .opacity(pose.alpha)
            .child(content.size_full());
        if icon.is_some() {
            layer
                .top(px((MIXER_HEIGHT - HEIGHT) / 2.))
                .h(px(HEIGHT))
                .left(px(-BLEED))
                .right(px(-BLEED))
        } else {
            layer.w(px(60.)).h(px(HEIGHT)).right(px(-4.)).top(px(-10.))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_line(text: &str, advance: f32) -> ShapedLine {
        let face = Face::parse(PRETENDARD, 0).unwrap();
        let mut line = ShapedLine::default();
        let layout = Arc::get_mut(&mut line).unwrap();
        layout.font_size = px(17.);
        layout.ascent = px(16.);
        layout.descent = px(4.);
        layout.width = px(advance * text.chars().count() as f32);
        let glyphs = text
            .char_indices()
            .enumerate()
            .map(|(i, (index, c))| ShapedGlyph {
                id: gpui::GlyphId(face.glyph_index(c).unwrap().0.into()),
                position: point(px(advance * i as f32), px(0.)),
                index,
                is_emoji: false,
            })
            .collect();
        layout.runs.push(ShapedRun {
            font_id: FontId(0),
            glyphs: ShapedGlyphs::from_vec(glyphs),
        });
        line
    }

    #[::core::prelude::v1::test]
    fn blur_preserves_the_baseline_of_svg_and_korean_glyphs() {
        let renderer = SvgRenderer::new(Arc::new(()));
        let line = sample_line("스피커", 16.);
        for dpi in [1., 1.25, 1.5, 1.75, 2.] {
            let width = (128. * dpi) as u32;
            let source = mask(
                &line,
                Some(icon_data("speaker", 24.)),
                24.,
                width,
                dpi,
                &renderer,
                None,
            )
            .unwrap();
            let stats = |pose| {
                let image = project(&source, pose, dpi);
                let pixels = image.as_bytes(0).unwrap();
                let mut moments = [(0., 0., 0.); 2];
                for (i, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
                    let x = (i % width as usize) as f32 / dpi;
                    let y = (i / width as usize) as f32 / dpi;
                    let alpha = f32::from(pixel[3]);
                    let m = &mut moments[usize::from(x >= BLEED + 30.)];
                    m.0 += alpha;
                    m.1 += y * alpha;
                    m.2 += alpha * alpha;
                }
                moments.map(|(mass, sum, contrast)| {
                    assert!(mass > 5000.);
                    (sum / mass, contrast / mass)
                })
            };
            let still = stats(Pose::fade(1.));
            let faded = stats(Pose::fade(0.5));
            for i in 0..2 {
                assert!((faded[i].0 - still[i].0).abs() < 0.2);
                assert!(faded[i].1 < still[i].1);
            }
        }
    }

    #[::core::prelude::v1::test]
    fn percent_keeps_the_same_right_edge_and_releases_temporary_images() {
        let renderer = SvgRenderer::new(Arc::new(()));
        let cache = Faces::default();
        let mut edges = vec![];
        for value in ["0%", "57%", "100%"] {
            let line = sample_line(value, 11.);
            let source = mask(&line, None, 0., 120, 2., &renderer, None).unwrap();
            let pose = Pose::fade(0.5);
            let frame = project(&source, pose, 2.);
            let right = frame
                .as_bytes(0)
                .unwrap()
                .as_chunks::<4>()
                .0
                .iter()
                .enumerate()
                .filter(|(_, p)| p[3] > 25)
                .map(|(i, _)| i % 120)
                .max()
                .unwrap();
            assert!((105..120).contains(&right));
            edges.push(right);
            cache.0.borrow_mut().push(Layer {
                label: value.into(),
                icon: None,
                dpi: 2.,
                width: 120,
                source,
                frame: Some((pose, frame)),
            });
        }
        assert_eq!(edges, [edges[0]; 3]);
        cache.begin_frame();
        assert!(cache.0.borrow().iter().all(|entry| entry.frame.is_none()));
        cache.begin_frame();
        assert!(cache.0.borrow().is_empty());
    }
}
