//! Multi-line editable text view.

mod decoration;
mod document;
mod editing;
mod inlay;
mod layout;
pub use inlay::TextInlayHint;
pub(crate) mod paint;
mod selection;
#[cfg(test)]
mod tests;

use alloc::borrow::Cow;
use alloc::boxed::Box;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;

use decoration::{DecorationIndex, TextDecorations};
pub use decoration::{TextDiagnosticSpan, TextStyleSpan};

pub use document::{EditDelta, TextDocument, TextPosition};
pub(crate) use editing::{
    advance_text_selection_drag, apply_text_edit, handle_text_view_focus,
    handle_text_view_keyboard, handle_text_view_mouse, handle_text_view_scroll_gesture,
    handle_text_view_text_input, handle_text_view_touch, text_edit_state,
};
pub use layout::{TextViewLayout, VisualLine};
pub use selection::{TabMode, TextSelection, TextViewScroll, WrapMode};

use crate::buffer::Buffer;
use crate::color::{AdaptiveColor, Color, ColorPalette, SystemColor};
use crate::element::{
    Element, ElementRenderObject, LayoutConstraints, RenderElement, TextInputElementState,
};
use crate::geometry::{Point, Rect, Size};
use crate::graphics::FontStack;
use crate::renderer::PaintContext;
use crate::state::{Binding, Listenable, State};
use crate::view::View;
use crate::views::editing::History;
use crate::views::style;
use crate::views::style::Glass;

const BORDER_WIDTH: f32 = 1.0;

#[derive(Clone)]
enum TextBinding {
    String(State<String>),
    Document(State<TextDocument>),
}

/// A text hit at a widget-local pointer position.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextViewHit {
    /// Absolute UTF-8 byte offset at the nearest grapheme boundary.
    pub byte_offset: usize,
    /// Pointer coordinates in logical pixels relative to the TextView viewport.
    pub position: Point,
}

/// Multi-line editable text view.
#[derive(Clone)]
pub struct TextView {
    text: TextBinding,
    selection: State<TextSelection>,
    scroll: Option<State<TextViewScroll>>,
    wrap_mode: Option<State<WrapMode>>,
    static_wrap_mode: WrapMode,
    reveal_selection_on_change: bool,
    autofocus: bool,
    automatic_software_keyboard: bool,
    placeholder: String,
    font_size: f32,
    font_stack: Option<Arc<FontStack>>,
    padding: f32,
    tab_mode: TabMode,
    line_numbers: bool,
    current_line_highlight: bool,
    background_color: AdaptiveColor,
    material: Option<Glass>,
    text_color: AdaptiveColor,
    decorations: TextDecorations,
    inlay_hints: Vec<TextInlayHint>,
    placeholder_color: AdaptiveColor,
    selection_color: Option<AdaptiveColor>,
    current_line_color: AdaptiveColor,
    border_color: AdaptiveColor,
    focused_border_color: AdaptiveColor,
    borderless: bool,
    undo: bool,
    on_edit_action: Option<Arc<dyn Fn(crate::clipboard::TextEditAction) + 'static>>,
    on_copy: Option<Arc<dyn for<'a> Fn(Cow<'a, str>) + 'static>>,
    on_paste: Option<Arc<dyn Fn() -> Option<Cow<'static, str>> + 'static>>,
    on_text_change: Option<Arc<dyn Fn(&EditDelta) + 'static>>,
    on_hover: Option<Arc<dyn Fn(Option<TextViewHit>) + 'static>>,
    on_modified_click: Option<Arc<dyn Fn(TextViewHit) + 'static>>,
    caret_rect: Option<State<Rect>>,
}

impl TextView {
    /// Route standard clipboard and selection commands to the host editor.
    /// The host owns asynchronous completion and undo transactions; ScarletUI
    /// does not mutate text or touch the clipboard for these commands.
    /// This takes precedence over `on_copy` and `on_paste`.
    pub fn on_edit_action(
        mut self,
        callback: impl Fn(crate::clipboard::TextEditAction) + 'static,
    ) -> Self {
        self.on_edit_action = Some(Arc::new(callback));
        self
    }

    fn takes_edits_back(&self) -> bool {
        self.undo && self.on_edit_action.is_none()
    }

    /// Whether people can take their edits back with the usual keys, which they
    /// can unless this is off, [`Self::on_edit_action`] is set or a view has a
    /// shortcut with these keys. Changing the text otherwise forgets the edits.
    pub fn undo(mut self, enabled: bool) -> Self {
        self.undo = enabled;
        self
    }

    /// Insert display-only labels at original document byte positions.
    /// Labels participate in wrapping and hit testing, never editing or copying.
    pub fn inlay_hints(mut self, hints: Vec<TextInlayHint>) -> Self {
        self.inlay_hints = hints;
        self
    }

    pub fn text_spans(mut self, spans: Vec<TextStyleSpan>) -> Self {
        self.decorations.foreground =
            DecorationIndex::new(spans.into_iter().map(|span| (span.range, span.color)));
        self
    }

    pub fn diagnostic_spans(mut self, spans: Vec<TextDiagnosticSpan>) -> Self {
        self.decorations.diagnostics =
            DecorationIndex::new(spans.into_iter().map(|span| (span.range, span.color)));
        self
    }

    pub fn borderless(mut self) -> Self {
        self.borderless = true;
        self
    }

