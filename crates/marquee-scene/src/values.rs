//! Value objects: parse-validated newtypes, and the semantic/concrete pairs.
//!
//! Two rules govern this module, both from the design blueprint:
//!
//! * Geometry is `f32` throughout — mixed float widths round differently by
//!   platform ABI, which would break byte-identical output (constraint #3).
//! * Every authoring form and its concrete form share one type, so both parse
//!   from the same JSON slot and preset expansion is a variant swap rather than
//!   a schema change.

use std::borrow::Cow;
use std::fmt;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A value object rejected its input. Carries the type name so the message is
/// actionable without the caller re-stating context.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError {
    type_name: &'static str,
    reason: String,
}

impl ParseError {
    fn new(type_name: &'static str, reason: impl Into<String>) -> Self {
        Self { type_name, reason: reason.into() }
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid {}: {}", self.type_name, self.reason)
    }
}

impl std::error::Error for ParseError {}

// ---------------------------------------------------------------- newtypes --

/// Declares a non-empty string newtype with parse validation on deserialize.
///
/// Six types share this shape exactly; hand-rolling each would be six chances
/// to forget the emptiness check on the seventh.
macro_rules! string_newtype {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, JsonSchema)]
        pub struct $name(String);

        impl $name {
            /// Rejects empty and whitespace-only input.
            pub fn new(raw: impl Into<String>) -> Result<Self, ParseError> {
                let raw = raw.into();
                if raw.trim().is_empty() {
                    return Err(ParseError::new(stringify!($name), "must not be empty"));
                }
                Ok(Self(raw))
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let raw = String::deserialize(deserializer)?;
                Self::new(raw).map_err(D::Error::custom)
            }
        }
    };
}

string_newtype! {
    /// Identifies a device class in the catalog, e.g. `iphone-6.9`.
    DeviceId
}
string_newtype! {
    /// BCP 47 locale tag as written by the author, e.g. `en-US`.
    LocaleId
}
string_newtype! {
    /// A palette or font token key. Stored **bare** — the leading `@` belongs to
    /// the reference syntax, not to the name, so `theme.palette` keys and
    /// `"@accent"` references share one type.
    TokenName
}
string_newtype! {
    /// A font family name as the author wrote it, e.g. `Noto Sans`.
    FamilyName
}
string_newtype! {
    /// Identifies a bundled or user-supplied template, e.g. `aurora`.
    TemplateId
}
string_newtype! {
    /// Key into `strings/{locale}.json` for a localized caption.
    StringKey
}
string_newtype! {
    /// Project-relative path to an asset. Path containment is enforced at the
    /// driver boundary, not here — the domain crate has no filesystem.
    AssetRef
}
string_newtype! {
    /// Project-relative path to a scene document, e.g. `scene.json`. Same
    /// containment rule as `AssetRef`: the driver enforces it, because only the
    /// driver knows what the project root is.
    ScenePath
}

impl AssetRef {
    /// The placeholder §11 defines, written literally in the document:
    /// `shots/{locale}/01.png`.
    pub const LOCALE_PLACEHOLDER: &'static str = "{locale}";

    /// This path with every `{locale}` replaced by the run's locale.
    ///
    /// Unchanged when the path carries no placeholder, which is every document
    /// written before the convention existed. Substitution is total rather than
    /// first-match: `shots/{locale}/{locale}-01.png` names the locale twice on
    /// purpose, and replacing one occurrence would produce a path nobody wrote.
    ///
    /// The result is still only project-relative text. Containment stays the
    /// driver's job, as it is for every `AssetRef` — a locale is author input
    /// like any other, so this cannot be the place that decides a path is safe.
    ///
    /// Constructed directly rather than through [`Self::new`], and the reason
    /// has to survive the next change to that validator: `new` rejects empty
    /// and whitespace-only input, and substituting a `LocaleId` — itself
    /// non-empty by the same rule — into a non-empty path cannot produce
    /// either. A validator that grows a rule this argument does not cover
    /// needs this call routed through it.
    pub fn for_locale(&self, locale: &LocaleId) -> Self {
        Self(self.0.replace(Self::LOCALE_PLACEHOLDER, locale.as_str()))
    }
}

