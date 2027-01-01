//! Typed icons, sizing, styling, and renderer-independent mask caching.
//!
//! Icon geometry comes from the separate `scarlet-ui-icons-tabler` asset
//! crate. This module owns the app-facing API and converts vector commands to
//! reusable alpha masks without baking theme colors into the cache.

pub(crate) mod raster;

pub(crate) use raster::rasterize_icon;
pub use scarlet_ui_icons_tabler::{ALL_ICONS, Icon};

const TABLER_VIEWBOX_SIZE: f32 = 24.0;
const DEFAULT_STROKE_WIDTH_MILLI: u16 = 1_500;

/// Semantic stroke weights for outline icons.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum IconWeight {
    /// Light 1.0-unit strokes.
    Thin,
    /// Standard 1.5-unit strokes.
    #[default]
    Normal,
    /// Emphasized 2.0-unit strokes.
    Bold,
}

impl IconWeight {
    /// Return this weight's stroke width in Tabler view-box units.
    ///
    /// # Returns
    ///
    /// `1.0`, `1.5`, or `2.0` for thin, normal, and bold respectively.
    pub const fn stroke_width(self) -> f32 {
        match self {
            Self::Thin => 1.0,
            Self::Normal => 1.5,
            Self::Bold => 2.0,
        }
    }
}

/// Vector treatment selected for an icon.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum IconFill {
    /// Draw the icon as stroked paths.
    #[default]
    Outline,
    /// Use the official Tabler filled vector when one exists.
    Filled,
}

/// Standard logical sizes for Scarlet UI icons.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum IconSize {
    /// Compact controls and dense rows, 16 logical pixels.
    Small,
    /// Standard controls and header bars, 20 logical pixels.
    Medium,
    /// Prominent controls, 32 logical pixels.
    Large,
    /// File grids and large affordances, 48 logical pixels.
    ExtraLarge,
    /// Explicit logical pixel size.
    Pixels(u16),
}

impl IconSize {
    /// Return the logical pixel size represented by this value.
    ///
    /// # Returns
    ///
    /// The square side length in logical pixels.
    pub const fn logical_pixels(self) -> u16 {
        match self {
            Self::Small => 16,
            Self::Medium => 20,
            Self::Large => 32,
            Self::ExtraLarge => 48,
            Self::Pixels(pixels) => pixels,
        }
    }
}

impl Default for IconSize {
    fn default() -> Self {
        Self::Medium
    }
}

/// Rendering style for a Tabler icon.
///
/// Stroke width is stored in thousandths of a Tabler view-box unit so style
/// values remain deterministic cache keys without floating-point equality.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct IconStyle {
    fill: IconFill,
    stroke_width_milli: u16,
    notch: Notch,
}

/// The part of an icon that is left out for a badge on its right side: all
/// from a half circle on. As a part of the mask it is right on every background
/// and is drawn only once. In thousandths of a view-box unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Notch {
    left: i32,
    middle: i32,
    /// Zero for none.
    radius: i32,
}

impl Notch {
    const NONE: Self = Self {
        left: 0,
        middle: 0,
        radius: 0,
    };
}

impl IconStyle {
    /// Create the standard Tabler outline style.
    ///
    /// # Returns
    ///
    /// A style with Scarlet UI's 1.5-unit default stroke width.
    pub const fn outline() -> Self {
        Self {
            fill: IconFill::Outline,
            stroke_width_milli: DEFAULT_STROKE_WIDTH_MILLI,
            notch: Notch::NONE,
        }
    }

    /// Create the standard Tabler filled style.
    ///
    /// Icons without an official filled vector fall back to the normal outline.
    ///
    /// # Returns
    ///
    /// A filled style with normal fallback stroke weight.
    pub const fn filled() -> Self {
        Self {
            fill: IconFill::Filled,
            stroke_width_milli: DEFAULT_STROKE_WIDTH_MILLI,
            notch: Notch::NONE,
        }
    }

    /// Select outline or filled vector treatment.
    ///
    /// # Arguments
    ///
    /// * `fill` - Requested vector treatment.
    ///
    /// # Returns
    ///
    /// The updated style.
    pub const fn fill(mut self, fill: IconFill) -> Self {
        self.fill = fill;
        self
    }

    /// Select a semantic outline stroke weight.
    ///
    /// The weight remains available as the fallback when a requested filled
    /// variant does not exist upstream.
    ///
    /// # Arguments
    ///
    /// * `weight` - Thin, normal, or bold stroke weight.
    ///
    /// # Returns
    ///
    /// The updated style.
    pub fn weight(self, weight: IconWeight) -> Self {
        self.stroke_width(weight.stroke_width())
    }

    /// Set the stroke width in Tabler's 24×24 coordinate system.
    ///
    /// Values are clamped to 0.25–6.0 units.
    ///
    /// # Arguments
    ///
    /// * `width` - Requested stroke width in view-box units.
    ///
    /// # Returns
    ///
    /// The updated style.
    pub fn stroke_width(mut self, width: f32) -> Self {
        let width = if width.is_finite() { width } else { 1.5 };
        self.stroke_width_milli = libm::roundf(width.clamp(0.25, 6.0) * 1_000.0) as u16;
        self
    }

    /// Return the stroke width in Tabler view-box units.
    ///
    /// # Returns
    ///
    /// Stroke width as a floating-point value.
    pub fn get_stroke_width(self) -> f32 {
        self.stroke_width_milli as f32 / 1_000.0
    }

    /// Leave out what is right of a half circle that ends at `left` and has its
    /// middle at `middle`, all as parts of the size of the icon.
    pub(crate) fn with_notch(mut self, left: f32, middle: f32, radius: f32) -> Self {
        let units = |part: f32| libm::roundf(part * TABLER_VIEWBOX_SIZE * 1_000.0) as i32;
        self.notch = Notch {
            left: units(left),
            middle: units(middle),
            radius: units(radius),
        };
        self
    }

    /// Return the selected vector treatment.
    ///
    /// # Returns
    ///
    /// Outline or filled treatment.
    pub const fn get_fill(self) -> IconFill {
        self.fill
    }
}

impl Default for IconStyle {
    fn default() -> Self {
        Self::outline()
    }
}
