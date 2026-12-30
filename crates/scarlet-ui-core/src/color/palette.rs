//! Color palette API

use super::{Color, ColorScheme, SemanticColor, SystemColor, SystemColors};

/// The colors that views use, by purpose.
///
/// There is one for light and one for dark surroundings. An application can
/// change any of their colors and give the result to
/// [`ViewExt::palette`](crate::ViewExt::palette) or
/// [`Window::palette`](crate::Window::palette):
///
/// ```rust
/// use scarlet_ui_core::prelude::*;
///
/// let midnight = ColorPalette::dark()
///     .with(SystemColor::WindowBackground, Color::rgb(12, 16, 32))
///     .with(SystemColor::Surface, Color::rgb(24, 30, 54))
///     .with(SystemColor::Primary, Color::rgb(130, 170, 255));
///
/// let content = Text::new("Good evening").palette(midnight);
/// ```
#[derive(Clone, PartialEq, Debug)]
pub struct ColorPalette {
    scheme: ColorScheme,
    semantic: SemanticColor,
    system: SystemColors,
    menu_hover: Color,
    menu_active: Color,
}

impl ColorPalette {
    /// Create a color palette for light scheme
    pub fn light() -> Self {
        Self {
            scheme: ColorScheme::Light,
            semantic: SemanticColor::light(),
            system: SystemColors::light(),
            menu_hover: Color::rgb(0.824, 0.824, 0.839),
            menu_active: Color::rgb(0.706, 0.706, 0.745),
        }
    }

    /// Create a color palette for dark scheme
    pub fn dark() -> Self {
        Self {
            scheme: ColorScheme::Dark,
            semantic: SemanticColor::dark(),
            system: SystemColors::dark(),
            menu_hover: Color::rgb(62u8, 65u8, 74u8),
            menu_active: Color::rgb(78u8, 82u8, 93u8),
        }
    }

    /// The standard palette for a scheme.
    pub fn of(scheme: ColorScheme) -> Self {
        match scheme {
            ColorScheme::Light => Self::light(),
            ColorScheme::Dark => Self::dark(),
        }
    }

    /// The palette around the view that is being described or drawn.
    ///
    /// Call this in the `body` of a component, in the row builder of a list, or
    /// in `RenderObject::paint`. Event callbacks run outside of any view and
    /// get the light palette, so read the colors before.
    pub fn current() -> Self {
        crate::environment::with_palette(Clone::clone)
    }

    /// Draw with this palette around it. For platform backends, which draw
    /// menus outside of any view.
    #[doc(hidden)]
    pub fn draw_with<T>(&self, draw: impl FnOnce() -> T) -> T {
        let around = crate::environment::current();
        let _scope = around.with_palette(self.clone()).enter();
        draw()
    }

    /// Change one color.
    pub fn with(mut self, role: SystemColor, color: Color) -> Self {
        *self.color_mut(role) = color;
        self
    }

    /// The color for a purpose.
    pub fn color(&self, role: SystemColor) -> Color {
        match role {
            SystemColor::Background => self.semantic.background,
            SystemColor::BackgroundSecondary => self.semantic.background_secondary,
            SystemColor::BackgroundTertiary => self.semantic.background_tertiary,
            SystemColor::Text => self.semantic.text,
            SystemColor::TextSecondary => self.semantic.text_secondary,
            SystemColor::TextTertiary => self.semantic.text_tertiary,
            SystemColor::TextInverse => self.semantic.text_inverse,
            SystemColor::Primary => self.semantic.primary,
            SystemColor::PrimaryLight => self.semantic.primary_light,
            SystemColor::PrimaryDark => self.semantic.primary_dark,
            SystemColor::Secondary => self.semantic.secondary,
            SystemColor::Accent => self.semantic.accent,
            SystemColor::AccentHighlight => self.semantic.accent_highlight,
            SystemColor::Success => self.semantic.success,
            SystemColor::Error => self.semantic.error,
            SystemColor::Warning => self.semantic.warning,
            SystemColor::Info => self.semantic.info,
            SystemColor::Border => self.semantic.border,
            SystemColor::Divider => self.semantic.divider,
            SystemColor::Surface => self.semantic.surface,
            SystemColor::SurfaceVariant => self.semantic.surface_variant,
            SystemColor::ButtonBackground => self.semantic.button_background,
            SystemColor::HeaderButtonHover => self.semantic.header_button_hover,
            SystemColor::HeaderButtonPressed => self.semantic.header_button_pressed,
            SystemColor::MenuHover => self.menu_hover,
            SystemColor::MenuActive => self.menu_active,
            SystemColor::Overlay => self.semantic.overlay,
            SystemColor::Shadow => self.semantic.shadow,
            SystemColor::WindowBackground => self.semantic.window_background,
            SystemColor::WindowBorder => self.semantic.window_border,
            SystemColor::WindowTitlebarBackground => self.semantic.window_titlebar_background,
            SystemColor::WindowTitlebarTextActive => self.semantic.window_titlebar_text_active,
            SystemColor::WindowTitlebarTextInactive => self.semantic.window_titlebar_text_inactive,
            SystemColor::WindowTitlebarBorder => self.semantic.window_titlebar_border,
            SystemColor::WindowShadow => self.semantic.window_shadow,
            SystemColor::Gray => self.system.gray.base,
            SystemColor::Blue => self.system.blue.base,
            SystemColor::Green => self.system.green.base,
            SystemColor::Orange => self.system.orange.base,
            SystemColor::Pink => self.system.pink.base,
            SystemColor::Purple => self.system.purple.base,
            SystemColor::Red => self.system.red.base,
            SystemColor::Yellow => self.system.yellow.base,
        }
    }