/// RFC 6901 JSON Pointer. Ordered so it can key a `BTreeMap` deterministically.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, JsonSchema)]
pub struct JsonPointer(String);

impl JsonPointer {
    /// The whole-document pointer.
    pub const ROOT: &'static str = "";

    /// Accepts the empty pointer or one beginning with `/`, per RFC 6901.
    pub fn new(raw: impl Into<String>) -> Result<Self, ParseError> {
        let raw = raw.into();
        if !raw.is_empty() && !raw.starts_with('/') {
            return Err(ParseError::new("JsonPointer", "must be empty or start with '/'"));
        }
        Ok(Self(raw))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Extends this pointer with one unescaped reference token.
    pub fn child(&self, token: impl AsRef<str>) -> Self {
        let escaped = token.as_ref().replace('~', "~0").replace('/', "~1");
        Self(format!("{}/{}", self.0, escaped))
    }

    /// True when `self` is `other` or an ancestor of it. Segment-aware, so
    /// `/frames/1` does not cover `/frames/10`.
    pub fn covers(&self, other: &Self) -> bool {
        if self.0.is_empty() {
            return true;
        }
        match other.0.strip_prefix(&self.0) {
            Some(rest) => rest.is_empty() || rest.starts_with('/'),
            None => false,
        }
    }
}

impl fmt::Display for JsonPointer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for JsonPointer {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::new(raw).map_err(D::Error::custom)
    }
}

/// Scene schema version. Required, never defaulted — an unversioned document
/// silently adopting the current build's assumptions is the one migration
/// failure that cannot be recovered from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema)]
pub struct SchemaVersion(pub u16);

impl SchemaVersion {
    /// The only version this build understands.
    pub const CURRENT: Self = Self(1);
}

/// Seed for procedural noise and mesh placement. Explicit so the same document
/// produces the same pixels on every run (constraint #3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema)]
pub struct Seed(pub u64);

// -------------------------------------------------------------- primitives --

/// An angle in degrees. Named so a bare `f32` cannot be passed where an angle
/// is meant.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Degrees(pub f32);

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

/// Integer pixel dimensions. Store compliance is checked in whole pixels, so a
/// float here would invite a rounding argument at the one place §5.5 forbids it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct SizePx {
    pub w: u32,
    pub h: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn right(self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(self) -> f32 {
        self.y + self.h
    }

    pub fn center(self) -> Point {
        Point { x: self.x + self.w / 2.0, y: self.y + self.h / 2.0 }
    }

    /// Half-open on the far edges, so adjacent frames of a sheet do not both
    /// claim the pixel column between them.
    pub fn contains(self, point: Point) -> bool {
        point.x >= self.x && point.x < self.right() && point.y >= self.y && point.y < self.bottom()
    }

    /// Touching edges do not intersect — a background ending exactly at a frame
    /// boundary belongs to the frame it filled, not to its neighbour.
    pub fn intersects(self, other: Self) -> bool {
        self.x < other.right()
            && other.x < self.right()
            && self.y < other.bottom()
            && other.y < self.bottom()
    }

    pub fn translated(self, dx: f32, dy: f32) -> Self {
        Self { x: self.x + dx, y: self.y + dy, ..self }
    }

    /// Grows on every side. Negative shrinks — used to inset a border.
    pub fn inflated(self, by: f32) -> Self {
        Self {
            x: self.x - by,
            y: self.y - by,
            w: (self.w + by * 2.0).max(0.0),
            h: (self.h + by * 2.0).max(0.0),
        }
    }

    /// The smallest rect containing both.
    pub fn union(self, other: Self) -> Self {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Self { x, y, w: self.right().max(other.right()) - x, h: self.bottom().max(other.bottom()) - y }
    }

    /// Removes an inset from each side.
    pub fn deflated(self, by: Inset) -> Self {
        Self {
            x: self.x + by.left,
            y: self.y + by.top,
            w: (self.w - by.left - by.right).max(0.0),
            h: (self.h - by.top - by.bottom).max(0.0),
        }
    }
}

