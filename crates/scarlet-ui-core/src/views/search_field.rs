use crate::element::{ComponentElement, Element};
use crate::state::Binding;
use crate::view::View;
use crate::views::TextField;
use alloc::boxed::Box;
use alloc::string::String;
use core::any::Any;

/// Type what to look for.
///
/// ```rust
/// use scarlet_ui_core::prelude::*;
///
/// let query = State::new(StateId::new(1), String::new());
/// let view = SearchField::new(query).placeholder("Search songs");
/// ```
///
/// It is a text field with a magnifying glass, and with a button that clears it
/// when there is text. Escape does the same.
#[derive(Clone)]
pub struct SearchField(TextField);

impl SearchField {
    pub fn new(text: impl Into<Binding<String>>) -> Self {
        Self(TextField::new(text).search())
    }

    /// Set placeholder text shown while there is nothing to look for.
    pub fn placeholder(self, placeholder: impl Into<String>) -> Self {
        Self(self.0.placeholder(placeholder))
    }

    /// What assistive technology calls the button that clears the field,
    /// "Clear" unless set.
    pub fn clear_label(self, label: impl Into<String>) -> Self {
        Self(self.0.clear_label(label.into()))
    }

    /// Called when Enter is pressed.
    pub fn on_submit(self, callback: impl Fn() + 'static) -> Self {
        Self(self.0.on_submit(callback))
    }

    /// Set whether the field has the keyboard focus when it appears. To know or
    /// move the focus later, use [`ViewExt::focused`](crate::view::ViewExt::focused).
    pub fn autofocus(self, autofocus: bool) -> Self {
        Self(self.0.autofocus(autofocus))
    }

    pub fn enabled(self, enabled: bool) -> Self {
        Self(self.0.enabled(enabled))
    }
}

impl View for SearchField {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |view| {
            Box::new(view.0.clone())
        }))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
