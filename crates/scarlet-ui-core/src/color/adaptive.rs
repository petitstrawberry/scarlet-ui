//! Colors that follow the palette of the place they are shown in.

use super::{Color, ColorPalette, ColorScheme};

/// A color of the [`ColorPalette`], named by its purpose.
///
/// Views that take a color accept this too. They show the color that the
/// palette around them has for it, and change with the palette:
///
/// ```rust
/// use scarlet_ui_core::prelude::*;
///
/// let note = Text::new("Saved a minute ago").color(SystemColor::TextSecondary);
/// let mark = Rectangle::new().fill(SystemColor::Blue);
/// let faint = Rectangle::new().fill(SystemColor::Blue.with_opacity(0.2));
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SystemColor {
    /// What the main content is on.
    Background,
    /// Bars, sidebars and other structure.
    BackgroundSecondary,
    /// Grouped regions.
    BackgroundTertiary,
    /// Text that matters.
    Text,
    /// Text that supports other text.
    TextSecondary,
    /// Text that is disabled or not essential.
    TextTertiary,
    /// Text on a background that contrasts with the palette.
    TextInverse,
    /// The color of the brand, which marks selections and values. Changed by
    /// [`ViewExt::tint`](crate::ViewExt::tint).
    Primary,
    /// A lighter variant of [`Primary`](Self::Primary).
    PrimaryLight,
    /// A darker variant of [`Primary`](Self::Primary).
    PrimaryDark,
    /// A second color next to [`Primary`](Self::Primary).
    Secondary,
    /// A color that draws attention.
    Accent,
    /// A lighter variant of [`Accent`](Self::Accent).
    AccentHighlight,
    /// Something went well.
    Success,
    /// Something went wrong.
    Error,
    /// Something needs care.
    Warning,
    /// Something to know.
    Info,
    /// The edges of controls.
    Border,
    /// Lines between parts.
    Divider,
    /// Panels, menus and other raised content.
    Surface,
    /// A surface that differs from the one around it.
    SurfaceVariant,
    /// The face of buttons and fields.
    ButtonBackground,
    /// A button of a header under the pointer.
    HeaderButtonHover,
    /// A pressed button of a header.
    HeaderButtonPressed,
    /// An item of a menu under the pointer.
    MenuHover,
    /// A pressed item of a menu.
    MenuActive,
    /// What dims the content behind a sheet or an alert.
    Overlay,
    /// Shadows of controls and panels.
    Shadow,
    /// The background of windows.
    WindowBackground,
    /// The edge of windows that draw their own.
    WindowBorder,
    /// The background of title bars.
    WindowTitlebarBackground,
    /// The title of the active window.
    WindowTitlebarTextActive,
    /// The title of other windows.
    WindowTitlebarTextInactive,
    /// The edge of title bars.
    WindowTitlebarBorder,
    /// The shadow of windows.
    WindowShadow,
    /// Gray.
    Gray,
    /// Blue.
    Blue,
    /// Green.
    Green,
    /// Orange.
    Orange,
    /// Pink.
    Pink,
    /// Purple.
    Purple,
    /// Red.
    Red,
    /// Yellow.
    Yellow,
}

impl SystemColor {
    /// The same color with another opacity, from 0 to 1.
    pub const fn with_opacity(self, opacity: f32) -> AdaptiveColor {
        AdaptiveColor {
            source: Source::System(self),
            opacity: Some(opacity),
        }
    }

    /// The color that a palette has for this purpose.
    pub fn resolve(self, palette: &ColorPalette) -> Color {
        palette.color(self)
    }
}

/// A color that can depend on the palette around the view that shows it.
///
/// Views take one wherever they take a color. A [`Color`] is the same
/// everywhere, a [`SystemColor`] follows the palette, and [`new`](Self::new)
/// makes one with a value of its own for light and dark surroundings:
///
/// ```rust
/// use scarlet_ui_core::prelude::*;
///
/// let brand = AdaptiveColor::new(Color::rgb(0, 90, 160), Color::rgb(110, 180, 255));
/// let title = Text::new("Harbor").color(brand);
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AdaptiveColor {
    source: Source,
    opacity: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Source {
    Fixed(Color),
    System(SystemColor),
    Schemes { light: Color, dark: Color },
}

impl AdaptiveColor {
    /// A color with one value for light and one for dark surroundings.
    pub const fn new(light: Color, dark: Color) -> Self {
        Self {
            source: Source::Schemes { light, dark },
            opacity: None,
        }
    }

    /// The same color with another opacity, from 0 to 1.
    pub const fn with_opacity(mut self, opacity: f32) -> Self {
        self.opacity = Some(opacity);
        self
    }

    /// The color to show with a palette.
    pub fn resolve(self, palette: &ColorPalette) -> Color {
        self.resolve_with(|color| color(palette))
    }

    /// The color to show in the view that is being described or drawn. See
    /// [`ColorPalette::current`].
    pub fn current(self) -> Color {
        self.resolve_with(|color| crate::environment::with_palette(color))
    }

    fn resolve_with(self, with: impl FnOnce(&dyn Fn(&ColorPalette) -> Color) -> Color) -> Color {
        let color = match self.source {
            Source::Fixed(color) => color,
            Source::System(role) => with(&|palette| palette.color(role)),
            Source::Schemes { light, dark } => with(&|palette| match palette.scheme() {
                ColorScheme::Light => light,
                ColorScheme::Dark => dark,
            }),
        };
        self.opacity
            .map_or(color, |opacity| color.with_opacity(opacity))
    }
}

impl From<Color> for AdaptiveColor {
    fn from(color: Color) -> Self {
        Self {
            source: Source::Fixed(color),
            opacity: None,
        }
    }
}

impl From<SystemColor> for AdaptiveColor {
    fn from(color: SystemColor) -> Self {
        Self {
            source: Source::System(color),
            opacity: None,
        }
    }
}