/// Four corners, clockwise from the shape's own top-left. What a rotated device
/// or a turned caption becomes once its transform has been applied.
///
/// Here rather than in the renderer's IR for the same reason `Rect` and `Point`
/// are: it crosses to TypeScript, so its schema is generated rather than
/// hand-written, which needs a home the schema emitter can see.
///
/// The order is the shape's own, never the screen's — corner 0 is the same
/// physical corner at every angle, which is what lets a handle stay on the
/// corner it was placed on when a device turns past 90°.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Quad(pub [Point; 4]);

impl Quad {
    /// A rectangle's own corners, in that order. The identity case, so an
    /// unturned element takes the same path as a turned one.
    pub fn of(rect: Rect) -> Self {
        Self([
            Point { x: rect.x, y: rect.y },
            Point { x: rect.right(), y: rect.y },
            Point { x: rect.right(), y: rect.bottom() },
            Point { x: rect.x, y: rect.bottom() },
        ])
    }

    pub fn bounds(&self) -> Rect {
        let xs = self.0.map(|p| p.x);
        let ys = self.0.map(|p| p.y);
        let min = |values: [f32; 4]| values.iter().copied().fold(f32::INFINITY, f32::min);
        let max = |values: [f32; 4]| values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        Rect::new(min(xs), min(ys), max(xs) - min(xs), max(ys) - min(ys))
    }

    pub fn translated(self, dx: f32, dy: f32) -> Self {
        Self(self.0.map(|p| Point { x: p.x + dx, y: p.y + dy }))
    }
}

/// Four-sided inset in pixels: margins, padding, source trim.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Inset {
    #[serde(default)]
    pub top: f32,
    #[serde(default)]
    pub right: f32,
    #[serde(default)]
    pub bottom: f32,
    #[serde(default)]
    pub left: f32,
}

// ------------------------------------------------------------------- color --

/// Straight (non-premultiplied) 8-bit sRGB colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const OPAQUE_BLACK: Self = Self { r: 0, g: 0, b: 0, a: 255 };

    /// Parses `#RGB`, `#RRGGBB` or `#RRGGBBAA`. Case-insensitive.
    pub fn parse_hex(raw: &str) -> Result<Self, ParseError> {
        let digits = raw
            .strip_prefix('#')
            .ok_or_else(|| ParseError::new("Rgba", "must start with '#'"))?;

        let expand = |c: u8| c * 17; // 0xF -> 0xFF
        let nibble = |i: usize| -> Result<u8, ParseError> {
            let byte = digits.as_bytes()[i];
            (byte as char)
                .to_digit(16)
                .map(|d| d as u8)
                .ok_or_else(|| ParseError::new("Rgba", format!("'{}' is not a hex digit", byte as char)))
        };
        let pair = |i: usize| -> Result<u8, ParseError> { Ok(nibble(i)? * 16 + nibble(i + 1)?) };

        match digits.len() {
            3 => Ok(Self { r: expand(nibble(0)?), g: expand(nibble(1)?), b: expand(nibble(2)?), a: 255 }),
            6 => Ok(Self { r: pair(0)?, g: pair(2)?, b: pair(4)?, a: 255 }),
            8 => Ok(Self { r: pair(0)?, g: pair(2)?, b: pair(4)?, a: pair(6)? }),
            other => Err(ParseError::new(
                "Rgba",
                format!("expected 3, 6 or 8 hex digits after '#', found {other}"),
            )),
        }
    }

    /// Round-trips through `parse_hex`. Omits the alpha pair when fully opaque
    /// so documents keep the shorter form authors write.
    pub fn to_hex(self) -> String {
        if self.a == 255 {
            format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
        } else {
            format!("#{:02X}{:02X}{:02X}{:02X}", self.r, self.g, self.b, self.a)
        }
    }
}

/// An opaque colour. Used where alpha would be meaningless — chiefly the
/// backdrop an exported PNG is flattened onto (§5.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const WHITE: Self = Self { r: 255, g: 255, b: 255 };
}

impl fmt::Display for Rgba {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl Serialize for Rgba {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for Rgba {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::parse_hex(&raw).map_err(D::Error::custom)
    }
}

impl JsonSchema for Rgba {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("Rgba")
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "pattern": "^#([0-9a-fA-F]{3}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})$",
            "description": "sRGB colour as #RGB, #RRGGBB or #RRGGBBAA."
        })
    }
}

