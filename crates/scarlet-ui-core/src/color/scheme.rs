//! Color scheme enumeration

/// Whether colors are chosen for light or for dark surroundings.
///
/// Set it with [`ViewExt::color_scheme`](crate::ViewExt::color_scheme) or
/// [`Window::color_scheme`](crate::Window::color_scheme). It is light unless
/// something sets it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum ColorScheme {
    /// Light color scheme (default)
    Light,
    /// Dark color scheme
    Dark,
}

impl Default for ColorScheme {
    fn default() -> Self {
        Self::Light
    }
}

impl ColorScheme {
    /// The scheme of the view that is being described or drawn. The remarks on
    /// [`ColorPalette::current`](super::ColorPalette::current) apply.
    pub fn current() -> Self {
        crate::environment::with_palette(|palette| palette.scheme())
    }
}