    /// Create a text view bound to a string state.
    ///
    /// # Arguments
    ///
    /// * `text` - String state used by the convenience binding path.
    /// * `selection` - Selection state shared with the view.
    ///
    /// # Returns
    ///
    /// A text view configured with default styling and behavior.
    pub fn new(
        text: impl Into<Binding<String>>,
        selection: impl Into<Binding<TextSelection>>,
    ) -> Self {
        Self::base(
            TextBinding::String(text.into().into_state()),
            selection.into().into_state(),
        )
    }

    /// Create a text view bound to a shared immutable document state.
    ///
    /// # Arguments
    ///
    /// * `text` - Document state with shared snapshots and indexed line access.
    /// * `selection` - Selection state shared with the view.
    ///
    /// # Returns
    ///
    /// A text view configured with default styling and behavior.
    pub fn with_document(
        text: impl Into<Binding<TextDocument>>,
        selection: impl Into<Binding<TextSelection>>,
    ) -> Self {
        Self::base(
            TextBinding::Document(text.into().into_state()),
            selection.into().into_state(),
        )
    }

    fn current_selection_color(&self) -> Color {
        self.selection_color.map_or_else(
            || {
                let palette = ColorPalette::current();
                style::text_selection_highlight(
                    palette.primary(),
                    style::surface_color(&palette, style::SurfaceRole::Canvas),
                )
            },
            AdaptiveColor::current,
        )
    }

    fn base(text: TextBinding, selection: State<TextSelection>) -> Self {
        Self {
            text,
            selection,
            scroll: None,
            wrap_mode: None,
            static_wrap_mode: WrapMode::None,
            reveal_selection_on_change: false,
            autofocus: false,
            automatic_software_keyboard: true,
            placeholder: String::new(),
            font_size: 14.0,
            font_stack: None,
            padding: 8.0,
            tab_mode: TabMode::Tab,
            line_numbers: false,
            current_line_highlight: false,
            background_color: SystemColor::Background.into(),
            material: Some(Glass::Editing),
            text_color: SystemColor::Text.into(),
            decorations: TextDecorations::default(),
            inlay_hints: Vec::new(),
            placeholder_color: SystemColor::TextSecondary.into(),
            selection_color: None,
            current_line_color: SystemColor::BackgroundSecondary.into(),
            border_color: SystemColor::Divider.into(),
            focused_border_color: SystemColor::Primary.into(),
            borderless: false,
            undo: true,
            on_edit_action: None,
            on_copy: None,
            on_paste: None,
            on_text_change: None,
            on_hover: None,
            on_modified_click: None,
            caret_rect: None,
        }
    }

    /// Reveal an externally changed selection, for example Find or Undo.
    /// Scroll-only updates leave the caret where it is, so reading another
    /// part of the document never jumps back to the selection.
    pub fn reveal_selection_on_change(mut self, reveal: bool) -> Self {
        self.reveal_selection_on_change = reveal;
        self
    }

    /// Set initial keyboard focus. An unchanged value preserves subsequent
    /// user focus changes; changing the value explicitly requests that focus.
    pub fn autofocus(mut self, autofocus: bool) -> Self {
        self.autofocus = autofocus;
        self
    }

    /// Allow focus to automatically show a software keyboard (default: `true`).
    ///
    /// Setting this to `false` preserves editing, selection, hardware keyboard
    /// input and IME composition. Platforms may still honor explicit requests
    /// to show the keyboard. Rebuilding with a new value updates a focused editor.
    pub fn automatic_software_keyboard(mut self, allow: bool) -> Self {
        self.automatic_software_keyboard = allow;
        self
    }

    /// Bind an external scroll state.
    ///
    /// # Arguments
    ///
    /// * `scroll` - Scroll offset state used by the view.
    ///
    /// # Returns
    ///
    /// The updated text view.
    pub fn scroll_state(mut self, scroll: impl Into<Binding<TextViewScroll>>) -> Self {
        self.scroll = Some(scroll.into().into_state());
        self
    }

    /// Bind an external wrap mode state.
    ///
    /// # Arguments
    ///
    /// * `mode` - Runtime wrap mode state used by the view.
    ///
    /// # Returns
    ///
    /// The updated text view.
    pub fn wrap_mode_state(mut self, mode: impl Into<Binding<WrapMode>>) -> Self {
        self.wrap_mode = Some(mode.into().into_state());
        self
    }

    /// Set a static wrap mode.
    ///
    /// # Arguments
    ///
    /// * `mode` - Wrap mode to use when no wrap mode state is bound.
    ///
    /// # Returns
    ///
    /// The updated text view.
    pub fn wrap_mode(mut self, mode: WrapMode) -> Self {
        self.static_wrap_mode = mode;
        self.wrap_mode = None;
        self
    }

    /// Set placeholder text shown while the document is empty.
    ///
    /// # Arguments
    ///
    /// * `placeholder` - Placeholder text.
    ///
    /// # Returns
    ///
    /// The updated text view.
    pub fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    /// Set the text font size.
    ///
    /// # Arguments
    ///
    /// * `size` - Font size in logical pixels.
    ///
    /// # Returns
    ///
    /// The updated text view.
    pub fn font_size(mut self, size: f32) -> Self {
        self.font_size = size;
        self
    }

    /// Use an explicit primary/fallback stack for this editor's text.
    ///
    /// Applies to document text, line numbers, placeholder and IME composition.
    /// Font sizes remain logical pixels per em. Other views keep their fonts.
    /// Without this override, the text view uses the global default stack.
    pub fn font_stack(mut self, font_stack: FontStack) -> Self {
        self.font_stack = Some(Arc::new(font_stack));
        self
    }