// --------------------------------------------------------------- dimension --

/// A length: `42`, `"55%"` or `"auto"`.
///
/// `Auto` is the semantic form; layout replaces it with `Px` on write-back, and
/// the inspector expands it on first human touch (§8.2).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dimension {
    Px(f32),
    Percent(f32),
    Auto,
}

impl Dimension {
    /// Resolves against a reference length. `Auto` has no numeric value without
    /// font metrics, so it is the caller's job to have expanded it first.
    pub fn to_px(self, reference: f32) -> Option<f32> {
        match self {
            Self::Px(v) => Some(v),
            Self::Percent(v) => Some(v / 100.0 * reference),
            Self::Auto => None,
        }
    }

    fn parse_str(raw: &str) -> Result<Self, ParseError> {
        if raw == "auto" {
            return Ok(Self::Auto);
        }
        let percent = raw
            .strip_suffix('%')
            .ok_or_else(|| ParseError::new("Dimension", format!("'{raw}' is not a percentage or 'auto'")))?;
        percent
            .parse::<f32>()
            .map(Self::Percent)
            .map_err(|_| ParseError::new("Dimension", format!("'{percent}' is not a number")))
    }
}

impl Serialize for Dimension {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Px(v) => serializer.serialize_f32(*v),
            Self::Percent(v) => serializer.serialize_str(&format!("{v}%")),
            Self::Auto => serializer.serialize_str("auto"),
        }
    }
}

impl<'de> Deserialize<'de> for Dimension {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match serde_json::Value::deserialize(deserializer)? {
            serde_json::Value::Number(n) => n
                .as_f64()
                .map(|v| Self::Px(v as f32))
                .ok_or_else(|| D::Error::custom("dimension number is out of range")),
            serde_json::Value::String(s) => Self::parse_str(&s).map_err(D::Error::custom),
            other => Err(D::Error::custom(format!(
                "expected a number, a percentage or \"auto\", found {other}"
            ))),
        }
    }
}

impl JsonSchema for Dimension {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("Dimension")
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "oneOf": [
                { "type": "number", "description": "Length in pixels." },
                { "type": "string", "pattern": "^(auto|-?[0-9]+(\\.[0-9]+)?%)$" }
            ]
        })
    }
}

// ---------------------------------------------------------------- position --

/// One of the nine named regions of a frame. Also serves as an anchor point.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum NamedRegion {
    TopLeft,
    Top,
    TopRight,
    Left,
    Center,
    Right,
    BottomLeft,
    Bottom,
    BottomRight,
}

impl NamedRegion {
    /// Fractional position within the unit square, ordered x then y.
    ///
    /// Three positions per axis — start, middle, end — so the step is 0.5, not
    /// a third.
    pub fn unit_fractions(self) -> (f32, f32) {
        let fraction = |step: u8| f32::from(step) * 0.5;
        match self {
            Self::TopLeft => (fraction(0), fraction(0)),
            Self::Top => (fraction(1), fraction(0)),
            Self::TopRight => (fraction(2), fraction(0)),
            Self::Left => (fraction(0), fraction(1)),
            Self::Center => (fraction(1), fraction(1)),
            Self::Right => (fraction(2), fraction(1)),
            Self::BottomLeft => (fraction(0), fraction(2)),
            Self::Bottom => (fraction(1), fraction(2)),
            Self::BottomRight => (fraction(2), fraction(2)),
        }
    }

    fn parse_str(raw: &str) -> Option<Self> {
        serde_json::from_value(serde_json::Value::String(raw.to_owned())).ok()
    }
}

/// A pair of lengths written as one CSS-ish string, e.g. `"10% 20%"`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PositionPair {
    pub x: Dimension,
    pub y: Dimension,
}

/// Where something sits. Three authoring forms, one slot.
///
/// `Named` and `Parsed` are semantic; `Xy` is the concrete form they expand to
/// on first drag (§8.2). Keeping all three distinct is what lets a document
/// round-trip without rewriting the author's `"center"` as `{x, y}`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Position {
    Named(NamedRegion),
    Parsed(PositionPair),
    Xy { x: Dimension, y: Dimension },
}

