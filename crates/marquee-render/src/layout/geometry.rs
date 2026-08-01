//! Where things go: margins, bands, anchors, and the arithmetic that turns a
//! resolved value into a number of pixels.
//!
//! The band fractions below are **tuning data**, in the same sense as the pose
//! table in the domain's resolver: changing a number here changes how a preset
//! looks and changes no contract. They live in one table so that "caption-top
//! sits too high" is a one-line edit rather than a hunt through the emitters.
//!
//! Contract note: the design fixed the three preset *names* (§7) but not their
//! geometry, so these proportions are an implementation decision recorded in
//! the context document.

use marquee_scene::{
    Anchor, CustomLayout, Dimension, Inset, Layout, LayoutPreset, NamedRegion, Point, Position,
    Rect,
};

/// Side margins as a fraction of frame width, top and bottom as a fraction of
/// frame height. Store screenshots are tall, so one figure for all four sides
/// would read as generous at the top and cramped at the sides.
const SIDE_MARGIN: f32 = 0.08;
const VERTICAL_MARGIN: f32 = 0.06;

/// The share of the text band the caption gets; the subcaption takes the rest.
const CAPTION_SHARE: f32 = 0.6;

/// What a frame gets when it states no layout. Caption above the device is the
/// prevailing store-screenshot convention, and it is the only preset that reads
/// correctly when the caption is one short line.
pub const DEFAULT_PRESET: LayoutPreset = LayoutPreset::CaptionTop;

/// Vertical spans, as fractions of the content box.
struct Bands {
    text: (f32, f32),
    device: (f32, f32),
    /// How far past its band the device may run. `hero-crop` deliberately falls
    /// off the bottom edge; the others do not.
    overflow: f32,
}

fn bands(preset: LayoutPreset) -> Bands {
    match preset {
        LayoutPreset::CaptionTop => {
            Bands { text: (0.00, 0.24), device: (0.28, 1.00), overflow: 0.0 }
        }
        LayoutPreset::CaptionBottom => {
            Bands { text: (0.76, 1.00), device: (0.00, 0.72), overflow: 0.0 }
        }
        LayoutPreset::HeroCrop => {
            Bands { text: (0.00, 0.20), device: (0.26, 1.00), overflow: 0.35 }
        }
    }
}

/// Everything one frame's emitters need to know about placement.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameLayout {
    /// The frame in sheet space.
    pub frame: Rect,
    /// The frame minus margins — nothing is placed outside it by default.
    pub content: Rect,
    pub caption: Rect,
    pub subcaption: Rect,
    /// Where the device is fitted. May extend past `content` when the preset
    /// crops.
    pub device: Rect,
}

impl FrameLayout {
    pub fn of(layout: Option<&Layout>, frame: Rect) -> Self {
        match layout {
            Some(Layout::Custom(custom)) => Self::custom(custom, frame),
            Some(Layout::Preset(preset)) => Self::preset(*preset, frame),
            None => Self::preset(DEFAULT_PRESET, frame),
        }
    }

    fn preset(preset: LayoutPreset, frame: Rect) -> Self {
        let content = frame.deflated(default_margins(frame));
        let bands = bands(preset);
        let band = |(from, to): (f32, f32)| {
            Rect::new(content.x, content.y + content.h * from, content.w, content.h * (to - from))
        };

        let text = band(bands.text);
        let caption_height = text.h * CAPTION_SHARE;
        let device = band(bands.device);

        Self {
            frame,
            content,
            caption: Rect::new(text.x, text.y, text.w, caption_height),
            subcaption: Rect::new(text.x, text.y + caption_height, text.w, text.h - caption_height),
            device: Rect::new(device.x, device.y, device.w, device.h * (1.0 + bands.overflow)),
        }
    }

    /// A custom layout states three points rather than three bands. Each becomes
    /// the centre of a box as wide as the content area — the author placed the
    /// element, not its wrapping.
    fn custom(custom: &CustomLayout, frame: Rect) -> Self {
        let content = frame.deflated(custom.margins);
        let around = |position: Position, height: f32| {
            let at = point_in(position, content);
            Rect::new(content.x, at.y - height / 2.0, content.w, height)
        };
        let text_height = content.h * 0.2;

        Self {
            frame,
            content,
            caption: around(custom.caption_at, text_height * CAPTION_SHARE),
            subcaption: around(custom.subcaption_at, text_height * (1.0 - CAPTION_SHARE)),
            device: around(custom.device_at, content.h * 0.72),
        }
    }
}

fn default_margins(frame: Rect) -> Inset {
    let side = frame.w * SIDE_MARGIN;
    let vertical = frame.h * VERTICAL_MARGIN;
    Inset { top: vertical, right: side, bottom: vertical, left: side }
}

