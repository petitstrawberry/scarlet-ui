//! Text field View - editable single-line text input.
//!
//! TextField shares the TextView document, selection, layout, IME, and paint
//! primitives, while keeping single-line submit behavior.

use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::sync::Arc;
use core::any::Any;

use unicode_segmentation::UnicodeSegmentation;

use crate::color::{AdaptiveColor, Color, ColorPalette, SystemColor};
use crate::element::{
    Element, ElementRenderObject, LayoutConstraints, RenderElement, TextInputElementState,
};
use crate::event::{FocusEvent, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent};
use crate::geometry::{Point, Rect, Size};
use crate::graphics;
use crate::renderer::PaintContext;
use crate::state::{Binding, Listenable, State};
use crate::view::View;
use crate::views::style::Glass;
use crate::{Icon, IconStyle};

use super::editing::{self, History, Reach, Revert};
use super::number_field::NumberText;
use super::style;
use super::text_view::paint;
use super::text_view::{
    EditDelta, TextDocument, TextPosition, TextSelection, TextViewLayout, TextViewScroll, WrapMode,
};

/// Single-line editable text input.
#[derive(Clone)]
pub struct TextField {
    text: State<String>,
    placeholder: String,
    on_submit: Option<Arc<dyn Fn() + 'static>>,
    on_cancel: Option<Arc<dyn Fn() + 'static>>,
    on_empty: Option<Arc<dyn Fn() + 'static>>,
    blur_on_submit: bool,
    blur_on_empty: bool,
    autofocus: bool,
    automatic_software_keyboard: bool,
    background_color: AdaptiveColor,
    material: Option<Glass>,
    border_color: AdaptiveColor,
    focused_border_color: AdaptiveColor,
    custom_focus_color: bool,
    text_color: AdaptiveColor,
    placeholder_color: AdaptiveColor,
    /// Behind selected text; `None` derives it from the background.
    selection_color: Option<AdaptiveColor>,
    font_size: f32,
    padding: Option<f32>,
    enabled: bool,
    secure: bool,
    /// The label of the button of a search field.
    clear_label: Option<String>,
    number: Option<Rc<dyn NumberText>>,
}

/// Room for the magnifying glass and the button of a search field.
const SEARCH_ICON: f32 = 18.0;
const CLEAR: f32 = 22.0;

impl TextField {
    /// Create a new text field bound to the supplied text state.
    pub fn new(text: impl Into<Binding<String>>) -> Self {
        let text = text.into().into_state();
        Self {
            text,
            placeholder: String::new(),
            on_submit: None,
            on_cancel: None,
            on_empty: None,
            blur_on_submit: false,
            blur_on_empty: false,
            autofocus: false,
            automatic_software_keyboard: true,
            background_color: SystemColor::Background.into(),
            material: Some(Glass::Editing),
            border_color: SystemColor::Border.into(),
            focused_border_color: SystemColor::Primary.into(),
            custom_focus_color: false,
            text_color: SystemColor::Text.into(),
            placeholder_color: SystemColor::TextSecondary.into(),
            selection_color: None,
            font_size: style::CONTROL_FONT_SIZE,
            padding: None,
            enabled: true,
            secure: false,
            clear_label: None,
            number: None,
        }
    }

    pub(super) fn search(self) -> Self {
        self.clear_label("Clear".into())
    }

    pub(super) fn clear_label(mut self, label: String) -> Self {
        self.clear_label = Some(label);
        self
    }

    /// Edit a number instead of the text.
    pub(super) fn number(mut self, number: Rc<dyn NumberText>) -> Self {
        self.number = Some(number);
        self
    }

    /// What the field stands for, which a number may be written differently from.
    fn source(&self) -> String {
        match &self.number {
            Some(number) => number.text(),
            None => self.text.get(),
        }
    }

    pub(crate) fn edits_number(&self) -> bool {
        self.number.is_some()
    }

    /// Hand on what was edited.
    fn store(&self, object: &mut TextFieldRenderObject) {
        let text = object.text_document.as_str().into_owned();
        match &self.number {
            Some(number) => {
                number.edit(&text);
                object.source = number.text();
            }
            None => self.text.set(text),
        }
    }

    /// The label and the place of the button that clears a search field.
    pub(crate) fn clear_button(&self, object: &TextFieldRenderObject) -> Option<(&str, Rect)> {
        let label = self.clear_label.as_deref()?;
        Some((label, object.clear_rect()?))
    }

    pub(crate) fn clear(&self, object: &mut TextFieldRenderObject) {
        object.clear_preedit();
        let len = object.text_document.len();
        delete_range(self, object, 0..len);
    }

    /// Whether the object shows what the field stands for now.
    fn is_current(&self, object: &TextFieldRenderObject) -> bool {
        let source = self.source();
        match &self.number {
            Some(_) if object.focused => source == object.source,
            _ => source == object.text_document.as_str().as_ref(),
        }
    }

    pub(crate) fn is_search(&self) -> bool {
        self.clear_label.is_some()
    }

    /// Override the default editing backdrop material without changing input or layout.
    pub fn material(mut self, material: style::GlassMaterial) -> Self {
        self.material = Some(material.into());
        self
    }

    /// Show a dot for every character, for a password.
    ///
    /// The text can be pasted, but not copied, and neither input methods nor
    /// assistive technology get to know it.
    pub fn secure(mut self, secure: bool) -> Self {
        self.secure = secure;
        self
    }

    pub(crate) fn is_secure(&self) -> bool {
        self.secure
    }

    /// Enable editing, or display a non-interactive disabled field.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub(crate) fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub(crate) fn disable(&mut self) {
        self.enabled = false;
    }

    /// Control automatic software keyboard presentation while preserving editing and IME.
    pub fn automatic_software_keyboard(mut self, automatic: bool) -> Self {
        self.automatic_software_keyboard = automatic;
        self
    }

    /// Set placeholder text shown while the value is empty.
    pub fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    /// Set whether Enter should remove focus after submitting.
    pub fn blur_on_submit(mut self, blur: bool) -> Self {
        self.blur_on_submit = blur;
        self
    }

    /// Set whether a deletion that leaves the field empty removes keyboard focus.
    ///
    /// Defaults to `false`, so the user can continue typing after clearing the
    /// field. Applies to Backspace, Delete, and IME surrounding-text deletion,
    /// including deletion attempts on an already empty field. The `on_empty`
    /// callback is invoked independently of this setting.
    ///
    /// # Arguments
    ///
    /// * `blur` - Whether to remove focus when deletion leaves no text.
    ///
    /// # Returns
    ///
    /// The updated text field.
    pub fn blur_on_empty(mut self, blur: bool) -> Self {
        self.blur_on_empty = blur;
        self
    }

    /// Set the callback invoked when Enter is pressed while focused.
    pub fn on_submit(mut self, callback: impl Fn() + 'static) -> Self {
        self.on_submit = Some(Arc::new(callback));
        self
    }

    /// Set the callback invoked when Escape is pressed while focused.
    pub fn on_cancel(mut self, callback: impl Fn() + 'static) -> Self {
        self.on_cancel = Some(Arc::new(callback));
        self
    }

    pub(crate) fn has_cancel_callback(&self) -> bool {
        self.on_cancel.is_some() || (self.is_search() && !self.text.get().is_empty())
    }

    /// Set the callback invoked when editing removes all text.
    ///
    /// This also runs when deletion is attempted on an already empty field.
    /// Registering a callback does not enable automatic focus removal; use
    /// [`Self::blur_on_empty`] to opt into that behavior.
    pub fn on_empty(mut self, callback: impl Fn() + 'static) -> Self {
        self.on_empty = Some(Arc::new(callback));
        self
    }

    /// Set whether this field receives keyboard focus when its element is created.
    ///
    /// [`ViewExt::initial_focus`](crate::view::ViewExt::initial_focus) does this for
    /// every control, scrolls to it and opens the software keyboard. To know or
    /// move the focus later, use [`ViewExt::focused`](crate::view::ViewExt::focused).
    pub fn autofocus(mut self, autofocus: bool) -> Self {
        self.autofocus = autofocus;
        self
    }

    /// Set the font size.
    pub fn font_size(mut self, size: f32) -> Self {
        self.font_size = size;
        self
    }

    /// Set the padding.
    pub fn padding(mut self, padding: f32) -> Self {
        self.padding = Some(padding);
        self
    }

    /// Set the text field background color, opting out of default glass.
    ///
    /// # Arguments
    ///
    /// * `color` - Background color used to fill the text field.
    ///
    /// # Returns
    ///
    /// The updated text field.
    pub fn background_color(mut self, color: impl Into<AdaptiveColor>) -> Self {
        self.background_color = color.into();
        self.material = None;
        self
    }

    /// Set the unfocused border color, opting out of default glass.
    ///
    /// # Arguments
    ///
    /// * `color` - Border color used while the text field is not focused.
    ///
    /// # Returns
    ///
    /// The updated text field.
    pub fn border_color(mut self, color: impl Into<AdaptiveColor>) -> Self {
        self.border_color = color.into();
        self.material = None;
        self
    }

    /// Set the focused border color, opting out of default glass.
    ///
    /// # Arguments
    ///
    /// * `color` - Border color used while the text field has keyboard focus.
    ///
    /// # Returns
    ///
    /// The updated text field.
    pub fn focused_border_color(mut self, color: impl Into<AdaptiveColor>) -> Self {
        self.focused_border_color = color.into();
        self.custom_focus_color = true;
        self.material = None;
        self
    }

    /// Set the main text color.
    ///
    /// # Arguments
    ///
    /// * `color` - Color used for entered text and the caret marker.
    ///
    /// # Returns
    ///
    /// The updated text field.
    pub fn text_color(mut self, color: impl Into<AdaptiveColor>) -> Self {
        self.text_color = color.into();
        self
    }

    /// Set the color behind selected text, as [`TextView::selection_color`]
    /// does. Without it, the default palette's accent is blended over the
    /// field's background color, so a field given a dark background keeps
    /// light text readable when selected.
    ///
    /// [`TextView::selection_color`]: super::text_view::TextView::selection_color
    pub fn selection_color(mut self, color: impl Into<AdaptiveColor>) -> Self {
        self.selection_color = Some(color.into());
        self
    }

    /// Set the placeholder color without changing the entered text or glass material.
    pub fn placeholder_color(mut self, color: impl Into<AdaptiveColor>) -> Self {
        self.placeholder_color = color.into();
        self
    }

    /// Return the bound text state.
    pub fn text_state(&self) -> &State<String> {
        &self.text
    }

    /// Invoke the submit callback if present.
    pub fn invoke_submit(&self) {
        if let Some(callback) = self.on_submit.as_ref() {
            callback();
        }
    }

    /// Invoke the cancel callback if present.
    pub fn invoke_cancel(&self) {
        if let Some(callback) = self.on_cancel.as_ref() {
            callback();
        }
    }

    /// Invoke the empty-text callback if present.
    pub fn invoke_empty(&self) {
        if let Some(callback) = self.on_empty.as_ref() {
            callback();
        }
    }
}