impl Position {
    /// The default for anything that has to sit somewhere and was not told
    /// where — image pan, gradient origin.
    pub fn center() -> Self {
        Self::Named(NamedRegion::Center)
    }
}

impl Serialize for Position {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Named(region) => region.serialize(serializer),
            Self::Parsed(pair) => {
                let render = |d: Dimension| match d {
                    Dimension::Px(v) => format!("{v}"),
                    Dimension::Percent(v) => format!("{v}%"),
                    Dimension::Auto => "auto".to_owned(),
                };
                serializer.serialize_str(&format!("{} {}", render(pair.x), render(pair.y)))
            }
            Self::Xy { x, y } => {
                use serde::ser::SerializeStruct as _;
                let mut out = serializer.serialize_struct("Position", 2)?;
                out.serialize_field("x", x)?;
                out.serialize_field("y", y)?;
                out.end()
            }
        }
    }
}

impl<'de> Deserialize<'de> for Position {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Xy {
            x: Dimension,
            y: Dimension,
        }

        match serde_json::Value::deserialize(deserializer)? {
            serde_json::Value::String(raw) => {
                if let Some(region) = NamedRegion::parse_str(&raw) {
                    return Ok(Self::Named(region));
                }
                let (x, y) = raw
                    .split_once(char::is_whitespace)
                    .ok_or_else(|| D::Error::custom(format!("'{raw}' is not a named region or an 'x y' pair")))?;
                let parse = |part: &str| -> Result<Dimension, D::Error> {
                    serde_json::from_value(serde_json::Value::String(part.trim().to_owned()))
                        .or_else(|_| {
                            part.trim()
                                .parse::<f32>()
                                .map(Dimension::Px)
                                .map_err(|_| D::Error::custom(format!("'{part}' is not a length")))
                        })
                };
                Ok(Self::Parsed(PositionPair { x: parse(x)?, y: parse(y)? }))
            }
            object => {
                let Xy { x, y } = serde_json::from_value(object).map_err(D::Error::custom)?;
                Ok(Self::Xy { x, y })
            }
        }
    }
}

impl JsonSchema for Position {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("Position")
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let dimension = generator.subschema_for::<Dimension>();
        json_schema!({
            "oneOf": [
                generator.subschema_for::<NamedRegion>(),
                { "type": "string", "description": "Two lengths, e.g. \"10% 20%\"." },
                {
                    "type": "object",
                    "properties": { "x": dimension, "y": dimension },
                    "required": ["x", "y"]
                }
            ]
        })
    }
}

// -------------------------------------------------------------------- pose --

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum PosePreset {
    Flat,
    TiltLeft,
    TiltRight,
    IsoLeft,
    IsoRight,
    HeroCrop,
    LeanBack,
    DuoStagger,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PoseAngles {
    /// §8.3's stated range. Declared here rather than in the editor's hints so
    /// the slider and [`Scene::check_invariants`] cannot disagree about what a
    /// legal tilt is — one bound, read by both.
    ///
    /// `extend`, not `range`: these are `Degrees`, and a newtype field emits a
    /// `$ref`. `schemars` drops `range` there **silently** — the annotation
    /// compiles, the bound never reaches the schema, and the slider is
    /// unbounded with nothing to say why. `extend` writes the keywords beside
    /// the reference, where a reader resolving it finds them. The three ranges
    /// differ per axis, so they cannot live on `Degrees` itself.
    #[schemars(extend("minimum" = -45.0, "maximum" = 45.0))]
    pub rotate_y: Degrees,
    #[schemars(extend("minimum" = -30.0, "maximum" = 30.0))]
    pub rotate_x: Degrees,
    #[schemars(extend("minimum" = -180.0, "maximum" = 180.0))]
    pub rotate_z: Degrees,
    /// Focal length in millimetres. Low is dramatic, high is near-orthographic.
    #[schemars(range(min = 500.0, max = 4000.0))]
    pub focal: f32,
}

/// Device orientation: a preset name, or the angles it expands to.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Pose {
    Preset(PosePreset),
    Concrete(PoseAngles),
}