    /// Set the content padding.
    ///
    /// # Arguments
    ///
    /// * `padding` - Uniform padding in logical pixels.
    ///
    /// # Returns
    ///
    /// The updated text view.
    pub fn padding(mut self, padding: f32) -> Self {
        self.padding = padding;
        self
    }

    /// Set tab insertion behavior.
    ///
    /// # Arguments
    ///
    /// * `mode` - Tab insertion mode.
    ///
    /// # Returns
    ///
    /// The updated text view.
    pub fn tab_mode(mut self, mode: TabMode) -> Self {
        self.tab_mode = mode;
        self
    }

    /// Set whether line numbers should be shown.
    ///
    /// # Arguments
    ///
    /// * `enabled` - `true` to show line numbers with at least four digits of
    ///   reserved width, keeping the text origin stable as the document grows.
    ///
    /// # Returns
    ///
    /// The updated text view.
    pub fn line_numbers(mut self, enabled: bool) -> Self {
        self.line_numbers = enabled;
        self
    }

    /// Set whether the current line should be highlighted.
    ///
    /// # Arguments
    ///
    /// * `enabled` - `true` to enable current-line highlighting in later tasks.
    ///
    /// # Returns
    ///
    /// The updated text view.
    pub fn current_line_highlight(mut self, enabled: bool) -> Self {
        self.current_line_highlight = enabled;
        self
    }

    /// Override the editing backdrop material without changing editing or layout.
    pub fn material(mut self, material: style::GlassMaterial) -> Self {
        self.material = Some(material.into());
        self
    }

    /// Set a uniform background color, opting out of the default glass material.
    ///
    /// # Arguments
    ///
    /// * `color` - Background color used to fill the view.
    ///
    /// # Returns
    ///
    /// The updated text view.
    pub fn background(mut self, color: impl Into<AdaptiveColor>) -> Self {
        self.background_color = color.into();
        self.material = None;
        self
    }

    /// Set the main text color.
    ///
    /// # Arguments
    ///
    /// * `color` - Color used for document text and the caret.
    ///
    /// # Returns
    ///
    /// The updated text view.
    pub fn text_color(mut self, color: impl Into<AdaptiveColor>) -> Self {
        self.text_color = color.into();
        self
    }

    /// Set the unfocused border color, opting out of the default glass material.
    ///
    /// # Arguments
    ///
    /// * `color` - Border color used while the view is not focused.
    ///
    /// # Returns
    ///
    /// The updated text view.
    pub fn border_color(mut self, color: impl Into<AdaptiveColor>) -> Self {
        self.border_color = color.into();
        self.material = None;
        self
    }

    /// Set the focused border color, opting out of the default glass material.
    ///
    /// # Arguments
    ///
    /// * `color` - Border color used while the view has keyboard focus.
    ///
    /// # Returns
    ///
    /// The updated text view.
    pub fn focused_border_color(mut self, color: impl Into<AdaptiveColor>) -> Self {
        self.focused_border_color = color.into();
        self.material = None;
        self
    }

    /// Set the selection highlight color.
    ///
    /// # Arguments
    ///
    /// * `color` - Color used behind selected text.
    ///
    /// # Returns
    ///
    /// The updated text view.
    pub fn selection_color(mut self, color: impl Into<AdaptiveColor>) -> Self {
        self.selection_color = Some(color.into());
        self
    }

    /// Set the placeholder text color.
    ///
    /// # Arguments
    ///
    /// * `color` - Color used for placeholder text and line numbers.
    ///
    /// # Returns
    ///
    /// The updated text view.
    pub fn placeholder_color(mut self, color: impl Into<AdaptiveColor>) -> Self {
        self.placeholder_color = color.into();
        self
    }

    /// Set the current-line highlight color.
    ///
    /// # Arguments
    ///
    /// * `color` - Color used to highlight the caret line.
    ///
    /// # Returns
    ///
    /// The updated text view.
    pub fn current_line_color(mut self, color: impl Into<AdaptiveColor>) -> Self {
        self.current_line_color = color.into();
        self
    }

