//! Descriptions that elements give of themselves.

use crate::accessibility::AccessibilityId;
use crate::geometry::{Point, Rect};
use crate::views::{TextDocument, TextSelection};
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;

/// What a node is, independent of how it looks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AccessibilityRole {
    /// A container. Without a label or an action its children stand alone.
    #[default]
    Group,
    /// The root of every tree.
    Window,
    /// Static text, held in the label.
    Text,
    /// Text that names the section after it.
    Heading,
    Button,
    Link,
    /// An on/off control.
    Switch,
    /// Without `toggled`, only some of what it stands for is on.
    CheckBox,
    /// The options of which one is chosen, and one of them.
    RadioGroup,
    RadioButton,
    Slider,
    /// A number that changes in steps.
    Stepper,
    ProgressIndicator,
    /// Where a value is within a range, for something other than progress.
    Meter,
    /// Single-line text entry.
    TextField,
    /// Single-line text entry that shows dots.
    PasswordField,
    SearchField,
    /// Multi-line text entry.
    TextArea,
    /// A picture. It is left out of the tree unless it has a label or an action.
    Image,
    List,
    ListItem,
    /// Items that can contain others, as in a file browser.
    Tree,
    TreeItem,
    /// Rows of cells below column headers.
    Table,
    ColumnHeader,
    Row,
    Cell,
    TabList,
    Tab,
    /// A control showing one choice of a popup list.
    ComboBox,
    ListBox,
    ListBoxOption,
    MenuBar,
    Menu,
    MenuItem,
    ScrollView,
    /// Content above the window that takes its input.
    Dialog,
    /// A dialog asking for an answer. For other announcements see
    /// [`AccessibilityLive`].
    Alert,
    /// A grid of character cells.
    Terminal,
}

/// A set of actions a node offers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct AccessibilityActions(u16);

impl AccessibilityActions {
    pub const NONE: Self = Self(0);
    /// [`AccessibilityAction::Activate`].
    pub const ACTIVATE: Self = Self(1);
    /// [`AccessibilityAction::Focus`].
    pub const FOCUS: Self = Self(1 << 1);
    /// [`AccessibilityAction::Expand`] and [`AccessibilityAction::Collapse`].
    pub const EXPAND: Self = Self(1 << 2);
    /// [`AccessibilityAction::Increment`] and [`AccessibilityAction::Decrement`].
    pub const ADJUST: Self = Self(1 << 3);
    /// [`AccessibilityAction::SetValue`].
    pub const SET_VALUE: Self = Self(1 << 4);
    /// [`AccessibilityAction::SetText`], [`AccessibilityAction::ReplaceSelection`]
    /// and [`AccessibilityAction::SetSelection`].
    pub const EDIT_TEXT: Self = Self(1 << 5);
    /// [`AccessibilityAction::ScrollTo`] and [`AccessibilityAction::ScrollPages`].
    pub const SCROLL: Self = Self(1 << 6);

    /// [`AccessibilityAction::ShowMenu`].
    pub const SHOW_MENU: Self = Self(1 << 7);

    /// Every action of both sets.
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Whether all of `other` is offered.
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

/// Something assistive technology asks a node to do.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum AccessibilityAction {
    /// The primary action, as a click or tap would do it.
    Activate,
    /// Take keyboard focus.
    Focus,
    Expand,
    Collapse,
    Increment,
    Decrement,
    /// Set a numeric value within the node's range.
    SetValue(f32),
    /// Replace all text.
    SetText(String),
    /// Replace the selected text, or insert at the caret.
    ReplaceSelection(String),
    SetSelection(TextSelection),
    /// Scroll to an offset in logical pixels.
    ScrollTo(Point),
    /// Scroll by a number of viewports on each axis.
    ScrollPages(Point),
    /// Open the context menu.
    ShowMenu,
    /// Scroll every ancestor so that the node can be seen. Any node takes it.
    ScrollIntoView,
}

impl AccessibilityAction {
    /// The set a node must offer to receive this action.
    pub const fn required(&self) -> AccessibilityActions {
        match self {
            Self::Activate => AccessibilityActions::ACTIVATE,
            Self::Focus => AccessibilityActions::FOCUS,
            Self::Expand | Self::Collapse => AccessibilityActions::EXPAND,
            Self::Increment | Self::Decrement => AccessibilityActions::ADJUST,
            Self::SetValue(_) => AccessibilityActions::SET_VALUE,
            Self::SetText(_) | Self::ReplaceSelection(_) | Self::SetSelection(_) => {
                AccessibilityActions::EDIT_TEXT
            }
            Self::ScrollTo(_) | Self::ScrollPages(_) => AccessibilityActions::SCROLL,
            Self::ShowMenu => AccessibilityActions::SHOW_MENU,
            Self::ScrollIntoView => AccessibilityActions::NONE,
        }
    }
}

/// An action and the node it is for.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct AccessibilityActionRequest {
    pub target: AccessibilityId,
    pub action: AccessibilityAction,
}

impl AccessibilityActionRequest {
    /// For a platform backend.
    pub const fn new(target: AccessibilityId, action: AccessibilityAction) -> Self {
        Self { target, action }
    }
}

/// A number within bounds.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct AccessibilityRange {
    pub value: f32,
    pub min: f32,
    pub max: f32,
    /// The change one increment makes.
    pub step: f32,
}

