use super::LayoutConstraints;

/// How many different spaces a layout of the parent offered an element.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Offers {
    None,
    One,
    Several,
}

impl Offers {
    pub fn with(self, last: Option<LayoutConstraints>, offered: LayoutConstraints) -> Self {
        match self {
            Self::None => Self::One,
            Self::One if last == Some(offered) => Self::One,
            _ => Self::Several,
        }
    }
}