    /// Set a callback invoked when text is copied.
    ///
    /// # Arguments
    ///
    /// * `callback` - Function that receives the copied text.
    ///
    /// # Returns
    ///
    /// The updated text view.
    pub fn on_copy(mut self, callback: impl for<'a> Fn(Cow<'a, str>) + 'static) -> Self {
        self.on_copy = Some(Arc::new(callback));
        self
    }

    /// Set a callback invoked when paste text is requested.
    ///
    /// # Arguments
    ///
    /// * `callback` - Function that returns paste text when available.
    ///
    /// # Returns
    ///
    /// The updated text view.
    pub fn on_paste(mut self, callback: impl Fn() -> Option<Cow<'static, str>> + 'static) -> Self {
        self.on_paste = Some(Arc::new(callback));
        self
    }

    /// Set a callback invoked after text edits.
    ///
    /// # Arguments
    ///
    /// * `callback` - Function that receives the edit delta.
    ///
    /// # Returns
    ///
    /// The updated text view.
    pub fn on_text_change(mut self, callback: impl Fn(&EditDelta) + 'static) -> Self {
        self.on_text_change = Some(Arc::new(callback));
        self
    }

    /// Observe pointer movement without changing selection. Receives `None`
    /// on exit or outside editable content. Use captured `State` for updates;
    /// applications own hover delays and cancellation.
    pub fn on_hover(mut self, callback: impl Fn(Option<TextViewHit>) + 'static) -> Self {
        self.on_hover = Some(Arc::new(callback));
        self
    }

    /// Handle a primary-modifier left press (Command on macOS, Control elsewhere).
    /// Installing this callback consumes that press without moving the selection.
    pub fn on_modified_click(mut self, callback: impl Fn(TextViewHit) + 'static) -> Self {
        self.on_modified_click = Some(Arc::new(callback));
        self
    }

    /// Publish the caret rectangle in widget-local logical pixels after geometry
    /// changes. Writes only when different; this output is not a view listenable.
    /// Anchor overlays to this state without reserving editor layout space.
    pub fn caret_rect_state(mut self, rect: impl Into<Binding<Rect>>) -> Self {
        self.caret_rect = Some(rect.into().into_state());
        self
    }

    /// Return the bound string state when using the convenience constructor.
    ///
    /// # Returns
    ///
    /// `Some` for `TextView::new`, otherwise `None`.
    pub fn text_state(&self) -> Option<&State<String>> {
        match &self.text {
            TextBinding::String(text) => Some(text),
            TextBinding::Document(_) => None,
        }
    }

    /// Return the bound document state when using the document constructor.
    ///
    /// # Returns
    ///
    /// `Some` for `TextView::with_document`, otherwise `None`.
    pub fn document_state(&self) -> Option<&State<TextDocument>> {
        match &self.text {
            TextBinding::String(_) => None,
            TextBinding::Document(text) => Some(text),
        }
    }

    /// Return the selection state.
    ///
    /// # Returns
    ///
    /// The selection state bound to this text view.
    pub fn selection_state(&self) -> &State<TextSelection> {
        &self.selection
    }
}