impl AccessibilityRange {
    /// A value between `min` and `max` that one increment changes by `step`.
    pub const fn new(value: f32, min: f32, max: f32, step: f32) -> Self {
        Self {
            value,
            min,
            max,
            step,
        }
    }
}

/// The scroll offset and its largest value on each axis.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct AccessibilityScroll {
    pub offset: Point,
    pub max: Point,
}

impl AccessibilityScroll {
    /// Content scrolled by `offset`, which can go up to `max`.
    pub const fn new(offset: Point, max: Point) -> Self {
        Self { offset, max }
    }
}

/// Text that can be read by character, and its selection.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct AccessibilityText {
    pub document: TextDocument,
    pub selection: TextSelection,
}

impl AccessibilityText {
    /// A text and what is selected in it.
    pub const fn new(document: TextDocument, selection: TextSelection) -> Self {
        Self {
            document,
            selection,
        }
    }
}

impl PartialEq for AccessibilityText {
    fn eq(&self, other: &Self) -> bool {
        self.selection == other.selection
            && (self.document.same_revision(&other.document)
                || self.document.as_str() == other.document.as_str())
    }
}

/// How changes to a node are announced without focus moving there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AccessibilityLive {
    #[default]
    Off,
    /// After the current speech.
    Polite,
    /// Interrupting the current speech.
    Assertive,
}

/// The meaning of one node.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct AccessibilityProperties {
    pub role: AccessibilityRole,
    /// What the node is called, or the content of static text.
    pub label: String,
    /// The current value in words, where a number or state does not say it.
    pub value: String,
    /// What using the node does.
    pub hint: String,
    pub disabled: bool,
    pub selected: Option<bool>,
    pub toggled: Option<bool>,
    pub expanded: Option<bool>,
    pub range: Option<AccessibilityRange>,
    pub scroll: Option<AccessibilityScroll>,
    pub text: Option<AccessibilityText>,
    /// 1 is the most important; zero when it is not known.
    pub heading_level: u8,
    /// How deep an item of a tree is, from 1; zero elsewhere.
    pub level: usize,
    pub live: AccessibilityLive,
    /// Zero-based position and the number of items, when not all are present.
    pub position: Option<(usize, usize)>,
    /// For the column header that orders its table, whether it does so from the
    /// largest to the smallest.
    pub sorted_descending: Option<bool>,
    pub actions: AccessibilityActions,
}

impl AccessibilityProperties {
    pub fn new(role: AccessibilityRole) -> Self {
        Self {
            role,
            ..Self::default()
        }
    }

    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    pub fn value(mut self, value: impl Into<String>) -> Self {
        self.value = value.into();
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = Some(selected);
        self
    }

    /// Offer more actions.
    pub fn actions(mut self, actions: AccessibilityActions) -> Self {
        self.actions = self.actions.union(actions);
        self
    }
}

/// A node that an element draws itself instead of mounting a child for it,
/// such as one tab of a tab bar.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct AccessibilityPart {
    /// Identity among the parts of the element. It must not be zero, which is
    /// the element itself, and must stay the same while the part exists.
    pub part: u32,
    /// Bounds in the element's own coordinates.
    pub bounds: Rect,
    pub properties: AccessibilityProperties,
    pub children: Vec<AccessibilityPart>,
}

impl AccessibilityPart {
    pub fn new(part: u32, bounds: Rect, properties: AccessibilityProperties) -> Self {
        Self {
            part,
            bounds,
            properties,
            children: Vec::new(),
        }
    }
}

/// How an element describes itself. Its child elements describe themselves.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct AccessibilityInfo {
    pub properties: AccessibilityProperties,
    /// Drawn nodes, placed before the child elements.
    pub parts: Vec<AccessibilityPart>,
    /// The part that acts for the element while the element has focus.
    pub focused_part: Option<u32>,
    /// Set when the child elements are items of a longer list.
    pub(crate) items: Option<ListItems>,
    /// The child elements read from the last one, which is drawn on top.
    pub(crate) front_first: bool,
    /// What the element shows of itself, when that is less than its bounds.
    pub(crate) visible: Option<Rect>,
}

/// The mounted range of a virtual list, or the cells of a table row.
#[derive(Clone)]
pub(crate) struct ListItems {
    pub first: usize,
    pub count: usize,
    pub role: AccessibilityRole,
    /// What an item offers itself, whatever it draws.
    pub actions: AccessibilityActions,
    /// None when the list has no selection at all.
    pub selected: Option<IsSelected>,
    /// Whether the items are there to look at only.
    pub disabled: bool,
    /// What else there is to say about an item.
    pub describe: Option<DescribeItem>,
}

pub(crate) type IsSelected = Rc<dyn Fn(usize) -> bool>;
pub(crate) type DescribeItem = Rc<dyn Fn(usize, &mut AccessibilityProperties)>;

impl core::fmt::Debug for ListItems {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ListItems")
            .field("first", &self.first)
            .field("count", &self.count)
            .field("role", &self.role)
            .finish_non_exhaustive()
    }
}

impl From<AccessibilityProperties> for AccessibilityInfo {
    fn from(properties: AccessibilityProperties) -> Self {
        Self {
            properties,
            ..Self::default()
        }
    }
}

impl AccessibilityInfo {
    pub fn parts(mut self, parts: Vec<AccessibilityPart>) -> Self {
        self.parts = parts;
        self
    }
}