    fn color_mut(&mut self, role: SystemColor) -> &mut Color {
        match role {
            SystemColor::Background => &mut self.semantic.background,
            SystemColor::BackgroundSecondary => &mut self.semantic.background_secondary,
            SystemColor::BackgroundTertiary => &mut self.semantic.background_tertiary,
            SystemColor::Text => &mut self.semantic.text,
            SystemColor::TextSecondary => &mut self.semantic.text_secondary,
            SystemColor::TextTertiary => &mut self.semantic.text_tertiary,
            SystemColor::TextInverse => &mut self.semantic.text_inverse,
            SystemColor::Primary => &mut self.semantic.primary,
            SystemColor::PrimaryLight => &mut self.semantic.primary_light,
            SystemColor::PrimaryDark => &mut self.semantic.primary_dark,
            SystemColor::Secondary => &mut self.semantic.secondary,
            SystemColor::Accent => &mut self.semantic.accent,
            SystemColor::AccentHighlight => &mut self.semantic.accent_highlight,
            SystemColor::Success => &mut self.semantic.success,
            SystemColor::Error => &mut self.semantic.error,
            SystemColor::Warning => &mut self.semantic.warning,
            SystemColor::Info => &mut self.semantic.info,
            SystemColor::Border => &mut self.semantic.border,
            SystemColor::Divider => &mut self.semantic.divider,
            SystemColor::Surface => &mut self.semantic.surface,
            SystemColor::SurfaceVariant => &mut self.semantic.surface_variant,
            SystemColor::ButtonBackground => &mut self.semantic.button_background,
            SystemColor::HeaderButtonHover => &mut self.semantic.header_button_hover,
            SystemColor::HeaderButtonPressed => &mut self.semantic.header_button_pressed,
            SystemColor::MenuHover => &mut self.menu_hover,
            SystemColor::MenuActive => &mut self.menu_active,
            SystemColor::Overlay => &mut self.semantic.overlay,
            SystemColor::Shadow => &mut self.semantic.shadow,
            SystemColor::WindowBackground => &mut self.semantic.window_background,
            SystemColor::WindowBorder => &mut self.semantic.window_border,
            SystemColor::WindowTitlebarBackground => &mut self.semantic.window_titlebar_background,
            SystemColor::WindowTitlebarTextActive => &mut self.semantic.window_titlebar_text_active,
            SystemColor::WindowTitlebarTextInactive => {
                &mut self.semantic.window_titlebar_text_inactive
            }
            SystemColor::WindowTitlebarBorder => &mut self.semantic.window_titlebar_border,
            SystemColor::WindowShadow => &mut self.semantic.window_shadow,
            SystemColor::Gray => &mut self.system.gray.base,
            SystemColor::Blue => &mut self.system.blue.base,
            SystemColor::Green => &mut self.system.green.base,
            SystemColor::Orange => &mut self.system.orange.base,
            SystemColor::Pink => &mut self.system.pink.base,
            SystemColor::Purple => &mut self.system.purple.base,
            SystemColor::Red => &mut self.system.red.base,
            SystemColor::Yellow => &mut self.system.yellow.base,
        }
    }

    /// Get the current color scheme
    pub fn scheme(&self) -> ColorScheme {
        self.scheme
    }

    // Semantic color accessors

    /// Main background color
    pub fn background(&self) -> crate::Color {
        self.semantic.background
    }

    /// Secondary background color
    pub fn background_secondary(&self) -> crate::Color {
        self.semantic.background_secondary
    }

    /// Tertiary background color
    pub fn background_tertiary(&self) -> crate::Color {
        self.semantic.background_tertiary
    }

    /// Primary text color
    pub fn text(&self) -> crate::Color {
        self.semantic.text
    }

    /// Primary text color (Apple-style naming)
    pub fn text_primary(&self) -> crate::Color {
        self.semantic.text
    }

    /// Secondary text color
    pub fn text_secondary(&self) -> crate::Color {
        self.semantic.text_secondary
    }

    /// Tertiary text color (disabled)
    pub fn text_tertiary(&self) -> crate::Color {
        self.semantic.text_tertiary
    }