impl View for TextView {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::new(
            self.clone(),
            TextViewRenderObject::from_view(self),
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        let mut listenables: Vec<&dyn Listenable> = Vec::new();
        match &self.text {
            TextBinding::String(text) => listenables.push(text),
            TextBinding::Document(text) => listenables.push(text),
        }
        listenables.push(&self.selection);
        if let Some(scroll) = self.scroll.as_ref() {
            listenables.push(scroll);
        }
        if let Some(wrap_mode) = self.wrap_mode.as_ref() {
            listenables.push(wrap_mode);
        }
        listenables
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Render object shell for [`TextView`].
pub struct TextViewRenderObject {
    text_document: TextDocument,
    selection: TextSelection,
    scroll: TextViewScroll,
    // Preserve the requested offset across intermediate parent measurement passes.
    requested_scroll: TextViewScroll,
    scroll_state: Option<State<TextViewScroll>>,
    wrap_mode: WrapMode,
    preedit: String,
    preedit_cursor_byte: u32,
    preedit_anchor_byte: u32,
    preedit_spans: Vec<u8>,
    history: History,
    focused: bool,
    autofocus: bool,
    automatic_software_keyboard: bool,
    dragging: bool,
    drag_pointer: Option<Point>,
    pub(crate) pointer_modifiers: crate::event::KeyModifiers,
    caret_rect: Option<State<Rect>>,
    desired_x: Option<f32>,
    size: Size,
    layout: TextViewLayout,
    keyboard_bottom: Option<f32>,
    placeholder: String,
    font_size: f32,
    font_stack: Option<Arc<FontStack>>,
    padding: f32,
    tab_mode: TabMode,
    line_numbers: bool,
    current_line_highlight: bool,
    background_color: Color,
    material: Option<style::GlassMaterial>,
    text_color: Color,
    decorations: TextDecorations,
    inlay_hints: Vec<TextInlayHint>,
    placeholder_color: Color,
    selection_color: Color,
    current_line_color: Color,
    border_color: Color,
    focused_border_color: Color,
    borderless: bool,
}

impl TextViewRenderObject {
    /// The document, its selection and the placeholder.
    pub(crate) fn accessibility_text(&self) -> (&TextDocument, TextSelection, &str) {
        (&self.text_document, self.selection, &self.placeholder)
    }

    /// The measured visual lines used by painting and hit testing.
    /// Parent layout containers may inspect this after laying out the text view
    /// to synchronize an overview or ruler without measuring the document again.
    pub fn text_layout(&self) -> &TextViewLayout {
        &self.layout
    }

    /// Create a render object from a text view.
    ///
    /// # Arguments
    ///
    /// * `view` - Source view used to initialize the render object shell.
    ///
    /// # Returns
    ///
    /// A render object shell with no layout or paint output yet.
    pub fn from_view(view: &TextView) -> Self {
        let text_document = match &view.text {
            TextBinding::String(text) => TextDocument::from_str(&text.get()),
            TextBinding::Document(text) => text.get(),
        };
        let scroll = view
            .scroll
            .as_ref()
            .map(State::get)
            .unwrap_or_else(TextViewScroll::default);
        let wrap_mode = view
            .wrap_mode
            .as_ref()
            .map(State::get)
            .unwrap_or(view.static_wrap_mode);
        // The first real constraints determine wrapping. Avoid laying out the
        // entire document into one-pixel rows while constructing the shell.
        let layout = TextViewLayout::compute_with_font_stack(
            &TextDocument::new(),
            view.font_size,
            view.padding,
            wrap_mode,
            Size::ZERO,
            TextViewScroll::default(),
            view.line_numbers,
            view.font_stack.as_ref(),
        );

        let requested_selection = view.selection.get();
        let selection = TextSelection {
            anchor: text_document.clamp_position(requested_selection.anchor),
            caret: text_document.clamp_position(requested_selection.caret),
        };

        Self {
            text_document,
            selection,
            scroll,
            requested_scroll: scroll,
            scroll_state: view.scroll.clone(),
            wrap_mode,
            preedit: String::new(),
            preedit_cursor_byte: 0,
            preedit_anchor_byte: 0,
            preedit_spans: Vec::new(),
            history: History::default(),
            focused: view.autofocus,
            autofocus: view.autofocus,
            automatic_software_keyboard: view.automatic_software_keyboard,
            dragging: false,
            drag_pointer: None,
            pointer_modifiers: crate::event::KeyModifiers::empty(),
            caret_rect: view.caret_rect.clone(),
            desired_x: None,
            size: Size::ZERO,
            layout,
            keyboard_bottom: None,
            placeholder: view.placeholder.clone(),
            font_size: view.font_size,
            font_stack: view.font_stack.clone(),
            padding: view.padding,
            tab_mode: view.tab_mode,
            line_numbers: view.line_numbers,
            current_line_highlight: view.current_line_highlight,
            background_color: view.background_color.current(),
            material: view.material.map(Glass::current),
            text_color: view.text_color.current(),
            decorations: view.decorations.clone(),
            inlay_hints: view.inlay_hints.clone(),
            placeholder_color: view.placeholder_color.current(),
            selection_color: view.current_selection_color(),
            current_line_color: view.current_line_color.current(),
            border_color: view.border_color.current(),
            focused_border_color: view.focused_border_color.current(),
            borderless: view.borderless,
        }
    }

    pub(crate) fn compute_layout(&mut self) {
        if self.layout.inlay_hints != self.inlay_hints
            || !self.layout.matches_with_font_stack(
                &self.text_document,
                self.font_size,
                self.padding,
                self.wrap_mode,
                self.size,
                self.line_numbers,
                self.font_stack.as_ref(),
            )
        {
            let document = self.layout.document.clone();
            let only_edited = self.inlay_hints.is_empty()
                && self.layout.matches_with_font_stack(
                    &document,
                    self.font_size,
                    self.padding,
                    self.wrap_mode,
                    self.size,
                    self.line_numbers,
                    self.font_stack.as_ref(),
                );
            if !(only_edited && self.layout.apply_edit(&self.text_document)) {
                self.layout = TextViewLayout::compute_with_inlay_hints_reusing(
                    &self.text_document,
                    self.font_size,
                    self.padding,
                    self.wrap_mode,
                    self.size,
                    self.scroll,
                    self.line_numbers,
                    self.font_stack.as_ref(),
                    &self.inlay_hints,
                    Some(&self.layout),
                );
            }
        }
        self.layout.set_viewport(self.size);
        self.layout.viewport_height = (self.visible_bottom() - self.padding * 2.0).max(1.0);
        let base_width = match self.wrap_mode {
            WrapMode::None => self.layout.max_line_width,
            WrapMode::Soft | WrapMode::Code | WrapMode::CodeAnywhere => self.layout.viewport_width,
        };
        self.layout.content_width = base_width;
        if !self.preedit.is_empty() {
            // Composition is painted inline without changing document byte
            // ranges. Allow a temporary horizontal reveal even on wrapped rows.
            let caret = self.cursor_rect();
            let preedit_width = self.layout.measure_text(&self.preedit).0 as f32;
            let composition_end = caret.origin.x + self.layout.scroll.x - self.layout.text_origin_x
                + preedit_width
                + caret.size.width;
            self.layout.content_width = base_width.max(composition_end);
        }
        self.scroll = self.layout.set_scroll(self.requested_scroll);
    }

    pub(crate) fn selection_drag_velocity(&self) -> Point {
        let Some(point) = self.drag_pointer.filter(|_| self.dragging && self.focused) else {
            return Point::ZERO;
        };
        let edge_speed = |value: f32, start: f32, end: f32| {
            ((value - value.clamp(start, end.max(start))) * 12.0).clamp(-1800.0, 1800.0)
        };
        Point::new(
            edge_speed(
                point.x,
                self.layout.text_origin_x,
                self.size.width - self.padding,
            ),
            edge_speed(point.y, self.padding, self.visible_bottom() - self.padding),
        )
    }

    pub(crate) fn selection_drag_needs_animation(&self) -> bool {
        let speed = self.selection_drag_velocity();
        let next = self.layout.clamp_scroll(TextViewScroll {
            x: self.scroll.x + speed.x,
            y: self.scroll.y + speed.y,
        });
        next != self.scroll
    }

    pub(super) fn visible_bottom(&self) -> f32 {
        self.keyboard_bottom
            .unwrap_or(self.size.height)
            .min(self.size.height)
    }

    fn publish_caret_rect(&self) {
        if let Some(state) = &self.caret_rect {
            let rect = self.text_input_cursor_rect();
            if state.get() != rect {
                state.set(rect);
            }
        }
    }

    /// Resolve a pointer hit without changing selection or scrolling.
    pub fn hit_at_point(&self, position: Point) -> Option<TextViewHit> {
        if !Rect::new(Point::ZERO, self.size).contains(position) {
            return None;
        }
        self.hit_test(position).map(|hit| TextViewHit {
            byte_offset: self.text_document.clamp_position(hit).byte,
            position,
        })
    }

    /// Convert a widget-local point to a text position.
    ///
    /// # Arguments
    ///
    /// * `point` - Widget-local point to test.
    ///
    /// # Returns
    ///
    /// The nearest text position, or `None` when outside editable content.
    pub fn hit_test(&self, point: Point) -> Option<TextPosition> {
        self.layout.hit_test(point)
    }

    /// Return the current caret rectangle for IME positioning.
    ///
    /// # Returns
    ///
    /// A widget-local caret rectangle.
    pub fn cursor_rect(&self) -> Rect {
        self.layout
            .cursor_rect(self.selection.caret, &self.text_document)
    }

    fn text_input_cursor_rect(&self) -> Rect {
        let mut cursor_rect = self.cursor_rect();
        if !self.preedit.is_empty() {
            let prefix = preedit_prefix(&self.preedit, self.preedit_anchor_byte);
            cursor_rect.origin.x += self.layout.measure_text(prefix).0 as f32;
        }
        cursor_rect
    }

    /// Return whether this text view currently has keyboard focus.
    ///
    /// # Returns
    ///
    /// `true` when focused.
    pub(crate) fn is_focused(&self) -> bool {
        self.focused
    }

    /// Set the keyboard focus state.
    ///
    /// # Arguments
    ///
    /// * `focused` - New focus state.
    pub(crate) fn set_focused(&mut self, focused: bool) {
        self.focused = focused;
        if !focused {
            self.dragging = false;
            self.drag_pointer = None;
            self.clear_preedit();
        }
    }

    /// Return the active IME preedit text.
    ///
    /// # Returns
    ///
    /// The current preedit string.
    pub(crate) fn preedit(&self) -> &str {
        &self.preedit
    }

    /// Return the IME preedit cursor byte offset.
    ///
    /// # Returns
    ///
    /// Cursor byte offset within the preedit string.
    pub(crate) fn preedit_cursor_byte(&self) -> u32 {
        self.preedit_cursor_byte
    }

    /// Update the active IME preedit state.
    ///
    /// # Arguments
    ///
    /// * `preedit` - Preedit string to render inline at the caret.
    /// * `cursor_byte` - Cursor byte offset within `preedit`.
    /// * `anchor_byte` - Anchor byte offset within `preedit`.
    /// * `spans` - Serialized preedit span styling data.
    pub(crate) fn set_preedit_state(
        &mut self,
        preedit: &str,
        cursor_byte: u32,
        anchor_byte: u32,
        spans: &[u8],
    ) {
        self.preedit.clear();
        self.preedit.push_str(preedit);
        self.preedit_cursor_byte = clamp_byte_boundary(preedit, cursor_byte);
        self.preedit_anchor_byte = clamp_byte_boundary(preedit, anchor_byte);
        self.preedit_spans.clear();
        self.preedit_spans.extend_from_slice(spans);
        self.compute_layout();
        self.publish_caret_rect();
    }

    /// Clear the active IME preedit state.
    pub(crate) fn clear_preedit(&mut self) {
        let had_preedit = !self.preedit.is_empty();
        self.preedit.clear();
        self.preedit_cursor_byte = 0;
        self.preedit_anchor_byte = 0;
        self.preedit_spans.clear();
        if had_preedit {
            self.compute_layout();
            self.publish_caret_rect();
        }
    }

    /// Return the text-input state exposed to platform IME backends.
    ///
    /// # Returns
    ///
    /// Cursor rectangle, surrounding text, and selection byte offsets.
    pub(crate) fn text_input_state(&self) -> TextInputElementState {
        TextInputElementState {
            editor_id: None,
            input_rect: Rect::new(Point::ZERO, self.size),
            cursor_rect: self.text_input_cursor_rect(),
            surrounding_text: self.text_document.as_str().into_owned(),
            cursor_byte: self.selection.caret.byte as u32,
            anchor_byte: self.selection.anchor.byte as u32,
            automatic_software_keyboard: self.automatic_software_keyboard,
        }
    }
}

impl ElementRenderObject for TextViewRenderObject {
    fn accepts_touch_scroll(&self) -> bool {
        self.layout.content_width > self.layout.viewport_width
            || self.layout.content_height > self.layout.viewport_height
    }

    fn captures_wheel_event(&self, event: &crate::event::MouseEvent) -> bool {
        let crate::event::MouseEvent::Wheel {
            delta_x, delta_y, ..
        } = *event
        else {
            return false;
        };
        // Only the way that the gesture mainly goes. A little text that is wider
        // than the view must not hold up the page.
        let is_sideways = delta_x.abs() > delta_y.abs();
        let from = self.layout.clamp_scroll(self.scroll);
        let to = self.layout.clamp_scroll(TextViewScroll {
            x: from.x - if is_sideways { delta_x } else { 0.0 },
            y: from.y - if is_sideways { 0.0 } else { delta_y },
        });
        (to.x - from.x).abs().max((to.y - from.y).abs()) > 0.01
    }

    fn avoid_input_occlusion(
        &mut self,
        occlusion: Option<Rect>,
        _caret: Option<Rect>,
        reveal: bool,
    ) -> bool {
        let before = (self.keyboard_bottom, self.scroll);
        self.keyboard_bottom = occlusion
            .filter(|area| {
                self.focused
                    && area.size.width > 0.
                    && area.size.height > 0.
                    && area.origin.x < self.size.width
                    && area.origin.x + area.size.width > 0.
                    && area.origin.y >= self.padding * 2. + self.layout.line_height
                    && area.origin.y < self.size.height
            })
            .map(|area| area.origin.y);
        self.compute_layout();
        if self.keyboard_bottom.is_some() && (reveal || before.0 != self.keyboard_bottom) {
            let caret = self.text_input_cursor_rect();
            let bottom = self.visible_bottom() - self.padding;
            let mut requested = self.scroll;
            if caret.origin.y + caret.size.height > bottom {
                requested.y += caret.origin.y + caret.size.height - bottom;
            } else if caret.origin.y < self.padding {
                requested.y -= self.padding - caret.origin.y;
            }
            self.scroll = self.layout.set_scroll(requested);
        }
        self.requested_scroll = self.scroll;
        if before.1 != self.scroll {
            if let Some(state) = &self.scroll_state {
                state.set(self.scroll);
            }
            self.publish_caret_rect();
        }
        before != (self.keyboard_bottom, self.scroll)
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        let desired = Size::new(
            if constraints.max_width.is_finite() {
                constraints.max_width
            } else if constraints.grows_width() {
                constraints.min_width
            } else {
                400.0
            },
            if constraints.max_height.is_finite() {
                constraints.max_height
            } else if constraints.grows_height() {
                constraints.min_height
            } else {
                300.0
            },
        );
        self.size = constraints.constrain(desired);
        self.compute_layout();
        self.size
    }

    fn flush_layout_notifications(&mut self) {
        // Only the final viewport may commit a clamp (for example after resize).
        self.requested_scroll = self.scroll;
        if let Some(state) = &self.scroll_state {
            if state.get() != self.scroll {
                state.set(self.scroll);
            }
        }
        self.publish_caret_rect();
    }

    fn size(&self) -> Size {
        self.size
    }

    fn render(&mut self) {}

    fn hit_test(&self, point: Point) -> bool {
        Rect::new(Point::ZERO, self.size).contains(point)
    }

    fn reads_backdrop(&self) -> bool {
        self.material.is_some() && !self.borderless
    }

    fn paint<'a>(&'a self, ctx: &mut PaintContext<'a>, origin: Point) -> bool {
        let paint_content = if let Some(material) = self.material.filter(|_| !self.borderless) {
            style::paint_glass_material(
                ctx,
                Rect::new(origin, self.size),
                style::metrics().control_radius,
                material,
            );
            if self.focused {
                style::glass_control_focus(ctx, Rect::new(origin, self.size), material);
            }
            paint::paint_text_view_content_with_decorations
        } else {
            paint::paint_text_view_with_decorations
        };
        paint_content(
            ctx,
            origin,
            self.size,
            &self.layout,
            &self.text_document,
            self.selection,
            self.focused,
            self.font_size,
            self.padding,
            if self.material.is_some() && !self.borderless {
                Color::CLEAR
            } else {
                self.background_color
            },
            self.text_color,
            self.placeholder_color,
            self.selection_color,
            self.current_line_color,
            self.border_color,
            self.focused_border_color,
            &self.placeholder,
            self.preedit(),
            self.preedit_cursor_byte(),
            &self.preedit_spans,
            self.line_numbers,
            self.current_line_highlight,
            &self.decorations,
            self.borderless,
        );
        true
    }

    fn get_buffer(&self) -> Option<&Buffer> {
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
        let Some(view) = new_view.as_any().downcast_ref::<TextView>() else {
            return crate::element::UpdateResult::Replaced;
        };
        let mut changed = self.autofocus != view.autofocus;
        if self.autofocus != view.autofocus {
            self.set_focused(view.autofocus);
            self.autofocus = view.autofocus;
        }
        match &view.text {
            TextBinding::String(text) => {
                let text = text.get();
                if self.text_document.as_str().as_ref() != text {
                    self.text_document = TextDocument::from_str(&text);
                    self.history.clear();
                    changed = true;
                }
            }
            TextBinding::Document(text) => {
                let document = text.get();
                if !self.text_document.same_revision(&document) {
                    self.history.clear();
                    changed = true;
                }
                self.text_document = document;
            }
        }
        let requested_selection = view.selection.get();
        let selection = TextSelection {
            anchor: self
                .text_document
                .clamp_position(requested_selection.anchor),
            caret: self.text_document.clamp_position(requested_selection.caret),
        };
        let selection_changed = self.selection != selection;
        changed |= selection_changed;
        self.selection = selection;
        if let Some(scroll) = &view.scroll {
            let requested = scroll.get();
            changed |= self.requested_scroll != requested;
            self.requested_scroll = requested;
        }
        self.scroll_state = view.scroll.clone();
        let wrap_mode = view
            .wrap_mode
            .as_ref()
            .map(State::get)
            .unwrap_or(view.static_wrap_mode);
        let font_changed = self.font_stack.as_deref().map(FontStack::cache_id)
            != view.font_stack.as_deref().map(FontStack::cache_id);
        changed |= self.wrap_mode != wrap_mode
            || self.automatic_software_keyboard != view.automatic_software_keyboard
            || self.placeholder != view.placeholder
            || self.font_size != view.font_size
            || font_changed
            || self.padding != view.padding
            || self.tab_mode != view.tab_mode
            || self.line_numbers != view.line_numbers
            || self.current_line_highlight != view.current_line_highlight
            || self.background_color != view.background_color.current()
            || self.material != view.material.map(Glass::current)
            || self.text_color != view.text_color.current()
            || self.decorations != view.decorations
            || self.inlay_hints != view.inlay_hints
            || self.placeholder_color != view.placeholder_color.current()
            || self.selection_color != view.current_selection_color()
            || self.current_line_color != view.current_line_color.current()
            || self.border_color != view.border_color.current()
            || self.focused_border_color != view.focused_border_color.current()
            || self.borderless != view.borderless;
        self.wrap_mode = wrap_mode;
        self.caret_rect = view.caret_rect.clone();
        self.automatic_software_keyboard = view.automatic_software_keyboard;
        self.placeholder.clone_from(&view.placeholder);
        self.font_size = view.font_size;
        self.font_stack.clone_from(&view.font_stack);
        self.padding = view.padding;
        self.tab_mode = view.tab_mode;
        self.line_numbers = view.line_numbers;
        self.current_line_highlight = view.current_line_highlight;
        self.background_color = view.background_color.current();
        self.material = view.material.map(Glass::current);
        self.text_color = view.text_color.current();
        self.decorations = view.decorations.clone();
        self.inlay_hints = view.inlay_hints.clone();
        self.placeholder_color = view.placeholder_color.current();
        self.selection_color = view.current_selection_color();
        self.current_line_color = view.current_line_color.current();
        self.border_color = view.border_color.current();
        self.focused_border_color = view.focused_border_color.current();
        self.borderless = view.borderless;
        // Binding identities and callbacks may change without changing pixels.
        // Refresh those above and publish to a newly bound caret output, but
        // retain a valid recording/layout on unrelated parent rebuilds.
        changed |= !self.layout.matches_with_font_stack(
            &self.text_document,
            self.font_size,
            self.padding,
            self.wrap_mode,
            self.size,
            self.line_numbers,
            self.font_stack.as_ref(),
        );
        // Internal navigation can stage a scroll request without a bound State.
        // Apply any effective pending movement before declaring a visual no-op.
        changed |= self.layout.clamp_scroll(self.requested_scroll) != self.scroll;
        if !changed {
            self.publish_caret_rect();
            return crate::element::UpdateResult::NoChange;
        }
        self.compute_layout();
        if font_changed {
            self.desired_x = None;
        }
        if selection_changed {
            self.desired_x = None;
            if view.reveal_selection_on_change {
                editing::ensure_caret_visible(view, self);
            }
        }
        self.publish_caret_rect();
        crate::element::UpdateResult::Updated
    }

    fn update_needs_layout(&self) -> bool {
        // TextView fills its constraints; selection, scroll, text and styling
        // only change internal geometry, already refreshed in update(). Avoid
        // re-running ancestor measurement passes on every selection event.
        false
    }
}

fn clamp_byte_boundary(text: &str, byte: u32) -> u32 {
    let mut byte = (byte as usize).min(text.len());
    while byte > 0 && !text.is_char_boundary(byte) {
        byte -= 1;
    }
    byte as u32
}

fn preedit_prefix(preedit: &str, byte: u32) -> &str {
    let byte = clamp_byte_boundary(preedit, byte) as usize;
    &preedit[..byte]
}

#[cfg(test)]
mod material_tests {
    use super::*;
    use crate::renderer::PaintCommand;