// ------------------------------------------------------------- token refs --

/// A colour: a `@token` reference into `theme.palette`, or a literal.
#[derive(Clone, Debug, PartialEq)]
pub enum ColorRef {
    Token(TokenName),
    Literal(Rgba),
}

/// A font: a `@token` reference into `theme.fonts`, or a literal spec.
#[derive(Clone, Debug, PartialEq)]
pub enum FontRef {
    Token(TokenName),
    Literal(FontSpec),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FontSpec {
    pub family: FamilyName,
    #[serde(default = "FontSpec::default_weight")]
    pub weight: u16,
    #[serde(default)]
    pub italic: bool,
}

impl FontSpec {
    fn default_weight() -> u16 {
        400
    }
}

/// Strips the `@` sigil, or returns `None` for a non-reference string.
fn token_of(raw: &str) -> Option<&str> {
    raw.strip_prefix('@')
}

impl Serialize for ColorRef {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Token(name) => serializer.serialize_str(&format!("@{name}")),
            Self::Literal(color) => color.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for ColorRef {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        match token_of(&raw) {
            Some(name) => TokenName::new(name).map(Self::Token).map_err(D::Error::custom),
            None => Rgba::parse_hex(&raw).map(Self::Literal).map_err(D::Error::custom),
        }
    }
}

impl JsonSchema for ColorRef {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("ColorRef")
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "oneOf": [
                { "type": "string", "pattern": "^@", "description": "Reference into theme.palette." },
                generator.subschema_for::<Rgba>()
            ]
        })
    }
}

impl Serialize for FontRef {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Token(name) => serializer.serialize_str(&format!("@{name}")),
            Self::Literal(spec) => spec.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for FontRef {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match serde_json::Value::deserialize(deserializer)? {
            serde_json::Value::String(raw) => {
                let name = token_of(&raw).ok_or_else(|| {
                    D::Error::custom(format!("'{raw}' is not a '@token' reference"))
                })?;
                TokenName::new(name).map(Self::Token).map_err(D::Error::custom)
            }
            object => serde_json::from_value(object).map(Self::Literal).map_err(D::Error::custom),
        }
    }
}

impl JsonSchema for FontRef {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("FontRef")
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "oneOf": [
                { "type": "string", "pattern": "^@", "description": "Reference into theme.fonts." },
                generator.subschema_for::<FontSpec>()
            ]
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEX_NAVY: &str = "#0B1020";

    fn parse<T: for<'de> Deserialize<'de>>(json: &str) -> T {
        serde_json::from_str(json).expect("fixture should parse")
    }

    #[test]
    fn empty_string_is_not_a_valid_device_id() {
        let result = DeviceId::new("   ");

        assert!(result.is_err());
    }

    #[test]
    fn json_pointer_rejects_a_path_that_does_not_start_with_a_slash() {
        let result = JsonPointer::new("frames/0");

        assert!(result.is_err());
    }

    #[test]
    fn json_pointer_escapes_reserved_characters_in_child_tokens() {
        let root = JsonPointer::new("").unwrap();

        let child = root.child("a/b~c");

        assert_eq!(child.as_str(), "/a~1b~0c");
    }

    #[test]
    fn json_pointer_coverage_respects_segment_boundaries() {
        let frame_one = JsonPointer::new("/frames/1").unwrap();
        let frame_ten = JsonPointer::new("/frames/10").unwrap();

        let covered = frame_one.covers(&frame_ten);

        assert!(!covered, "/frames/1 must not cover /frames/10");
    }

    #[test]
    fn json_pointer_covers_its_own_descendants() {
        let frame = JsonPointer::new("/frames/1").unwrap();
        let caption = JsonPointer::new("/frames/1/caption/text").unwrap();

        let covered = frame.covers(&caption);

        assert!(covered);
    }

    #[test]
    fn short_hex_expands_each_nibble() {
        let color = Rgba::parse_hex("#F0A").unwrap();

        assert_eq!(color, Rgba { r: 0xFF, g: 0x00, b: 0xAA, a: 255 });
    }