    /// Inverse text color
    pub fn text_inverse(&self) -> crate::Color {
        self.semantic.text_inverse
    }

    /// Primary brand color
    pub fn primary(&self) -> crate::Color {
        self.semantic.primary
    }

    /// Light variant of primary
    pub fn primary_light(&self) -> crate::Color {
        self.semantic.primary_light
    }

    /// Dark variant of primary
    pub fn primary_dark(&self) -> crate::Color {
        self.semantic.primary_dark
    }

    /// Secondary brand color
    pub fn secondary(&self) -> crate::Color {
        self.semantic.secondary
    }

    /// Accent color
    pub fn accent(&self) -> crate::Color {
        self.semantic.accent
    }

    /// Accent highlight color
    pub fn accent_highlight(&self) -> crate::Color {
        self.semantic.accent_highlight
    }

    /// Success color
    pub fn success(&self) -> crate::Color {
        self.semantic.success
    }

    /// Error color
    pub fn error(&self) -> crate::Color {
        self.semantic.error
    }

    /// Warning color
    pub fn warning(&self) -> crate::Color {
        self.semantic.warning
    }

    /// Info color
    pub fn info(&self) -> crate::Color {
        self.semantic.info
    }

    /// Border color
    pub fn border(&self) -> crate::Color {
        self.semantic.border
    }

    /// Divider color
    pub fn divider(&self) -> crate::Color {
        self.semantic.divider
    }

    /// Surface color
    pub fn surface(&self) -> crate::Color {
        self.semantic.surface
    }

    /// Surface variant color
    pub fn surface_variant(&self) -> crate::Color {
        self.semantic.surface_variant
    }

    /// Button background color
    pub fn button_background(&self) -> crate::Color {
        self.semantic.button_background
    }

    /// Subtle semantic surface shown while a header button is hovered.
    ///
    /// # Returns
    ///
    /// The current palette's header-button hover color.
    pub fn header_button_hover(&self) -> crate::Color {
        self.semantic.header_button_hover
    }

    /// Stronger semantic surface shown while a header button is pressed.
    ///
    /// # Returns
    ///
    /// The current palette's header-button pressed color.
    pub fn header_button_pressed(&self) -> crate::Color {
        self.semantic.header_button_pressed
    }

    /// Overlay color
    pub fn overlay(&self) -> crate::Color {
        self.semantic.overlay
    }

    /// Shadow color
    pub fn shadow(&self) -> crate::Color {
        self.semantic.shadow
    }

    // Window color accessors

    /// Window background color
    pub fn window_background(&self) -> crate::Color {
        self.semantic.window_background
    }

    /// Window border color
    pub fn window_border(&self) -> crate::Color {
        self.semantic.window_border
    }

    /// Window titlebar background (active)
    pub fn window_titlebar_background(&self) -> crate::Color {
        self.semantic.window_titlebar_background
    }

    /// Window titlebar text (active window)
    pub fn window_titlebar_text_active(&self) -> crate::Color {
        self.semantic.window_titlebar_text_active
    }

    /// Window titlebar text (inactive window)
    pub fn window_titlebar_text_inactive(&self) -> crate::Color {
        self.semantic.window_titlebar_text_inactive
    }

    /// Window titlebar border
    pub fn window_titlebar_border(&self) -> crate::Color {
        self.semantic.window_titlebar_border
    }

    /// Window shadow color
    pub fn window_shadow(&self) -> crate::Color {
        self.semantic.window_shadow
    }

    // System color accessors

    /// Get system gray colors
    pub fn gray(&self) -> &GrayColors {
        &self.system.gray
    }

    /// Get system blue colors
    pub fn blue(&self) -> &BlueColors {
        &self.system.blue
    }

    /// Get system green colors
    pub fn green(&self) -> &GreenColors {
        &self.system.green
    }

    /// Get system orange colors
    pub fn orange(&self) -> &OrangeColors {
        &self.system.orange
    }

    /// Get system pink colors
    pub fn pink(&self) -> &PinkColors {
        &self.system.pink
    }

    /// Get system purple colors
    pub fn purple(&self) -> &PurpleColors {
        &self.system.purple
    }

    /// Get system red colors
    pub fn red(&self) -> &RedColors {
        &self.system.red
    }

    /// Get system yellow colors
    pub fn yellow(&self) -> &YellowColors {
        &self.system.yellow
    }

    // Menu color accessors

    /// Menu hover color
    pub fn menu_hover(&self) -> crate::Color {
        self.menu_hover
    }

    /// Menu active color (pressed)
    pub fn menu_active(&self) -> crate::Color {
        self.menu_active
    }
}

impl Default for ColorPalette {
    fn default() -> Self {
        Self::light()
    }
}

// Re-export system color types
pub use super::system::{
    BlueColors, GrayColors, GreenColors, OrangeColors, PinkColors, PurpleColors, RedColors,
    YellowColors,
};