    fn view() -> TextView {
        TextView::new(
            State::new(crate::state::generate_state_id(), String::from("one\ntwo")),
            State::new(
                crate::state::generate_state_id(),
                TextSelection::collapsed(0),
            ),
        )
    }

    #[test]
    fn editable_view_filters_before_content_and_preserves_focus_state() {
        let view = view().line_numbers(true);
        let mut object = TextViewRenderObject::from_view(&view);
        object.layout(LayoutConstraints::tight(240.0, 120.0));
        assert!(object.reads_backdrop());
        let mut context = PaintContext::new();
        object.paint(&mut context, Point::ZERO);
        assert!(matches!(context.commands().first(), Some(
            PaintCommand::BackdropFilterRoundedRect { tint, .. }
        ) if *tint == style::GlassMaterial::editing().tint));
        assert!(!context.commands().iter().any(|command| matches!(
            command,
            PaintCommand::FillVerticalGradientRoundedRect { .. }
                | PaintCommand::StrokeRoundedRect { .. }
        )));
        assert!(context.commands().iter().any(|command| matches!(command,
            PaintCommand::DrawText { text, .. } if text == "one"
        )));
        object.focused = true;
        let mut focused = PaintContext::new();
        object.paint(&mut focused, Point::ZERO);
        assert!(matches!(focused.commands().first(), Some(
            PaintCommand::BackdropFilterRoundedRect { tint, .. }
        ) if *tint == style::GlassMaterial::editing().focused_editor().tint));
        object.update(&view.background(Color::CLEAR));
        assert!(!object.reads_backdrop());
        assert!(object.focused);
        assert_eq!(object.size, Size::new(240.0, 120.0));
    }

    #[test]
    fn explicit_editor_colors_are_flat_and_material_can_be_restored() {
        let color = Color::rgb(30u8, 50u8, 70u8);
        let view = view().background(color).border_color(Color::CLEAR);
        let mut object = TextViewRenderObject::from_view(&view);
        object.layout(LayoutConstraints::tight(240.0, 120.0));
        assert!(!object.reads_backdrop());
        let mut context = PaintContext::new();
        object.paint(&mut context, Point::ZERO);
        assert!(matches!(context.commands().first(), Some(
            PaintCommand::FillRoundedRect { color: face, .. }
        ) if *face == color));
        object.focused = true;
        let mut focused = PaintContext::new();
        object.paint(&mut focused, Point::ZERO);
        assert!(!focused.commands().iter().any(|command| matches!(
            command,
            PaintCommand::FillVerticalGradientRoundedRect { .. }
        )));
        object.update(&view.material(style::GlassMaterial::editing()));
        assert!(object.reads_backdrop());
    }
}