    #[test]
    fn hex_with_alpha_round_trips_through_serialization() {
        let color = Rgba { r: 0x0B, g: 0x10, b: 0x20, a: 0x80 };

        let round_tripped = Rgba::parse_hex(&color.to_hex()).unwrap();

        assert_eq!(round_tripped, color);
    }

    #[test]
    fn opaque_colors_serialize_without_an_alpha_pair() {
        let color = Rgba::parse_hex(HEX_NAVY).unwrap();

        let rendered = color.to_hex();

        assert_eq!(rendered, HEX_NAVY);
    }

    #[test]
    fn hex_with_a_non_hex_digit_is_rejected() {
        let result = Rgba::parse_hex("#GGGGGG");

        assert!(result.is_err());
    }

    #[test]
    fn a_bare_number_parses_as_pixels() {
        let dimension: Dimension = parse("42");

        assert_eq!(dimension, Dimension::Px(42.0));
    }

    #[test]
    fn a_percentage_string_parses_as_percent() {
        let dimension: Dimension = parse("\"55%\"");

        assert_eq!(dimension, Dimension::Percent(55.0));
    }

    #[test]
    fn the_auto_keyword_parses_as_auto() {
        let dimension: Dimension = parse("\"auto\"");

        assert_eq!(dimension, Dimension::Auto);
    }

    #[test]
    fn percent_resolves_against_the_reference_length() {
        let dimension = Dimension::Percent(55.0);

        let resolved = dimension.to_px(200.0);

        assert_eq!(resolved, Some(110.0));
    }

    #[test]
    fn auto_has_no_length_without_expansion() {
        let dimension = Dimension::Auto;

        let resolved = dimension.to_px(200.0);

        assert_eq!(resolved, None);
    }

    #[test]
    fn a_named_region_parses_as_the_semantic_form() {
        let position: Position = parse("\"top-left\"");

        assert_eq!(position, Position::Named(NamedRegion::TopLeft));
    }

    #[test]
    fn a_css_ish_pair_parses_as_two_lengths() {
        let position: Position = parse("\"10% 20%\"");

        assert_eq!(
            position,
            Position::Parsed(PositionPair { x: Dimension::Percent(10.0), y: Dimension::Percent(20.0) })
        );
    }