impl View for TextField {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::new(
            self.clone(),
            TextFieldRenderObject::from_view(self),
        ))
    }

    fn listenables(&self) -> alloc::vec::Vec<&dyn Listenable> {
        match &self.number {
            Some(number) => alloc::vec![number.listenable()],
            None => alloc::vec![&self.text],
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// TextField RenderObject.
pub struct TextFieldRenderObject {
    text_document: TextDocument,
    /// Shown instead of the text of a secure field: one dot per grapheme.
    dots: Option<TextDocument>,
    selection: TextSelection,
    layout: TextViewLayout,
    preedit: String,
    preedit_cursor_byte: u32,
    preedit_anchor_byte: u32,
    preedit_spans: alloc::vec::Vec<u8>,
    focused: bool,
    autofocus: bool,
    automatic_software_keyboard: bool,
    dragging: bool,
    placeholder: String,
    background_color: Color,
    material: Option<style::GlassMaterial>,
    border_color: Color,
    focused_border_color: Color,
    custom_focus_color: bool,
    text_color: Color,
    placeholder_color: Color,
    selection_color: Option<Color>,
    font_size: f32,
    padding: Option<f32>,
    enabled: bool,
    hovered: bool,
    size: Size,
    history: History,
    /// How far a text that is wider than the field is moved to the left.
    scroll: f32,
    is_search: bool,
    number: Option<Rc<dyn NumberText>>,
    /// What the field stood for when it was last edited.
    source: String,
}

impl TextFieldRenderObject {
    /// The document as it is shown, its selection and the placeholder.
    pub(crate) fn accessibility_text(&self) -> (&TextDocument, TextSelection, &str) {
        (self.shown(), self.shown_selection(), &self.placeholder)
    }

    /// The text or, in a secure field, the dots for it.
    fn shown(&self) -> &TextDocument {
        self.dots.as_ref().unwrap_or(&self.text_document)
    }

    /// Where a position in the text is in what is shown.
    fn to_shown(&self, position: TextPosition) -> TextPosition {
        if self.dots.is_none() {
            return position;
        }
        let text = self.text_document.as_str();
        let before = clamp_byte_boundary_usize(&text, position.byte);
        TextPosition::new(text[..before].graphemes(true).count() * DOT.len())
    }

    /// The position in the text that a position in what is shown stands for.
    fn from_shown(&self, position: TextPosition) -> TextPosition {
        if self.dots.is_none() {
            return position;
        }
        let text = self.text_document.as_str();
        let mut graphemes = text.grapheme_indices(true);
        let found = graphemes.nth(position.byte / DOT.len());
        TextPosition::new(found.map_or(text.len(), |(start, _)| start))
    }

    fn shown_selection(&self) -> TextSelection {
        TextSelection {
            anchor: self.to_shown(self.selection.anchor),
            caret: self.to_shown(self.selection.caret),
        }
    }

    /// Create a render object from a TextField view.
    pub fn from_view(view: &TextField) -> Self {
        let source = view.source();
        let text_document = TextDocument::from_str(&source);
        let selection = TextSelection::collapsed(text_document.len());
        let dots = view.secure.then(|| dots_for(&text_document.as_str()));
        let layout = text_field_layout(
            dots.as_ref().unwrap_or(&text_document),
            view.font_size,
            style::control_padding(view.padding).left,
            Size::ZERO,
        );
        Self {
            text_document,
            dots,
            selection,
            layout,
            preedit: String::new(),
            preedit_cursor_byte: 0,
            preedit_anchor_byte: 0,
            preedit_spans: alloc::vec::Vec::new(),
            focused: view.autofocus && view.enabled,
            autofocus: view.autofocus,
            automatic_software_keyboard: view.automatic_software_keyboard,
            dragging: false,
            placeholder: view.placeholder.clone(),
            background_color: view.background_color.current(),
            material: view.material.map(Glass::current),
            border_color: view.border_color.current(),
            focused_border_color: view.focused_border_color.current(),
            custom_focus_color: view.custom_focus_color,
            text_color: view.text_color.current(),
            placeholder_color: view.placeholder_color.current(),
            selection_color: view.selection_color.map(AdaptiveColor::current),
            font_size: view.font_size,
            padding: view.padding,
            enabled: view.enabled,
            hovered: false,
            size: Size::ZERO,
            history: History::default(),
            scroll: 0.0,
            is_search: view.is_search(),
            number: view.number.clone(),
            source,
        }
    }

    fn compute_layout(&mut self) {
        if self.dots.is_some() {
            self.dots = Some(dots_for(&self.text_document.as_str()));
        }
        self.layout = text_field_layout(
            self.shown(),
            self.font_size,
            style::control_padding(self.padding).left,
            self.size,
        );
        if self.is_search {
            let layout = &mut self.layout;
            layout.text_origin_x += SEARCH_ICON;
            layout.viewport_width = (layout.viewport_width - SEARCH_ICON - CLEAR).max(1.0);
            for line in &mut layout.visual_lines {
                line.x += SEARCH_ICON;
            }
        }
        let scroll = core::mem::take(&mut self.scroll);
        self.scroll_to(scroll);
        self.reveal_caret();
    }

    fn scroll_to(&mut self, scroll: f32) {
        let moved = self.scroll - scroll;
        if moved != 0.0 {
            for line in &mut self.layout.visual_lines {
                line.x += moved;
            }
            self.scroll = scroll;
        }
    }

    /// Move the text so that the caret is in the field, and no further than
    /// there is text. Without the focus, its start is what counts.
    fn reveal_caret(&mut self) {
        if self.size.width <= 0.0 {
            return;
        }
        if !self.focused {
            self.scroll_to(0.0);
            return;
        }
        let room = self.layout.viewport_width;
        let composed = |bytes: &str| match bytes {
            "" => 0.0,
            text => graphics::measure_text_sized(text, self.font_size).0 as f32,
        };
        let before_caret = preedit_prefix(&self.preedit, self.preedit_cursor_byte);
        let caret = self
            .layout
            .cursor_rect(self.shown_selection().caret, self.shown());
        let caret_x =
            caret.origin.x - self.layout.text_origin_x + self.scroll + composed(before_caret);
        let width = self.layout.content_width + composed(&self.preedit) + caret.size.width;
        let scroll = (self.scroll)
            .max(caret_x + caret.size.width - room)
            .min(caret_x)
            .min(width - room)
            .max(0.0);
        self.scroll_to(scroll);
    }
}

impl ElementRenderObject for TextFieldRenderObject {
    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        let document_text = self.shown().as_str();
        let visible_text = if self.text_document.is_empty() && self.preedit.is_empty() {
            alloc::borrow::Cow::Borrowed(self.placeholder.as_str())
        } else {
            document_text
        };
        let preedit_width = if self.preedit.is_empty() {
            0.0
        } else {
            graphics::measure_text_sized(&self.preedit, self.font_size).0 as f32
        };
        let (measured_width, _) = graphics::measure_text_sized(&visible_text, self.font_size);
        let line_height = graphics::line_height_sized(self.font_size).max(1) as f32;
        let padding = style::control_padding(self.padding);
        let minimum_height = if self.padding.is_none() {
            style::control_height()
        } else {
            style::metrics().minimum_control_height
        };
        let intrinsic = Size::new(
            measured_width as f32
                + preedit_width
                + padding.left
                + padding.right
                + if self.is_search {
                    SEARCH_ICON + CLEAR
                } else {
                    0.0
                },
            (line_height + padding.top + padding.bottom).max(minimum_height),
        );
        self.size = constraints.constrain(intrinsic);
        self.compute_layout();
        self.size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn hit_test(&self, point: Point) -> bool {
        point.x >= 0.0 && point.y >= 0.0 && point.x < self.size.width && point.y < self.size.height
    }

    fn render(&mut self) {}

    fn get_buffer(&self) -> Option<&crate::buffer::Buffer> {
        None
    }

    fn clear_buffer(&mut self) {}

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn update(&mut self, new_view: &dyn View) -> crate::element::UpdateResult {
        let Some(view) = new_view.as_any().downcast_ref::<TextField>() else {
            return crate::element::UpdateResult::Replaced;
        };
        let mut new_text = view.source();
        self.number.clone_from(&view.number);
        if self.number.is_some() && self.focused && self.source == new_text {
            // As it is being written, such as "1." for 1.
            new_text = self.text_document.as_str().into_owned();
        }
        // Parent declarations can rebuild while this field is being edited.
        // Keep live selection/IME state and cached layout when its descriptor
        // is unchanged. Callbacks are retained by the updated View, not here.
        if self.text_document.as_str().as_ref() == new_text.as_str()
            && self.placeholder == view.placeholder
            && self.autofocus == view.autofocus
            && self.automatic_software_keyboard == view.automatic_software_keyboard
            && self.background_color == view.background_color.current()
            && self.material == view.material.map(Glass::current)
            && self.border_color == view.border_color.current()
            && self.focused_border_color == view.focused_border_color.current()
            && self.text_color == view.text_color.current()
            && self.placeholder_color == view.placeholder_color.current()
            && self.font_size == view.font_size
            && self.padding == view.padding
            && self.enabled == view.enabled
            && self.dots.is_some() == view.secure
            && self.is_search == view.is_search()
        {
            return crate::element::UpdateResult::NoChange;
        }
        let focused = if self.autofocus != view.autofocus {
            view.autofocus
        } else {
            self.focused
        };
        let selection = self.selection;
        let old_document = self.text_document.clone();
        let old_len = self.text_document.len();
        let text_changed = self.text_document.as_str().as_ref() != new_text.as_str();
        let selection_followed_old_end =
            selection.anchor.byte == old_len && selection.caret.byte == old_len;
        let preedit = self.preedit.clone();
        let preedit_cursor_byte = self.preedit_cursor_byte;
        let preedit_anchor_byte = self.preedit_anchor_byte;
        let preedit_spans = self.preedit_spans.clone();
        let size = self.size;
        let scroll = self.scroll;
        let history = core::mem::take(&mut self.history);
        *self = TextFieldRenderObject::from_view(view);
        self.scroll = scroll;
        if !text_changed {
            self.text_document = old_document;
            self.history = history;
        }
        let len = self.text_document.len();
        self.selection = if text_changed && selection_followed_old_end {
            TextSelection::collapsed(len)
        } else {
            TextSelection {
                anchor: TextPosition::new(selection.anchor.byte.min(len)),
                caret: TextPosition::new(selection.caret.byte.min(len)),
            }
        };
        self.focused = focused && view.enabled;
        self.preedit = if view.enabled { preedit } else { String::new() };
        self.preedit_cursor_byte = preedit_cursor_byte;
        self.preedit_anchor_byte = preedit_anchor_byte;
        self.preedit_spans = if view.enabled {
            preedit_spans
        } else {
            alloc::vec::Vec::new()
        };
        self.size = size;
        self.compute_layout();
        crate::element::UpdateResult::Updated
    }

    fn update_needs_layout(&self) -> bool {
        true
    }

    fn reads_backdrop(&self) -> bool {
        self.material.is_some()
    }

    fn paint(&self, ctx: &mut PaintContext, origin: Point) -> bool {
        let palette = ColorPalette::current();
        let background = if self.enabled {
            self.background_color
        } else {
            palette.background_secondary()
        };
        let text = if self.enabled {
            self.text_color
        } else {
            palette.text_tertiary()
        };
        let border = if !self.enabled {
            palette.divider()
        } else if self.hovered {
            self.border_color.darken(0.04)
        } else {
            self.border_color
        };
        let paint_content = if let Some(mut material) = self.material {
            if !self.enabled {
                material.tint = palette.background_secondary().with_opacity(0.86);
            } else if self.hovered {
                material.tint = material
                    .tint
                    .with_opacity((material.tint.a + 0.06).min(1.0));
            }
            style::paint_glass_material(
                ctx,
                crate::geometry::Rect::new(origin, self.size),
                style::metrics().control_radius,
                material,
            );
            if self.focused && self.enabled {
                let rect = crate::geometry::Rect::new(origin, self.size);
                if self.custom_focus_color {
                    style::focus_indicator(ctx, rect, self.focused_border_color);
                } else {
                    style::glass_control_focus(ctx, rect, material);
                }
            }
            paint::paint_text_view_content
        } else {
            paint::paint_text_view
        };
        let rect = Rect::new(origin, self.size);
        if self.is_search {
            self.paint_search(ctx, rect, &palette);
            let mut content = rect;
            content.size.width -= CLEAR;
            ctx.push_clip(content);
        }
        paint_content(
            ctx,
            origin,
            self.size,
            &self.layout,
            self.shown(),
            self.shown_selection(),
            self.focused,
            self.font_size,
            style::control_padding(self.padding).left,
            background,
            text,
            if self.enabled {
                self.placeholder_color
            } else {
                text
            },
            self.selection_color(),
            Color::TRANSPARENT,
            border,
            self.focused_border_color,
            &self.placeholder,
            &self.preedit,
            self.preedit_cursor_byte,
            &self.preedit_spans,
            false,
            false,
        );
        if self.is_search {
            ctx.pop_clip();
        }
        true
    }
}

impl TextFieldRenderObject {
    /// Where the button that clears the text is, if there is any to clear.
    fn clear_rect(&self) -> Option<Rect> {
        let is_shown = self.is_search && self.enabled && !self.text_document.is_empty();
        let left = self.size.width - CLEAR - 2.0;
        is_shown.then(|| Rect::from_xywh(left, 0.0, CLEAR + 2.0, self.size.height))
    }

    fn paint_search(&self, ctx: &mut PaintContext, bounds: Rect, palette: &ColorPalette) {
        let color = if self.enabled {
            palette.text_secondary()
        } else {
            palette.text_tertiary()
        };
        let side = 14.0;
        let middle = bounds.center().y;
        let left = bounds.left() + style::control_padding(self.padding).left - 1.0;
        let icon = Rect::from_xywh(left, middle - side / 2.0, side, side);
        ctx.draw_icon(icon, Icon::Search, IconStyle::default(), color);
        if let Some(button) = self.clear_rect() {
            let center = Point::new(bounds.left() + button.center().x, middle);
            let circle = Rect::from_xywh(center.x - 7.0, center.y - 7.0, 14.0, 14.0);
            ctx.fill_rounded_rect(circle, 7.0, palette.text_tertiary());
            for y in [-2.5, 2.5] {
                let from = Point::new(center.x - 2.5, center.y - y);
                let to = Point::new(center.x + 2.5, center.y + y);
                ctx.draw_line(from, to, 1.4, palette.background());
            }
        }
    }

    /// Set the number that was written, and show it as numbers are.
    fn commit_number(&mut self) {
        let Some(number) = self.number.clone() else {
            return;
        };
        self.take_number(&*number);
        self.show_number(&*number);
    }

    fn step_number(&mut self, number: &dyn NumberText, up: bool) {
        self.take_number(number);
        number.step(up);
        self.show_number(number);
    }

    fn take_number(&self, number: &dyn NumberText) {
        // What is shown can be rounded, so it must not replace the number
        // unless it was edited.
        if self.text_document.as_str() != self.source.as_str() {
            number.commit(&self.text_document.as_str());
        }
    }

    fn show_number(&mut self, number: &dyn NumberText) {
        self.source = number.text();
        if self.text_document.as_str() != self.source.as_str() {
            self.clear_preedit();
            self.text_document = TextDocument::from_str(&self.source);
            self.selection = TextSelection::collapsed(self.text_document.len());
            self.history.clear();
            self.compute_layout();
        }
    }
}

impl TextFieldRenderObject {
    pub(crate) fn set_hovered(&mut self, hovered: bool) {
        self.hovered = hovered && self.enabled;
    }

    pub(crate) fn is_focused(&self) -> bool {
        self.focused
    }

    pub(crate) fn set_focused(&mut self, focused: bool) {
        let left = self.focused && !focused;
        self.focused = focused;
        if !focused {
            self.clear_preedit();
        }
        if left {
            self.commit_number();
        }
        self.reveal_caret();
    }

    pub(crate) fn set_preedit_state(
        &mut self,
        preedit: &str,
        cursor_byte: u32,
        anchor_byte: u32,
        spans: &[u8],
    ) {
        self.preedit.clear();
        let preedit = single_line_text(preedit);
        self.preedit_spans.clear();
        if self.dots.is_some() {
            let dots = |byte: u32| {
                let before = &preedit[..clamp_byte_boundary(&preedit, byte) as usize];
                (before.graphemes(true).count() * DOT.len()) as u32
            };
            self.preedit_cursor_byte = dots(cursor_byte);
            self.preedit_anchor_byte = dots(anchor_byte);
            self.preedit = DOT.repeat(preedit.graphemes(true).count());
        } else {
            self.preedit_cursor_byte = clamp_byte_boundary(&preedit, cursor_byte);
            self.preedit_anchor_byte = clamp_byte_boundary(&preedit, anchor_byte);
            self.preedit = preedit;
            self.preedit_spans.extend_from_slice(spans);
        }
        self.reveal_caret();
    }

    pub(crate) fn clear_preedit(&mut self) {
        self.preedit.clear();
        self.preedit_cursor_byte = 0;
        self.preedit_anchor_byte = 0;
        self.preedit_spans.clear();
    }

    pub(crate) fn text_input_state(&self) -> TextInputElementState {
        let selection = self.shown_selection();
        let mut cursor_rect = self.layout.cursor_rect(selection.caret, self.shown());
        if !self.preedit.is_empty() {
            let prefix = preedit_prefix(&self.preedit, self.preedit_anchor_byte);
            cursor_rect.origin.x += graphics::measure_text_sized(prefix, self.font_size).0 as f32;
        }
        TextInputElementState {
            editor_id: None,
            input_rect: crate::geometry::Rect::new(Point::ZERO, self.size),
            cursor_rect,
            surrounding_text: self.shown().as_str().into_owned(),
            cursor_byte: selection.caret.byte as u32,
            anchor_byte: selection.anchor.byte as u32,
            automatic_software_keyboard: self.automatic_software_keyboard,
        }
    }

    fn selection_color(&self) -> Color {
        self.selection_color.unwrap_or_else(|| {
            // Over the field's own background: over the default (light)
            // canvas, a dark field's light text would vanish when selected.
            style::text_selection_highlight(
                ColorPalette::current().primary(),
                self.background_color,
            )
        })
    }
}

pub(crate) fn text_edit_state(
    field: &TextField,
    object: &TextFieldRenderObject,
) -> Option<crate::clipboard::TextEditState> {
    // State may have changed before the next rebuild. Never edit that older render snapshot.
    if !field.enabled || !field.is_current(object) {
        return None;
    }
    Some(crate::clipboard::TextEditState {
        document: object.text_document.clone(),
        selection: object.selection,
        composing: !object.preedit.is_empty(),
        // What nobody may see is not for the clipboard either.
        custom_copy: field.secure,
        custom_paste: false,
    })
}

pub(crate) fn apply_text_edit(
    field: &TextField,
    object: &mut TextFieldRenderObject,
    action: crate::clipboard::TextEditAction,
    text: Option<&str>,
) -> bool {
    use crate::clipboard::TextEditAction;
    if !object.is_focused() || !field.enabled || !object.preedit.is_empty() {
        return false;
    }
    match action {
        TextEditAction::SelectAll => {
            object.selection = TextSelection {
                anchor: TextPosition::new(0),
                caret: TextPosition::new(object.text_document.len()),
            };
            object.reveal_caret();
        }
        TextEditAction::Cut if text.is_some() => {
            delete_selection(field, object);
            handle_empty_text_field(field, object);
        }
        TextEditAction::Paste if text.is_some() => insert_text(field, object, text.unwrap()),
        _ => return false,
    }
    true
}

fn handle_empty_text_field(field: &TextField, render_object: &mut TextFieldRenderObject) {
    if render_object.text_document.is_empty() {
        field.invoke_empty();
        if field.blur_on_empty {
            render_object.set_focused(false);
        }
    }
}

pub(crate) fn handle_text_field_keyboard(
    field: &TextField,
    render_object: &mut TextFieldRenderObject,
    event: KeyEvent,
) -> bool {
    if !render_object.is_focused() {
        return false;
    }
    match event {
        KeyEvent::Char { c } if !c.is_control() => {
            render_object.clear_preedit();
            let mut text = String::new();
            text.push(c);
            insert_text(field, render_object, &text);
            true
        }
        KeyEvent::Pressed {
            keycode: KeyCode::Backspace,
            modifiers,
        } => {
            render_object.clear_preedit();
            delete_from_caret(field, render_object, true, Reach::of(modifiers));
            handle_empty_text_field(field, render_object);
            true
        }
        KeyEvent::Pressed {
            keycode: KeyCode::Delete,
            modifiers,
        } => {
            render_object.clear_preedit();
            delete_from_caret(field, render_object, false, Reach::of(modifiers));
            handle_empty_text_field(field, render_object);
            true
        }
        KeyEvent::Pressed {
            keycode: KeyCode::Left,
            modifiers,
        } => {
            move_caret(render_object, CaretMove::Left, modifiers);
            true
        }
        KeyEvent::Pressed {
            keycode: KeyCode::Right,
            modifiers,
        } => {
            move_caret(render_object, CaretMove::Right, modifiers);
            true
        }
        KeyEvent::Pressed {
            keycode: KeyCode::Home,
            modifiers,
        } => {
            move_caret(render_object, CaretMove::Start, modifiers);
            true
        }
        KeyEvent::Pressed {
            keycode: KeyCode::End,
            modifiers,
        } => {
            move_caret(render_object, CaretMove::End, modifiers);
            true
        }
        KeyEvent::Pressed {
            keycode: KeyCode::Char('a' | 'A'),
            modifiers,
        } if modifiers.primary() => {
            let len = render_object.text_document.len();
            render_object.selection = TextSelection {
                anchor: TextPosition::new(0),
                caret: TextPosition::new(len),
            };
            render_object.reveal_caret();
            true
        }
        KeyEvent::Pressed {
            keycode: KeyCode::Char(key),
            modifiers,
        } => {
            Revert::of(key, modifiers).is_some_and(|revert| take_back(field, render_object, revert))
        }
        KeyEvent::Pressed {
            keycode: KeyCode::Enter,
            ..
        } => {
            render_object.commit_number();
            field.invoke_submit();
            if field.blur_on_submit {
                render_object.set_focused(false);
            }
            // Without a use for it here, Enter is for what is around the field.
            field.on_submit.is_some() || field.blur_on_submit
        }
        KeyEvent::Pressed {
            keycode: keycode @ (KeyCode::Up | KeyCode::Down),
            modifiers,
        } if modifiers == KeyModifiers::empty() => {
            let Some(number) = &field.number else {
                return false;
            };
            render_object.step_number(&**number, keycode == KeyCode::Up);
            true
        }
        KeyEvent::Pressed {
            keycode: KeyCode::Escape,
            ..
        } => {
            field.invoke_cancel();
            if field.is_search() && !render_object.text_document.is_empty() {
                // The second time, it leaves the field.
                field.clear(render_object);
                return true;
            }
            render_object.set_focused(false);
            true
        }
        KeyEvent::Pressed {
            keycode: KeyCode::Tab,
            ..
        } => {
            render_object.set_focused(false);
            true
        }
        _ => false,
    }
}

pub(crate) fn handle_text_field_focus(
    render_object: &mut TextFieldRenderObject,
    event: FocusEvent,
) -> bool {
    match event {
        FocusEvent::Gained => render_object.set_focused(true),
        FocusEvent::Lost => render_object.set_focused(false),
    }
    true
}

pub(crate) fn handle_text_field_text_input(
    field: &TextField,
    render_object: &mut TextFieldRenderObject,
    event: &crate::event::Event,
) -> bool {
    if !render_object.is_focused() {
        return false;
    }

    match event {
        crate::event::Event::TextInputSelection {
            cursor_byte,
            anchor_byte,
        } => {
            // The platform knows only what is shown.
            let text = render_object.shown().as_str();
            let position = |byte: u32| {
                let byte = clamp_byte_boundary_usize(&text, byte as usize);
                render_object.from_shown(TextPosition::new(byte))
            };
            let selection = TextSelection {
                caret: position(*cursor_byte),
                anchor: position(*anchor_byte),
            };
            drop(text);
            render_object.selection = selection;
            render_object.reveal_caret();
            true
        }
        crate::event::Event::TextInputCommit { text, .. } => {
            render_object.clear_preedit();
            insert_text(field, render_object, &single_line_text(text));
            true
        }
        crate::event::Event::TextInputPreedit {
            cursor_byte,
            anchor_byte,
            text,
            spans,
            ..
        } => {
            render_object.set_preedit_state(text, *cursor_byte, *anchor_byte, spans);
            true
        }
        crate::event::Event::TextInputDeleteSurroundingText {
            before_bytes,
            after_bytes,
            ..
        } => {
            render_object.clear_preedit();
            delete_surrounding_text(field, render_object, *before_bytes, *after_bytes);
            handle_empty_text_field(field, render_object);
            true
        }
        crate::event::Event::TextInputDone { .. } => true,
        _ => false,
    }
}

pub(crate) fn handle_text_field_mouse(
    field: &TextField,
    render_object: &mut TextFieldRenderObject,
    event: &MouseEvent,
) -> bool {
    match *event {
        MouseEvent::ButtonPressed {
            button: MouseButton::Left,
            x,
            y,
            click_count,
        } => {
            press_clear(field, render_object, x, y)
                || handle_primary_click(render_object, x, y, click_count)
        }
        MouseEvent::Moved { x, y } => handle_drag_selection(render_object, x, y),
        MouseEvent::ButtonReleased {
            button: MouseButton::Left,
            ..
        } => {
            render_object.dragging = false;
            true
        }
        MouseEvent::ButtonCancelled {
            button: MouseButton::Left,
            ..
        } => {
            render_object.dragging = false;
            true
        }
        MouseEvent::Entered { .. }
        | MouseEvent::Exited { .. }
        | MouseEvent::RelativeMotion { .. }
        | MouseEvent::Wheel { .. }
        | MouseEvent::ButtonPressed { .. }
        | MouseEvent::ButtonReleased { .. }
        | MouseEvent::ButtonCancelled { .. } => false,
    }
}

/// Place the caret, or select the word, after a resolved direct-touch gesture.
pub(crate) fn handle_text_field_touch(
    field: &TextField,
    render_object: &mut TextFieldRenderObject,
    x: f32,
    y: f32,
    select_word: bool,
) -> bool {
    if press_clear(field, render_object, x, y) {
        return true;
    }
    let handled = handle_primary_click(render_object, x, y, if select_word { 2 } else { 1 });
    render_object.dragging = false;
    handled
}

/// Whether a press was for the button of a search field.
fn press_clear(
    field: &TextField,
    render_object: &mut TextFieldRenderObject,
    x: f32,
    y: f32,
) -> bool {
    let at = Point::new(x, y);
    let is_button = (render_object.clear_rect()).is_some_and(|button| button.contains(at));
    if is_button {
        render_object.set_focused(true);
        render_object.dragging = false;
        field.clear(render_object);
    }
    is_button
}

#[derive(Clone, Copy)]
enum CaretMove {
    Left,
    Right,
    Start,
    End,
}

fn insert_text(field: &TextField, render_object: &mut TextFieldRenderObject, text: &str) {
    let text = single_line_text(text);
    if text.is_empty() {
        return;
    }
    let range = render_object
        .selection
        .normalized_range()
        .unwrap_or(render_object.selection.caret.byte..render_object.selection.caret.byte);
    let (document, delta) = render_object.text_document.replace(range, &text);
    let caret = delta.replaced_range.start + text.len();
    render_object.remember(&delta);
    render_object.text_document = document;
    render_object.selection = TextSelection::collapsed(caret);
    render_object.compute_layout();
    field.store(render_object);
}

fn delete_from_caret(
    field: &TextField,
    render_object: &mut TextFieldRenderObject,
    back: bool,
    reach: Reach,
) {
    if delete_selection(field, render_object) {
        return;
    }
    let text = render_object.text_document.as_str();
    let caret = render_object.selection.caret.byte.min(text.len());
    let end = render_object.boundary(&text, caret, back, reach);
    drop(text);
    delete_range(field, render_object, caret.min(end)..caret.max(end));
}

fn delete_selection(field: &TextField, render_object: &mut TextFieldRenderObject) -> bool {
    let Some(range) = render_object.selection.normalized_range() else {
        return false;
    };
    delete_range(field, render_object, range);
    true
}

/// Take the last edit back, or make it again.
fn take_back(field: &TextField, render_object: &mut TextFieldRenderObject, revert: Revert) -> bool {
    let object = &mut *render_object;
    let Some((document, selection)) =
        (object.history).revert(revert, &object.text_document, object.selection)
    else {
        // Undo may mean something for the application then.
        return false;
    };
    object.clear_preedit();
    object.text_document = document;
    object.selection = selection;
    object.compute_layout();
    field.store(object);
    true
}

impl TextFieldRenderObject {
    fn remember(&mut self, delta: &EditDelta) {
        // Nobody else has to keep what is in a secure field.
        if self.dots.is_none() {
            self.history
                .record(&self.text_document, self.selection, delta);
        }
    }

    /// Where a key goes to from a boundary.
    fn boundary(&self, text: &str, byte: usize, back: bool, reach: Reach) -> usize {
        match (reach, back) {
            (Reach::Character, true) => previous_grapheme_boundary(text, byte).unwrap_or(0),
            (Reach::Character, false) => next_grapheme_boundary(text, byte).unwrap_or(text.len()),
            // Where words are is a secret, too.
            (Reach::Word, true) if self.dots.is_none() => editing::word_start(text, byte),
            (Reach::Word, false) if self.dots.is_none() => editing::word_end(text, byte),
            (_, true) => 0,
            (_, false) => text.len(),
        }
    }
}

fn delete_surrounding_text(
    field: &TextField,
    render_object: &mut TextFieldRenderObject,
    before_bytes: u32,
    after_bytes: u32,
) {
    let text = render_object.shown().as_str();
    let caret = (render_object.shown_selection().caret.byte).min(text.len());
    let start = clamp_byte_boundary_usize(&text, caret.saturating_sub(before_bytes as usize));
    let end = clamp_byte_boundary_usize(&text, caret.saturating_add(after_bytes as usize));
    drop(text);
    let real = |byte| render_object.from_shown(TextPosition::new(byte)).byte;
    let (start, end) = (real(start), real(end));
    delete_range(field, render_object, start..end);
}

fn delete_range(
    field: &TextField,
    render_object: &mut TextFieldRenderObject,
    range: core::ops::Range<usize>,
) {
    if range.is_empty() {
        return;
    }
    let start = range.start;
    let (document, delta) = render_object.text_document.delete(range);
    render_object.remember(&delta);
    render_object.text_document = document;
    render_object.selection = TextSelection::collapsed(start);
    render_object.compute_layout();
    field.store(render_object);
}

fn move_caret(
    render_object: &mut TextFieldRenderObject,
    movement: CaretMove,
    modifiers: KeyModifiers,
) {
    let text = render_object.text_document.as_str();
    let current = render_object.selection.caret.byte.min(text.len());
    let byte = match movement {
        CaretMove::Left => render_object.boundary(&text, current, true, Reach::of(modifiers)),
        CaretMove::Right => render_object.boundary(&text, current, false, Reach::of(modifiers)),
        CaretMove::Start => 0,
        CaretMove::End => text.len(),
    };
    let position = TextPosition::new(byte).clamp_to_grapheme(&text);
    if modifiers.shift {
        render_object.selection.caret = position;
    } else {
        render_object.selection = TextSelection {
            anchor: position,
            caret: position,
        };
    }
    render_object.reveal_caret();
}

fn handle_primary_click(
    render_object: &mut TextFieldRenderObject,
    x: f32,
    y: f32,
    click_count: u8,
) -> bool {
    render_object.set_focused(true);
    let Some(position) = hit_test_mouse(render_object, x, y) else {
        render_object.dragging = false;
        return false;
    };

    render_object.clear_preedit();
    match click_count {
        0 | 1 => {
            render_object.selection = TextSelection {
                anchor: position,
                caret: position,
            };
            render_object.dragging = true;
        }
        // Where words are is a secret, too.
        2 if render_object.dots.is_none() => {
            render_object.selection = word_selection(render_object, position.byte);
            render_object.dragging = false;
        }
        _ => {
            render_object.selection = TextSelection {
                anchor: TextPosition::new(0),
                caret: TextPosition::new(render_object.text_document.len()),
            };
            render_object.dragging = false;
        }
    }
    render_object.reveal_caret();
    true
}

fn handle_drag_selection(render_object: &mut TextFieldRenderObject, x: f32, y: f32) -> bool {
    if !render_object.dragging {
        return false;
    }
    if let Some(position) = hit_test_mouse(render_object, x, y) {
        render_object.selection.caret = position;
        render_object.reveal_caret();
    }
    true
}

fn hit_test_mouse(render_object: &TextFieldRenderObject, x: f32, _y: f32) -> Option<TextPosition> {
    let x = x.max(render_object.layout.text_origin_x);
    let y = render_object.layout.padding + render_object.layout.line_height * 0.5;
    render_object
        .layout
        .hit_test(Point::new(x, y))
        .map(|position| {
            render_object
                .from_shown(position)
                .clamp_to_grapheme(&render_object.text_document.as_str())
        })
}

fn word_selection(render_object: &TextFieldRenderObject, byte: usize) -> TextSelection {
    let text = render_object.text_document.as_str();
    if text.is_empty() {
        return TextSelection::collapsed(0);
    }

    let word = editing::word_at(&text, clamp_byte_boundary_usize(&text, byte));
    TextSelection {
        anchor: TextPosition::new(word.start),
        caret: TextPosition::new(word.end),
    }
}

fn text_field_layout(
    document: &TextDocument,
    font_size: f32,
    padding: f32,
    size: Size,
) -> TextViewLayout {
    let mut layout = TextViewLayout::compute(
        document,
        font_size,
        padding,
        WrapMode::None,
        size,
        TextViewScroll::default(),
        false,
    );

    // TextView uses its padding as the top inset because multi-line content
    // grows downward. A single-line field has extra height in its fixed frame,
    // so keeping that top inset leaves the glyphs visibly above center.
    // Reposition the visual line (and therefore the caret/placeholder) while
    // retaining the horizontal padding and the intrinsic-height behavior.
    let text_top = if size.height > 0.0 {
        ((size.height - layout.line_height) * 0.5).max(0.0)
    } else {
        padding
    };
    let vertical_offset = text_top - padding;
    if vertical_offset.abs() > f32::EPSILON {
        for line in &mut layout.visual_lines {
            line.y += vertical_offset;
        }
    }

    layout
}

const DOT: &str = "\u{2022}";

fn dots_for(text: &str) -> TextDocument {
    TextDocument::from_str(&DOT.repeat(text.graphemes(true).count()))
}

fn single_line_text(text: &str) -> String {
    text.chars()
        .filter(|character| *character != '\n' && *character != '\r')
        .collect()
}

fn preedit_prefix(preedit: &str, byte: u32) -> &str {
    let byte = clamp_byte_boundary(preedit, byte) as usize;
    &preedit[..byte]
}

fn clamp_byte_boundary(text: &str, byte: u32) -> u32 {
    clamp_byte_boundary_usize(text, byte as usize) as u32
}

fn clamp_byte_boundary_usize(text: &str, byte: usize) -> usize {
    let mut byte = byte.min(text.len());
    while byte > 0 && !text.is_char_boundary(byte) {
        byte -= 1;
    }
    byte
}

fn previous_grapheme_boundary(text: &str, byte: usize) -> Option<usize> {
    if byte == 0 {
        return None;
    }
    text[..byte]
        .grapheme_indices(true)
        .map(|(offset, _)| offset)
        .last()
}

fn next_grapheme_boundary(text: &str, byte: usize) -> Option<usize> {
    if byte >= text.len() {
        return None;
    }
    text[byte..]
        .grapheme_indices(true)
        .map(|(offset, grapheme)| byte + offset + grapheme.len())
        .next()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unchanged_descriptor_preserves_live_editing_without_rebuilding_layout() {
        use crate::testing::alloc_counter::measure_allocations;
        let text = State::new(crate::state::generate_state_id(), String::new());
        let view = TextField::new(text.clone());
        let mut field = TextFieldRenderObject::from_view(&view);
        field.layout(LayoutConstraints::tight(200., 40.));
        field.focused = true;
        field.dragging = true;
        field.hovered = true;
        field.preedit = String::from("active composition");
        field.preedit_spans = alloc::vec![1, 2, 3];
        let allocations = measure_allocations(|| {
            assert!(matches!(
                field.update(&view),
                crate::element::UpdateResult::NoChange
            ));
        });
        assert_eq!(allocations.allocations, 0);
        assert!(field.focused && field.dragging && field.hovered);
        assert_eq!(field.preedit, "active composition");
        assert_eq!(field.preedit_spans, [1, 2, 3]);
        text.set(String::from("new text"));
        assert!(matches!(
            field.update(&view),
            crate::element::UpdateResult::Updated
        ));
        assert_eq!(field.text_document.as_str().as_ref(), "new text");
        assert!(matches!(
            field.update(&view.clone().placeholder("new placeholder")),
            crate::element::UpdateResult::Updated
        ));
        assert!(matches!(
            field.update(&view.enabled(false)),
            crate::element::UpdateResult::Updated
        ));
        assert!(!field.focused);
        assert!(field.preedit.is_empty());
    }
    use crate::event::{Event, KeyEvent, MouseButton, MouseEvent};
    use crate::renderer::PaintCommand;
    use crate::state::StateId;

    fn glass_tint(render_object: &TextFieldRenderObject) -> Color {
        let mut context = PaintContext::new();
        render_object.paint(&mut context, Point::ZERO);
        assert!(!context.commands().iter().any(|command| matches!(
            command,
            PaintCommand::FillVerticalGradientRoundedRect { .. }
        )));
        if !render_object.text_document.is_empty() || !render_object.placeholder.is_empty() {
            assert!(
                context
                    .commands()
                    .iter()
                    .skip(1)
                    .any(|command| matches!(command, PaintCommand::DrawText { .. }))
            );
        }
        match context.commands().first().expect("field surface") {
            PaintCommand::BackdropFilterRoundedRect { tint, .. } => *tint,
            _ => panic!("filter backdrop before crisp editable content"),
        }
    }

    /// Selected text stays readable: the highlight follows the field's
    /// background unless the app gives its own (its theme's, say).
    #[test]
    fn selection_follows_the_background_or_the_given_color() {
        let state = || State::new(StateId::new(1), String::from("text"));
        let luma = |c: Color| 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
        let dark = Color::rgb(30, 30, 30);
        let field = TextField::new(state()).background_color(dark);
        let highlight = TextFieldRenderObject::from_view(&field).selection_color();
        assert!(
            luma(highlight) < 0.35,
            "a dark field gets a dark highlight under its light text: {highlight:?}"
        );
        let light = TextFieldRenderObject::from_view(&TextField::new(state())).selection_color();
        assert!(
            luma(light) > 0.6,
            "the default field keeps its light highlight: {light:?}"
        );
        let given = Color::rgba(80, 120, 200, 0.4);
        let field = TextField::new(state())
            .background_color(dark)
            .selection_color(given);
        assert_eq!(
            TextFieldRenderObject::from_view(&field).selection_color(),
            given
        );
        // Still after an update from the same view.
        let mut object = TextFieldRenderObject::from_view(&TextField::new(state()));
        object.update(&field);
        assert_eq!(object.selection_color(), given);
    }

    #[test]
    fn default_field_uses_editing_material_and_uniform_state_faces() {
        let text = State::new(crate::state::generate_state_id(), String::from("Name"));
        let mut field = TextFieldRenderObject::from_view(&TextField::new(text.clone()));
        field.layout(LayoutConstraints::tight(160.0, 36.0));
        assert!(field.reads_backdrop());
        let rest = glass_tint(&field);
        assert_eq!(rest, style::GlassMaterial::editing().tint);
        field.set_hovered(true);
        assert_ne!(rest, glass_tint(&field));
        let hovered = glass_tint(&field);
        field.set_focused(true);
        assert_eq!(hovered, glass_tint(&field));
        field.set_hovered(false);
        assert_eq!(rest, glass_tint(&field));
        field.update(&TextField::new(text).enabled(false));
        assert!(!field.is_focused());
        assert!(field.reads_backdrop());
        assert_ne!(rest, glass_tint(&field));
        assert_eq!(field.size(), Size::new(160.0, 36.0));
    }

    #[test]
    #[allow(deprecated)]
    fn focus_ring_is_visible_without_darkening_light_or_dark_glass() {
        for palette in [ColorPalette::light(), ColorPalette::dark()] {
            let material =
                style::GlassMaterial::new(18.0, palette.button_background().with_opacity(0.78));
            let view = TextField::new(State::new(crate::state::generate_state_id(), String::new()))
                .material(material);
            let mut object = TextFieldRenderObject::from_view(&view);
            object.layout(LayoutConstraints::tight(160.0, 36.0));
            let mut face_samples = [0u32; 2];
            let mut ring_samples = [0u32; 2];
            for (index, focused) in [false, true].into_iter().enumerate() {
                object.set_focused(focused);
                let mut context = PaintContext::new();
                object.paint(&mut context, Point::ZERO);
                let mut buffer =
                    crate::buffer::Buffer::from_logical_dimensions_with_scale(160, 36, 1000);
                crate::renderer::CpuPaintRenderer::execute_into_buffer(
                    &mut buffer,
                    palette.background(),
                    &context,
                    None,
                );
                face_samples[index] = buffer.as_slice()[18 * 160 + 80];
                ring_samples[index] = buffer.as_slice()[160 + 80];
                assert!(
                    matches!(context.commands()[0], PaintCommand::BackdropFilterRoundedRect { tint, .. } if tint == material.tint)
                );
                assert_eq!(
                    context
                        .commands()
                        .iter()
                        .filter(|command| matches!(command, PaintCommand::StrokeRoundedRect { .. }))
                        .count(),
                    usize::from(focused)
                );
            }
            assert_eq!(
                face_samples[0], face_samples[1],
                "focus must not recolor the face"
            );
            let luminance = |pixel: u32| {
                let channels = [16, 8, 0].map(|shift| ((pixel >> shift) & 255) as f32 / 255.0);
                let linear = channels.map(|v| {
                    if v <= 0.04045 {
                        v / 12.92
                    } else {
                        ((v + 0.055) / 1.055).powf(2.4)
                    }
                });
                linear[0] * 0.2126 + linear[1] * 0.7152 + linear[2] * 0.0722
            };
            let rest = luminance(ring_samples[0]);
            let focus = luminance(ring_samples[1]);
            let contrast = (rest.max(focus) + 0.05) / (rest.min(focus) + 0.05);
            assert!(
                contrast >= 1.2,
                "focus ring contrast on {:?}: {contrast}",
                palette.scheme()
            );
            object.set_focused(false);
            assert_eq!(glass_tint(&object), material.tint);
            assert_eq!(object.size(), Size::new(160.0, 36.0));
        }
    }

    #[test]
    fn glass_focus_ring_uses_the_explicit_theme_color_after_updates() {
        let text = State::new(crate::state::generate_state_id(), String::new());
        let mut object = TextFieldRenderObject::from_view(&TextField::new(text.clone()));
        for color in [Color::rgb(51, 114, 187), Color::rgb(138, 180, 230)] {
            let view = TextField::new(text.clone())
                .focused_border_color(color)
                .material(style::GlassMaterial::editing())
                .autofocus(true);
            object.update(&view);
            object.layout(LayoutConstraints::tight(160.0, 36.0));
            object.set_focused(true);
            let mut context = PaintContext::new();
            object.paint(&mut context, Point::ZERO);
            assert!(object.reads_backdrop());
            assert!(context.commands().iter().any(|command| matches!(
                command, PaintCommand::StrokeRoundedRect { color: tint, .. } if *tint == color
            )));
        }
    }

    #[test]
    fn custom_field_face_is_uniform_and_preserves_requested_color() {
        let color = Color::rgb(30u8, 50u8, 70u8);
        let field = TextField::new(State::new(crate::state::generate_state_id(), String::new()))
            .background_color(color)
            .border_color(Color::CLEAR);
        let mut object = TextFieldRenderObject::from_view(&field);
        object.layout(LayoutConstraints::tight(160.0, 36.0));
        assert!(!object.reads_backdrop());
        let mut context = PaintContext::new();
        object.paint(&mut context, Point::ZERO);
        assert!(matches!(context.commands().first(), Some(
            PaintCommand::FillRoundedRect { color: face, .. }
        ) if *face == color));
        object.set_focused(true);
        object.set_hovered(true);
        let mut focused = PaintContext::new();
        object.paint(&mut focused, Point::ZERO);
        assert!(matches!(focused.commands().first(), Some(
            PaintCommand::FillRoundedRect { color: face, .. }
        ) if *face == color));
        assert!(matches!(focused.commands().get(1), Some(
            PaintCommand::StrokeRoundedRect { color, .. }
        ) if *color == ColorPalette::default().primary().with_opacity(0.40)));
        assert!(!focused.commands().iter().any(|command| matches!(
            command,
            PaintCommand::FillVerticalGradientRoundedRect { .. }
        )));
    }

    #[test]
    fn explicit_field_chrome_preserves_custom_colors_and_readback_updates() {
        let text = State::new(crate::state::generate_state_id(), String::new());
        let view = TextField::new(text).background_color(Color::CLEAR);
        let mut field = TextFieldRenderObject::from_view(&view);
        assert!(!field.reads_backdrop());
        field.update(&view.material(style::GlassMaterial::editing()));
        assert!(field.reads_backdrop());
    }

    #[test]
    fn physical_space_and_text_insert_one_space() {
        let text = State::new(crate::state::generate_state_id(), String::from("ab"));
        let field = TextField::new(text.clone()).autofocus(true);
        let mut render_object = TextFieldRenderObject::from_view(&field);
        for event in [
            KeyEvent::Pressed {
                keycode: KeyCode::Left,
                modifiers: KeyModifiers::default(),
            },
            KeyEvent::Pressed {
                keycode: KeyCode::Space,
                modifiers: KeyModifiers::default(),
            },
            KeyEvent::Char { c: ' ' },
            KeyEvent::Released {
                keycode: KeyCode::Space,
                modifiers: KeyModifiers::default(),
            },
        ] {
            handle_text_field_keyboard(&field, &mut render_object, event);
        }
        assert_eq!(text.get(), "a b");
        assert_eq!(render_object.selection.caret.byte, 2);
    }

    #[test]
    fn autofocus_changes_are_applied_without_losing_interactive_focus() {
        let text = State::new(crate::state::generate_state_id(), String::new());
        let unfocused = TextField::new(text.clone());
        let mut render_object = TextFieldRenderObject::from_view(&unfocused);
        assert!(!render_object.is_focused());

        let focused = TextField::new(text.clone()).autofocus(true);
        render_object.update(&focused);
        assert!(render_object.is_focused());

        render_object.set_focused(false);
        render_object.update(&focused);
        assert!(
            !render_object.is_focused(),
            "an unchanged autofocus request must not steal focus back"
        );

        let unfocused_again = TextField::new(text);
        render_object.set_focused(true);
        render_object.update(&unfocused_again);
        assert!(!render_object.is_focused());
    }

    #[test]
    fn focused_field_handles_caret_movement_and_backspace() {
        let text = State::new(crate::state::generate_state_id(), String::from("abc"));
        let field = TextField::new(text.clone()).autofocus(true);
        let mut render_object = TextFieldRenderObject::from_view(&field);

        assert!(handle_text_field_keyboard(
            &field,
            &mut render_object,
            KeyEvent::Pressed {
                keycode: KeyCode::Left,
                modifiers: KeyModifiers::default(),
            },
        ));
        assert_eq!(render_object.selection.caret.byte, 2);

        assert!(handle_text_field_keyboard(
            &field,
            &mut render_object,
            KeyEvent::Pressed {
                keycode: KeyCode::Backspace,
                modifiers: KeyModifiers::default(),
            },
        ));
        assert_eq!(text.get(), "ac");
        assert_eq!(render_object.selection.caret.byte, 1);
    }

    #[test]
    fn empty_text_field_deletions_respect_opt_in_blur() {
        for blur_on_empty in [false, true] {
            for event in [
                Event::Keyboard(KeyEvent::Pressed {
                    keycode: KeyCode::Backspace,
                    modifiers: KeyModifiers::default(),
                }),
                Event::Keyboard(KeyEvent::Pressed {
                    keycode: KeyCode::Delete,
                    modifiers: KeyModifiers::default(),
                }),
                Event::TextInputDeleteSurroundingText {
                    context_id: 1,
                    serial: 1,
                    before_bytes: 3,
                    after_bytes: 0,
                },
            ] {
                let text = State::new(crate::state::generate_state_id(), String::from("あ"));
                let empty_calls = State::new(crate::state::generate_state_id(), 0usize);
                let callback_calls = empty_calls.clone();
                let field = TextField::new(text.clone())
                    .autofocus(true)
                    .on_empty(move || callback_calls.update(|calls| *calls += 1));
                let field = if blur_on_empty {
                    field.blur_on_empty(true)
                } else {
                    field
                };
                let mut render_object = TextFieldRenderObject::from_view(&field);
                if matches!(
                    &event,
                    Event::Keyboard(KeyEvent::Pressed {
                        keycode: KeyCode::Delete,
                        ..
                    })
                ) {
                    render_object.selection = TextSelection::collapsed(0);
                }

                let handled = match event {
                    Event::Keyboard(key) => {
                        handle_text_field_keyboard(&field, &mut render_object, key)
                    }
                    event => handle_text_field_text_input(&field, &mut render_object, &event),
                };
                assert!(handled);
                assert!(text.get().is_empty());
                assert_eq!(empty_calls.get(), 1);
                assert_eq!(render_object.is_focused(), !blur_on_empty);

                let typed = handle_text_field_keyboard(
                    &field,
                    &mut render_object,
                    KeyEvent::Char { c: 'b' },
                );
                assert_eq!(typed, !blur_on_empty);
                assert_eq!(text.get(), if blur_on_empty { "" } else { "b" });
            }
        }
    }

    #[test]
    fn deleting_from_an_empty_text_field_keeps_focus_by_default() {
        let text = State::new(crate::state::generate_state_id(), String::new());
        let field = TextField::new(text).autofocus(true);
        let mut render_object = TextFieldRenderObject::from_view(&field);

        for keycode in [KeyCode::Backspace, KeyCode::Delete] {
            assert!(handle_text_field_keyboard(
                &field,
                &mut render_object,
                KeyEvent::Pressed {
                    keycode,
                    modifiers: KeyModifiers::default(),
                },
            ));
            assert!(render_object.is_focused());
        }
    }

    #[test]
    fn blur_on_empty_keeps_focus_until_the_last_character_is_deleted() {
        let text = State::new(crate::state::generate_state_id(), String::from("ab"));
        let empty_calls = State::new(crate::state::generate_state_id(), 0usize);
        let callback_calls = empty_calls.clone();
        let field = TextField::new(text.clone())
            .autofocus(true)
            .blur_on_empty(true)
            .on_empty(move || callback_calls.update(|calls| *calls += 1));
        let mut render_object = TextFieldRenderObject::from_view(&field);

        for expected in ["a", ""] {
            assert!(handle_text_field_keyboard(
                &field,
                &mut render_object,
                KeyEvent::Pressed {
                    keycode: KeyCode::Backspace,
                    modifiers: KeyModifiers::default(),
                },
            ));
            assert_eq!(text.get(), expected);
            assert_eq!(render_object.is_focused(), !expected.is_empty());
            assert_eq!(empty_calls.get(), usize::from(expected.is_empty()));
        }
    }

    #[test]
    fn paint_preedit_emits_underline() {
        let field = TextField::new(State::new(StateId::new(1), String::new()));
        let mut render_object = TextFieldRenderObject::from_view(&field);
        render_object.focused = true;
        render_object.set_preedit_state("かな", 6, 0, &[]);
        render_object.layout(LayoutConstraints::tight(160.0, 32.0));

        let mut ctx = PaintContext::new();
        render_object.paint(&mut ctx, Point::ZERO);

        assert!(
            ctx.commands()
                .iter()
                .any(|command| matches!(command, PaintCommand::BackdropFilterRoundedRect { .. }))
        );
        assert!(
            ctx.commands()
                .iter()
                .any(|command| matches!(command,
                    PaintCommand::FillPath { color, .. } if *color == Color::rgb(150u8, 158u8, 170u8)))
        );
        assert!(!ctx.commands().iter().any(|command| matches!(
            command,
            PaintCommand::FillVerticalGradientRoundedRect { .. }
        )));
    }

    #[test]
    fn preedit_hides_placeholder() {
        let field = TextField::new(State::new(StateId::new(2), String::new())).placeholder("Name");
        let mut render_object = TextFieldRenderObject::from_view(&field);
        render_object.focused = true;
        render_object.set_preedit_state("な", 3, 0, &[]);
        render_object.layout(LayoutConstraints::tight(160.0, 32.0));

        let mut ctx = PaintContext::new();
        render_object.paint(&mut ctx, Point::ZERO);

        assert!(!ctx.commands().iter().any(|command| matches!(
            command,
            PaintCommand::DrawText { text, .. } if text == "Name"
        )));
        assert!(ctx.commands().iter().any(|command| matches!(
            command,
            PaintCommand::DrawText { text, .. } if text == "な"
        )));
    }

    #[test]
    fn commit_inserts_at_caret_and_remains_single_line() {
        let text = State::new(StateId::new(3), String::from("ac"));
        let field = TextField::new(text.clone());
        let mut render_object = TextFieldRenderObject::from_view(&field);
        render_object.focused = true;
        render_object.selection = TextSelection::collapsed(1);

        assert!(handle_text_field_text_input(
            &field,
            &mut render_object,
            &Event::TextInputCommit {
                context_id: 1,
                serial: 1,
                text: String::from("b\n"),
            }
        ));

        assert_eq!(text.get(), "abc");
        assert_eq!(render_object.selection, TextSelection::collapsed(2));
    }

    #[test]
    fn mouse_single_click_positions_caret() {
        let field = TextField::new(State::new(StateId::new(4), String::from("abcd")));
        let mut render_object = TextFieldRenderObject::from_view(&field);
        render_object.layout(LayoutConstraints::tight(240.0, 32.0));

        assert!(handle_text_field_mouse(
            &field,
            &mut render_object,
            &MouseEvent::ButtonPressed {
                button: MouseButton::Left,
                x: text_x("ab"),
                y: 10.0,
                click_count: 1,
            }
        ));

        assert_eq!(render_object.selection, TextSelection::collapsed(2));
        assert!(render_object.is_focused());
        assert!(render_object.dragging);
    }

    #[test]
    fn touch_tap_positions_caret_without_leaving_mouse_drag_active() {
        let field = TextField::new(State::new(StateId::new(401), String::from("abcd")));
        let mut render_object = TextFieldRenderObject::from_view(&field);
        render_object.layout(LayoutConstraints::tight(240.0, 32.0));

        assert!(handle_text_field_touch(
            &field,
            &mut render_object,
            text_x("ab"),
            10.0,
            false,
        ));
        assert_eq!(render_object.selection, TextSelection::collapsed(2));
        assert!(render_object.is_focused());
        assert!(!render_object.dragging);
    }

    #[test]
    fn mouse_drag_extends_selection_and_release_clears_dragging() {
        let field = TextField::new(State::new(StateId::new(5), String::from("abcdef")));
        let mut render_object = TextFieldRenderObject::from_view(&field);
        render_object.layout(LayoutConstraints::tight(240.0, 32.0));

        assert!(handle_text_field_mouse(
            &field,
            &mut render_object,
            &MouseEvent::ButtonPressed {
                button: MouseButton::Left,
                x: text_x("a"),
                y: 10.0,
                click_count: 1,
            }
        ));
        let anchor = render_object.selection.anchor;

        assert!(handle_text_field_mouse(
            &field,
            &mut render_object,
            &MouseEvent::Moved {
                x: text_x("abcd"),
                y: 10.0,
            }
        ));

        assert_eq!(render_object.selection.anchor, anchor);
        assert_eq!(render_object.selection.caret.byte, 4);

        assert!(handle_text_field_mouse(
            &field,
            &mut render_object,
            &MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                x: text_x("abcd"),
                y: 10.0,
                click_count: 1,
            }
        ));
        assert!(!render_object.dragging);
    }

    #[test]
    fn mouse_double_click_selects_word() {
        let field = TextField::new(State::new(StateId::new(6), String::from("hello world")));
        let mut render_object = TextFieldRenderObject::from_view(&field);
        render_object.layout(LayoutConstraints::tight(240.0, 32.0));

        assert!(handle_text_field_mouse(
            &field,
            &mut render_object,
            &MouseEvent::ButtonPressed {
                button: MouseButton::Left,
                x: text_x("hello wo"),
                y: 10.0,
                click_count: 2,
            }
        ));

        assert_eq!(render_object.selection.anchor.byte, "hello ".len());
        assert_eq!(render_object.selection.caret.byte, "hello world".len());
    }

    #[test]
    fn single_line_text_is_vertically_centered_in_fixed_height() {
        let field = TextField::new(State::new(StateId::new(7), String::from("text")))
            .font_size(14.0)
            .padding(8.0);
        let mut render_object = TextFieldRenderObject::from_view(&field);
        render_object.layout(LayoutConstraints::tight(240.0, 48.0));

        let line = &render_object.layout.visual_lines[0];
        let expected_top = (48.0 - render_object.layout.line_height) * 0.5;
        assert!((line.y - expected_top).abs() < 0.001);
        assert!(
            (render_object.text_input_state().cursor_rect.origin.y - expected_top).abs() < 0.001
        );
    }

    fn text_x(prefix: &str) -> f32 {
        8.0 + crate::graphics::measure_text_sized(prefix, 14.0).0 as f32
    }

    fn secure_field(text: &str) -> (State<String>, TextField, TextFieldRenderObject) {
        let state = State::new(crate::state::generate_state_id(), String::from(text));
        let view = TextField::new(state.clone()).secure(true);
        let mut object = TextFieldRenderObject::from_view(&view);
        object.layout(LayoutConstraints::tight(200.0, 40.0));
        object.set_focused(true);
        (state, view, object)
    }

    #[test]
    fn a_secure_field_shows_only_how_long_the_text_is() {
        // Three graphemes of different lengths.
        let (_, view, object) = secure_field("aé👍🏽");
        assert_eq!(object.accessibility_text().0.as_str(), "•••");
        let input = object.text_input_state();
        assert_eq!(input.surrounding_text, "•••");
        assert_eq!((input.cursor_byte, input.anchor_byte), (9, 9));
        let mut paint = PaintContext::new();
        object.paint(&mut paint, Point::ZERO);
        let shown = alloc::format!("{:?}", paint.commands());
        assert!(shown.contains("•••") && !shown.contains('é'), "{shown}");
        assert!(text_edit_state(&view, &object).unwrap().custom_copy);
    }

    #[test]
    fn a_secure_field_edits_the_text_behind_its_dots() {
        use crate::event::Event;
        let (state, view, mut object) = secure_field("aé👍🏽");
        let modifiers = KeyModifiers::empty();
        let mut key = |object: &mut TextFieldRenderObject, keycode| {
            let event = KeyEvent::Pressed { keycode, modifiers };
            handle_text_field_keyboard(&view, object, event)
        };
        assert!(key(&mut object, KeyCode::Left));
        assert_eq!(object.text_input_state().cursor_byte, 6);
        let commit = Event::TextInputCommit {
            context_id: 0,
            serial: 0,
            text: String::from("xy"),
        };
        assert!(handle_text_field_text_input(&view, &mut object, &commit));
        assert_eq!(state.get(), "aéxy👍🏽");
        assert_eq!(object.accessibility_text().0.as_str(), "•••••");
        // Positions from outside are among the dots.
        let selection = Event::TextInputSelection {
            anchor_byte: 3,
            cursor_byte: 9,
        };
        assert!(handle_text_field_text_input(&view, &mut object, &selection));
        assert!(key(&mut object, KeyCode::Backspace));
        assert_eq!(state.get(), "ay👍🏽");
        delete_surrounding_text(&view, &mut object, 3, 3);
        assert_eq!(state.get(), "👍🏽");
        // The pointer, too, and a double click does not show where words end.
        let x = object.layout.text_origin_x;
        assert!(handle_primary_click(&mut object, x + 100.0, 20.0, 1));
        assert_eq!(object.selection.caret.byte, state.get().len());
        assert!(handle_primary_click(&mut object, x, 20.0, 1));
        assert_eq!(object.selection.caret.byte, 0);
        assert!(handle_primary_click(&mut object, x, 20.0, 2));
        assert_eq!(object.selection.caret.byte, state.get().len());
        object.set_preedit_state("ab", 1, 1, &[]);
        assert_eq!(object.preedit, "••");
        assert_eq!(object.preedit_cursor_byte, 3);
        // It can be shown for a while.
        object.update(&view.clone().secure(false));
        assert_eq!(object.accessibility_text().0.as_str(), "👍🏽");
    }
}

#[cfg(test)]
#[path = "text_field_tests.rs"]
mod field_tests;