/// Resolves a position inside an area.
///
/// Resolution has already turned `"center"` and `"10% 20%"` into pixel pairs,
/// but the object form `{ "x": "50%", "y": 120 }` reaches layout with its
/// percentages intact — nothing in the domain could resolve those without
/// knowing the area they belong to.
pub fn point_in(position: Position, area: Rect) -> Point {
    match position {
        Position::Named(region) => {
            let (fx, fy) = region.unit_fractions();
            Point { x: area.x + area.w * fx, y: area.y + area.h * fy }
        }
        Position::Parsed(pair) => Point {
            x: area.x + pair.x.to_px(area.w).unwrap_or(0.0),
            y: area.y + pair.y.to_px(area.h).unwrap_or(0.0),
        },
        Position::Xy { x, y } => Point {
            x: area.x + x.to_px(area.w).unwrap_or(0.0),
            y: area.y + y.to_px(area.h).unwrap_or(0.0),
        },
    }
}

/// A length against a reference, with a stated fallback for `auto`.
///
/// `auto` reaching a slot that is not a text size means the document asked for
/// a computed value where nothing computes one; the fallback keeps the frame
/// rendering (constraint #13) rather than dropping the element.
pub fn length(dimension: Option<Dimension>, reference: f32, fallback: f32) -> f32 {
    dimension.and_then(|value| value.to_px(reference)).unwrap_or(fallback)
}

/// Moves a box so that its `anchor` corner sits at `at`.
///
/// Nine anchors, the same vocabulary as `Position`, so "anchored bottom" and
/// "placed at the bottom" agree about where the bottom is.
pub fn anchored(at: Point, size: (f32, f32), anchor: Anchor) -> Rect {
    let (fx, fy) = anchor.unit_fractions();
    Rect::new(at.x - size.0 * fx, at.y - size.1 * fy, size.0, size.1)
}

/// Fits `natural` inside `into`, never enlarging beyond `scale`.
pub fn fitted(natural: (f32, f32), into: Rect, scale: f32) -> (f32, f32) {
    let factor = (into.w / natural.0).min(into.h / natural.1) * scale;
    (natural.0 * factor, natural.1 * factor)
}

/// The default anchor for an element that states a position but no anchor:
/// centred on the point, which is what dragging something to a spot means.
pub const CENTRED: Anchor = NamedRegion::Center;

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: Rect = Rect { x: 0.0, y: 0.0, w: 1000.0, h: 2000.0 };

    #[test]
    fn caption_top_places_the_caption_above_the_device() {
        let layout = FrameLayout::of(Some(&Layout::Preset(LayoutPreset::CaptionTop)), FRAME);

        assert!(layout.caption.bottom() <= layout.device.y);
    }

    #[test]
    fn caption_bottom_places_the_caption_below_the_device() {
        let layout = FrameLayout::of(Some(&Layout::Preset(LayoutPreset::CaptionBottom)), FRAME);

        assert!(layout.caption.y >= layout.device.bottom());
    }

    #[test]
    fn hero_crop_runs_the_device_past_the_bottom_of_the_content_box() {
        let layout = FrameLayout::of(Some(&Layout::Preset(LayoutPreset::HeroCrop)), FRAME);

        assert!(layout.device.bottom() > layout.content.bottom(), "the crop is the point");
    }

    #[test]
    fn a_frame_without_a_layout_gets_the_default_preset() {
        let implicit = FrameLayout::of(None, FRAME);

        assert_eq!(implicit, FrameLayout::of(Some(&Layout::Preset(DEFAULT_PRESET)), FRAME));
    }

    #[test]
    fn the_content_box_is_inset_from_the_frame_on_every_side() {
        let layout = FrameLayout::of(None, FRAME);

        assert!(layout.content.x > FRAME.x && layout.content.right() < FRAME.right());
        assert!(layout.content.y > FRAME.y && layout.content.bottom() < FRAME.bottom());
    }

    #[test]
    fn a_layout_in_the_second_frame_is_offset_into_sheet_space() {
        let second = Rect::new(1000.0, 0.0, 1000.0, 2000.0);

        let layout = FrameLayout::of(None, second);

        assert!(layout.caption.x >= 1000.0, "frame-space geometry would collide with frame 0");
    }

    #[test]
    fn a_percentage_inside_an_object_position_resolves_against_the_area() {
        let area = Rect::new(100.0, 0.0, 200.0, 400.0);

        let at = point_in(Position::Xy { x: Dimension::Percent(50.0), y: Dimension::Px(40.0) }, area);

        assert_eq!(at, Point { x: 200.0, y: 40.0 });
    }

    #[test]
    fn anchoring_bottom_puts_the_boxs_bottom_edge_on_the_point() {
        let placed = anchored(Point { x: 100.0, y: 500.0 }, (40.0, 80.0), NamedRegion::Bottom);

        assert_eq!(placed, Rect::new(80.0, 420.0, 40.0, 80.0));
    }

    #[test]
    fn fitting_preserves_the_aspect_ratio() {
        let (w, h) = fitted((100.0, 200.0), Rect::new(0.0, 0.0, 500.0, 500.0), 1.0);

        assert_eq!((w, h), (250.0, 500.0));
    }

    #[test]
    fn a_scale_of_one_half_halves_the_fitted_size() {
        let (w, h) = fitted((100.0, 200.0), Rect::new(0.0, 0.0, 500.0, 500.0), 0.5);

        assert_eq!((w, h), (125.0, 250.0));
    }

    #[test]
    fn an_auto_length_falls_back_rather_than_dropping_the_element() {
        assert_eq!(length(Some(Dimension::Auto), 100.0, 12.0), 12.0);
    }
}