    #[test]
    fn an_xy_object_parses_as_the_concrete_form() {
        let position: Position = parse(r#"{ "x": 40, "y": 120 }"#);

        assert_eq!(position, Position::Xy { x: Dimension::Px(40.0), y: Dimension::Px(120.0) });
    }

    #[test]
    fn named_regions_span_the_unit_square_end_to_end() {
        let corners = (
            NamedRegion::TopLeft.unit_fractions(),
            NamedRegion::Center.unit_fractions(),
            NamedRegion::BottomRight.unit_fractions(),
        );

        assert_eq!(corners, ((0.0, 0.0), (0.5, 0.5), (1.0, 1.0)));
    }

    #[test]
    fn a_named_region_survives_a_serialization_round_trip() {
        let position = Position::Named(NamedRegion::Center);

        let round_tripped: Position = parse(&serde_json::to_string(&position).unwrap());

        assert_eq!(round_tripped, position);
    }

    #[test]
    fn an_at_prefixed_string_parses_as_a_palette_token() {
        let color: ColorRef = parse("\"@accent\"");

        assert_eq!(color, ColorRef::Token(TokenName::new("accent").unwrap()));
    }

    #[test]
    fn a_hex_string_parses_as_a_literal_color() {
        let color: ColorRef = parse("\"#0B1020\"");

        assert_eq!(color, ColorRef::Literal(Rgba::parse_hex(HEX_NAVY).unwrap()));
    }

    #[test]
    fn a_color_token_serializes_back_with_its_sigil() {
        let color = ColorRef::Token(TokenName::new("accent").unwrap());

        let rendered = serde_json::to_string(&color).unwrap();

        assert_eq!(rendered, "\"@accent\"");
    }

    #[test]
    fn a_font_object_parses_as_a_literal_spec() {
        let font: FontRef = parse(r#"{ "family": "Inter", "weight": 700 }"#);

        assert_eq!(
            font,
            FontRef::Literal(FontSpec {
                family: FamilyName::new("Inter").unwrap(),
                weight: 700,
                italic: false,
            })
        );
    }

    #[test]
    fn a_font_spec_without_a_weight_defaults_to_regular() {
        let font: FontSpec = parse(r#"{ "family": "Inter" }"#);

        assert_eq!(font.weight, 400);
    }

    #[test]
    fn a_pose_preset_parses_as_the_semantic_form() {
        let pose: Pose = parse("\"iso-left\"");

        assert_eq!(pose, Pose::Preset(PosePreset::IsoLeft));
    }

    #[test]
    fn pose_angles_parse_as_the_concrete_form() {
        let pose: Pose = parse(r#"{ "rotateY": -22, "rotateX": 6, "rotateZ": 0, "focal": 2000 }"#);

        assert_eq!(
            pose,
            Pose::Concrete(PoseAngles {
                rotate_y: Degrees(-22.0),
                rotate_x: Degrees(6.0),
                rotate_z: Degrees(0.0),
                focal: 2000.0,
            })
        );
    }

    // ------------------------------------------------------------- geometry --

    const FRAME: Rect = Rect { x: 0.0, y: 0.0, w: 100.0, h: 200.0 };

    #[test]
    fn adjacent_rects_that_only_touch_do_not_intersect() {
        let neighbour = Rect::new(100.0, 0.0, 100.0, 200.0);

        assert!(!FRAME.intersects(neighbour), "or both frames would claim the shared column");
    }

    #[test]
    fn overlapping_rects_intersect() {
        assert!(FRAME.intersects(Rect::new(99.0, 0.0, 10.0, 10.0)));
    }

    #[test]
    fn a_point_on_the_far_edge_is_outside() {
        assert!(FRAME.contains(Point { x: 0.0, y: 0.0 }));
        assert!(!FRAME.contains(Point { x: 100.0, y: 0.0 }));
    }

    #[test]
    fn a_union_covers_both_rects() {
        let union = FRAME.union(Rect::new(150.0, -50.0, 10.0, 10.0));

        assert_eq!(union, Rect::new(0.0, -50.0, 160.0, 250.0));
    }

    #[test]
    fn inflating_grows_on_every_side() {
        assert_eq!(FRAME.inflated(10.0), Rect::new(-10.0, -10.0, 120.0, 220.0));
    }

    #[test]
    fn deflating_past_the_middle_collapses_rather_than_inverting() {
        let collapsed = FRAME.inflated(-500.0);

        assert_eq!((collapsed.w, collapsed.h), (0.0, 0.0), "a negative extent has no meaning");
    }

    #[test]
    fn deflating_by_an_inset_removes_each_side_separately() {
        let inset = Inset { top: 10.0, right: 20.0, bottom: 30.0, left: 40.0 };

        assert_eq!(FRAME.deflated(inset), Rect::new(40.0, 10.0, 40.0, 160.0));
    }

    #[test]
    fn a_rects_corners_run_clockwise_from_its_top_left() {
        // The order every producer and consumer relies on: a handle placed on
        // corner 2 is on the same physical corner however the shape is turned.
        assert_eq!(
            Quad::of(FRAME).0,
            [
                Point { x: 0.0, y: 0.0 },
                Point { x: 100.0, y: 0.0 },
                Point { x: 100.0, y: 200.0 },
                Point { x: 0.0, y: 200.0 },
            ]
        );
    }

    #[test]
    fn a_quads_bounds_cover_every_corner_of_a_turned_shape() {
        let turned = Quad([
            Point { x: 50.0, y: 0.0 },
            Point { x: 100.0, y: 50.0 },
            Point { x: 50.0, y: 100.0 },
            Point { x: 0.0, y: 50.0 },
        ]);

        assert_eq!(turned.bounds(), Rect::new(0.0, 0.0, 100.0, 100.0));
    }

    #[test]
    fn a_rects_quad_has_the_rects_own_bounds() {
        assert_eq!(Quad::of(FRAME).bounds(), FRAME);
    }

    #[test]
    fn translating_moves_every_corner() {
        assert_eq!(Quad::of(FRAME).translated(5.0, -5.0), Quad::of(FRAME.translated(5.0, -5.0)));
    }
}
