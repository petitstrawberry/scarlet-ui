//! Samples with a state of their own, one for each row of a page.
//!
//! Each reads its state itself, so that using one does not describe the page
//! again. The pages in the parent module say where the rows are.

use super::*;
use scarlet_ui::KeyCode;
use scarlet_ui::file_dialog::{FileDialog, FileDialogError, FileDialogMode, FileDialogOutcome};
use scarlet_ui::views::Truncation;
use std::rc::Rc;

/// The states of the samples. Their ids start at 200, away from those of the
/// pages.
#[derive(Clone)]
pub(super) struct Samples {
    added: State<u32>,
    toasts: State<Vec<Toast>>,
    glass_popover: State<bool>,
    solid_popover: State<bool>,
    command: State<String>,
    starred: State<bool>,
    pointer: State<Option<(f32, f32)>>,
    toppings: State<[bool; 3]>,
    size: State<usize>,
    day: State<Date>,
    weight: State<f32>,
    things: State<Vec<(Icon, &'static str)>>,
    thing: State<Option<usize>>,
    opened: State<String>,
    cities: State<Vec<City>>,
    city: State<Option<usize>>,
    loading_cities: State<bool>,
    marker: State<(i32, i32)>,
    board_focused: State<bool>,
    saved: State<u32>,
    window: State<Option<WindowId>>,
    chosen_file: State<String>,
    transformed: State<bool>,
    shown: State<bool>,
    moved: State<bool>,
    terminal: State<TextGridBuffer>,
    document: State<usize>,
    scheme_toggle: State<bool>,
    scheme_slider: State<f32>,
    code: State<TextDocument>,
    code_selection: State<TextSelection>,
    code_wraps: State<bool>,
    row_in_view: State<Option<usize>>,
    turned: State<usize>,
}

impl Samples {
    pub fn new() -> Self {
        Self {
            added: State::new(StateId::new(200), 0),
            toasts: State::new(StateId::new(201), Vec::new()),
            glass_popover: State::new(StateId::new(202), false),
            solid_popover: State::new(StateId::new(203), false),
            command: State::new(StateId::new(204), String::from("Nothing chosen")),
            starred: State::new(StateId::new(205), true),
            pointer: State::new(StateId::new(206), None),
            toppings: State::new(StateId::new(207), [true, false, true]),
            size: State::new(StateId::new(208), 1),
            day: State::new(StateId::new(209), Date::new(2027, 3, 11).unwrap()),
            weight: State::new(StateId::new(210), 1.25),
            things: State::new(StateId::new(211), THINGS.to_vec()),
            thing: State::new(StateId::new(212), Some(1)),
            opened: State::new(
                StateId::new(213),
                String::from("Arrow keys select, Enter opens"),
            ),
            cities: State::new(StateId::new(214), cities(0..10)),
            city: State::new(StateId::new(215), Some(1)),
            loading_cities: State::new(StateId::new(216), false),
            marker: State::new(StateId::new(217), (2, 1)),
            board_focused: State::new(StateId::new(218), false),
            saved: State::new(StateId::new(219), 0),
            window: State::new(StateId::new(220), None),
            chosen_file: State::new(StateId::new(221), String::from("Nothing chosen")),
            transformed: State::new(StateId::new(222), true),
            shown: State::new(StateId::new(223), true),
            moved: State::new(StateId::new(224), false),
            terminal: State::new(StateId::new(225), terminal()),
            document: State::new(StateId::new(226), 0),
            scheme_toggle: State::new(StateId::new(227), true),
            scheme_slider: State::new(StateId::new(228), 0.6),
            code: State::new(StateId::new(229), TextDocument::from_str(CODE)),
            code_selection: State::new(StateId::new(230), TextSelection::collapsed(0)),
            code_wraps: State::new(StateId::new(231), false),
            row_in_view: State::new(StateId::new(232), Some(0)),
            turned: State::new(StateId::new(233), 0),
        }
    }

    /// The window that owns file dialogs.
    pub fn set_window(&self, window: WindowId) {
        self.window.set(Some(window));
    }

    // Controls

    pub fn spinners() -> impl View + Clone + use<> {
        hstack![
            Spinner::new().size(14.0),
            hstack![
                Spinner::new(),
                Text::new("Loading")
                    .text_style(TextStyle::Callout)
                    .tone(TextTone::Secondary),
            ]
            .spacing(8.0),
            Spinner::new().size(32.0),
        ]
        .spacing(24.0)
    }

    pub fn button_styles(&self) -> impl View + Clone + use<> {
        ButtonStyles {
            added: self.added.clone(),
        }
    }

    pub fn toasts(&self) -> impl View + Clone + use<> {
        let show = |label: &'static str, toast: fn(&State<Vec<Toast>>) -> Toast| {
            let toasts = self.toasts.clone();
            Button::new(label).on_click(move || {
                let toast = toast(&toasts);
                toasts.update(|toasts| toasts.push(toast));
            })
        };
        FlowStack::new((
            show("With undo", |toasts| {
                let toasts = toasts.clone();
                Toast::new("Moved to the bin").action("Undo", move || {
                    toasts.update(|toasts| toasts.push(Toast::new("Moved back")));
                })
            }),
            show("Success", |_| Toast::success("The file was saved")),
            show("Warning", |_| Toast::warning("The disk is almost full")),
            show("Error", |_| Toast::error("No connection")),
        ))
        .spacing(8.0)
        .toasts(self.toasts.clone())
    }

    /// The two materials, each on another side of its button.
    pub fn popover_styles(&self) -> impl View + Clone + use<> {
        let popover = |label: &'static str, shown: &State<bool>, edge| {
            let open = shown.clone();
            Button::new(label)
                .on_click(move || open.set(true))
                .popover(shown.clone(), move || {
                    Text::new("Click elsewhere to close this")
                        .text_style(TextStyle::Callout)
                        .padding(14.0)
                })
                .popover_edge(edge)
                .presentation_label(label)
        };
        hstack![
            popover("Glass, above", &self.glass_popover, Edge::Top),
            popover("Solid, below", &self.solid_popover, Edge::Bottom)
                .panel_style(SurfaceStyle::solid(SystemColor::Surface)),
        ]
        .spacing(8.0)
    }

    pub fn context_menu(&self, width: f32) -> impl View + Clone + use<> {
        MenuCard {
            command: self.command.clone(),
            starred: self.starred.clone(),
            width,
        }
    }

    pub fn hover(&self, width: f32) -> impl View + Clone + use<> {
        HoverCard {
            pointer: self.pointer.clone(),
            width,
        }
    }

    // Inputs

    pub fn choices(&self) -> impl View + Clone + use<> {
        Choices {
            toppings: self.toppings.clone(),
            size: self.size.clone(),
        }
    }

    pub fn calendar(&self) -> impl View + Clone + use<> {
        Calendar::new(self.day.clone()).today(Date::new(2027, 3, 1).unwrap())
    }

    pub fn decimals(&self) -> impl View + Clone + use<> {
        hstack![
            NumberField::new(self.weight.clone())
                .range(0.0..=10.0)
                .step(0.25)
                .decimals(2)
                .frame_width(72.0)
                .accessibility_label("Weight"),
            Stepper::new(self.weight.clone())
                .range(0.0..=10.0)
                .step(0.25)
                .label(|weight| format!("{weight:.2} kg")),
        ]
        .spacing(12.0)
    }

    pub fn grid(&self, width: f32) -> impl View + Clone + use<> {
        let grid = ThingGrid {
            things: self.things.clone(),
            thing: self.thing.clone(),
            opened: self.opened.clone(),
            width,
        };
        Steady {
            width,
            content: grid,
        }
    }

    pub fn sections(&self, width: f32) -> impl View + Clone + use<> {
        let list = CityList {
            cities: self.cities.clone(),
            city: self.city.clone(),
            loading: self.loading_cities.clone(),
            width,
        };
        Steady {
            width,
            content: list,
        }
    }

    pub fn code(&self, width: f32) -> impl View + Clone + use<> {
        CodeSample {
            code: self.code.clone(),
            selection: self.code_selection.clone(),
            wraps: self.code_wraps.clone(),
            width,
        }
    }

    pub fn board(&self) -> impl View + Clone + use<> {
        KeyBoard {
            marker: self.marker.clone(),
            focused: self.board_focused.clone(),
        }
    }

    pub fn shortcut(&self) -> impl View + Clone + use<> {
        ShortcutSample {
            saved: self.saved.clone(),
        }
    }

    pub fn file_dialogs(&self, width: f32) -> impl View + Clone + use<> {
        let ask = |label: &'static str, mode: FileDialogMode| {
            let (window, chosen) = (self.window.clone(), self.chosen_file.clone());
            Button::new(label).on_click(move || {
                let Some(window) = window.get() else { return };
                let chosen = chosen.clone();
                FileDialog::new(mode.clone())
                    .show(window)
                    .on_complete(move |result| {
                        chosen.set(match result {
                            Ok(FileDialogOutcome::Selected(paths)) => paths
                                .iter()
                                .map(|path| path.as_path().display().to_string())
                                .collect::<Vec<_>>()
                                .join("\n"),
                            Ok(_) => String::from("Cancelled"),
                            Err(FileDialogError::Unsupported(_)) => {
                                String::from("There are no file dialogs here")
                            }
                            Err(error) => format!("Not shown: {error}"),
                        });
                    });
            })
        };
        vstack![
            hstack![
                ask("Open...", FileDialogMode::OpenMultiple),
                ask("Folder...", FileDialogMode::OpenFolder),
                ask("Save as...", FileDialogMode::Save),
            ]
            .spacing(8.0),
            Text::from_state(self.chosen_file.clone())
                .text_style(TextStyle::Callout)
                .tone(TextTone::Secondary)
                .line_limit(None)
                .frame_width(width)
                .content_alignment(Alignment::Leading),
        ]
        .spacing(6.0)
        .alignment(Alignment::Leading)
    }

    // Display

    pub fn text_options(width: f32) -> impl View + Clone + use<> {
        let path = |truncation| {
            Text::new("projects/harbour/drawings/lighthouse.svg")
                .text_style(TextStyle::Callout)
                .truncation(truncation)
                .frame_width(width.min(190.0))
                .content_alignment(Alignment::Leading)
        };
        vstack![
            FlowStack::new((
                Text::new("Bold").bold(),
                Text::new("Italic").italic(),
                Text::new("Monospaced").monospaced(),
                Text::new("Colored").color(SystemColor::Primary),
            ))
            .spacing(14.0),
            path(Truncation::Head),
            path(Truncation::Middle),
            path(Truncation::Tail),
            Text::new(
                "At most two lines: what does not fit into them ends with an ellipsis, \
                 however long the rest of the text goes on.",
            )
            .text_style(TextStyle::Callout)
            .tone(TextTone::Secondary)
            .line_limit(Some(2))
            .frame_width(width),
            RichText::new("These lines\nare centered")
                .text_style(TextStyle::Callout)
                .alignment(TextAlignment::Center)
                .frame_width(width),
            RichText::new("These lines\nend on the right")
                .text_style(TextStyle::Callout)
                .alignment(TextAlignment::Trailing)
                .frame_width(width)
                .content_alignment(Alignment::Trailing),
        ]
        .spacing(8.0)
        .alignment(Alignment::Leading)
    }

    pub fn terminal(&self) -> impl View + Clone + use<> {
        TextGrid::new(self.terminal.clone())
            .cell_size(8.0, 17.0)
            .font_size(13.0)
            .background_color(TERMINAL)
            .cursor(Some(TextGridCursor::new(2, 5)))
            .padding(10.0)
            .background(TERMINAL)
            .clip_radius(8.0)
    }

    pub fn image_fits() -> impl View + Clone + use<> {
        let tile = |name, fit| {
            let picture = LANDSCAPE.clone().fit_mode(fit);
            captioned(tile(picture.frame(72.0, 72.0)), name)
        };
        FlowStack::new((
            tile("Contain", ImageFit::Contain),
            tile("Cover", ImageFit::Cover),
            tile("Fill", ImageFit::Fill),
            tile("None", ImageFit::None),
        ))
        .spacing(10.0)
        .line_spacing(10.0)
    }

    /// The first tile stays as it is while a picture is read.
    pub fn image_loading() -> impl View + Clone + use<> {
        let picture = Image::load_with("landscape", || {
            Ok::<_, String>(include_bytes!("../../assets/landscape.svg"))
        });
        let missing = Image::load_with("missing", || Err::<Vec<u8>, _>("There is no picture"));
        FlowStack::new((
            captioned(image_phase(ImagePhase::Loading), "Loading"),
            captioned(
                picture.fit_mode(ImageFit::Cover).phases(image_phase),
                "Ready",
            ),
            captioned(missing.phases(image_phase), "Failed"),
        ))
        .spacing(10.0)
    }

    pub fn effects(&self) -> impl View + Clone + use<> {
        Effects {
            transformed: self.transformed.clone(),
        }
    }

    pub fn clips() -> impl View + Clone + use<> {
        // Larger than its frame, and turned.
        let picture = || {
            LANDSCAPE
                .clone()
                .fit_mode(ImageFit::Cover)
                .frame(64.0, 48.0)
                .scale_effect(1.3)
                .rotation_effect(-12.0)
        };
        FlowStack::new((
            captioned(picture().padding(12.0), "Not clipped"),
            captioned(picture().clip().padding(12.0), "Clipped"),
            captioned(picture().clip_radius(14.0).padding(12.0), "Rounded"),
            captioned(picture().clip_shape(Circle).padding(12.0), "Circle"),
            captioned(picture().clip_shape(Capsule).padding(12.0), "Capsule"),
        ))
        .spacing(6.0)
    }

    pub fn transitions(&self) -> impl View + Clone + use<> {
        Transitions {
            shown: self.shown.clone(),
        }
    }

    pub fn curves(&self, width: f32) -> impl View + Clone + use<> {
        Curves {
            moved: self.moved.clone(),
            width,
        }
    }

    pub fn tags(width: f32) -> impl View + Clone + use<> {
        let tags = [
            "Coast",
            "Harbour",
            "Lighthouse",
            "Boats",
            "Low tide",
            "Sand",
            "Gulls",
            "Evening",
        ];
        let tags = tags.map(|tag| {
            Text::new(tag)
                .text_style(TextStyle::Callout)
                .padding_insets(EdgeInsets::new(10.0, 4.0, 10.0, 4.0))
                .background(SystemColor::SurfaceVariant)
                .clip_radius(12.0)
        });
        FlowStack::new(tags.to_vec())
            .spacing(6.0)
            .line_spacing(6.0)
            .frame_width(width)
            .content_alignment(Alignment::Leading)
    }

    pub fn own_layout(&self) -> impl View + Clone + use<> {
        IconRing {
            turned: self.turned.clone(),
        }
    }

    pub fn geometry_reader(width: f32) -> impl View + Clone + use<> {
        GeometryReader::new(|size| {
            Text::new(format!("{:.0} by {:.0}", size.width, size.height))
                .text_style(TextStyle::Callout)
                .frame(size.width, size.height)
                .background(SystemColor::SurfaceVariant)
        })
        .frame(width, 44.0)
        .clip_radius(8.0)
    }

    pub fn lazy_stack(width: f32) -> impl View + Clone + use<> {
        let messages = LazyVStack::fitting(10_000, 40.0, move |index| {
            let text = match index % 3 {
                0 => "Are you coming?",
                1 => "Yes, but later. The boat leaves at nine, so there is enough time.",
                _ => "Good.",
            };
            Text::new(format!("{}. {text}", index + 1))
                .text_style(TextStyle::Callout)
                .line_limit(None)
                .padding(8.0)
                .frame_width(width - 24.0)
                .content_alignment(Alignment::Leading)
                .background(SystemColor::SurfaceVariant)
                .clip_radius(8.0)
        })
        .spacing(6.0);
        ScrollView::new(messages)
            .vertical()
            .frame(width - 12.0, 130.0)
    }

    pub fn scroll_to(&self, width: f32) -> impl View + Clone + use<> {
        ChosenRow {
            row: self.row_in_view.clone(),
            width,
        }
    }

    pub fn shell(width: f32) -> impl View + Clone + use<> {
        let line = |text: &'static str| Text::new(text).text_style(TextStyle::Callout);
        let lines = (1..=12)
            .map(|number| {
                Text::new(format!("Line {number} passes below the header"))
                    .text_style(TextStyle::Callout)
            })
            .collect::<Vec<_>>();
        let header = HeaderBar::new(
            hstack![
                IconView::new(Icon::Menu2).size(IconSize::Small),
                line("HeaderBar").bold(),
                Spacer::new(),
                IconView::new(Icon::Search).size(IconSize::Small),
            ]
            .spacing(8.0)
            .padding_insets(EdgeInsets::new(12.0, 0.0, 12.0, 0.0)),
        )
        // The corners of the shell go around those of the header.
        .corner_radius(8.0)
        .padding(4.0);
        let sidebar = vstack![line("Inbox"), line("Drafts"), line("Sent")]
            .spacing(10.0)
            .alignment(Alignment::Leading)
            .padding(12.0)
            .frame(76.0, 150.0)
            .content_alignment(Alignment::TopLeading)
            .background(SystemColor::BackgroundTertiary);
        let content = VStack::new(lines)
            .spacing(6.0)
            .alignment(Alignment::Leading)
            .padding(8.0);
        ContentShell::scrolling(ScrollView::new(content).vertical())
            .header(header, 40.0)
            .sidebar(sidebar, 76.0)
            .frame(width, 150.0)
            .clip_radius(12.0)
            .border_rounded(SystemColor::Border, 1.0, 12.0)
    }

    pub fn tab_pane(&self, width: f32) -> impl View + Clone + use<> {
        DocumentPane {
            document: self.document.clone(),
            width,
        }
    }

    pub fn simple_tabs(width: f32) -> impl View + Clone + use<> {
        let page = |text: &'static str| {
            move || {
                Text::new(text)
                    .text_style(TextStyle::Callout)
                    .tone(TextTone::Secondary)
                    .padding(12.0)
            }
        };
        TabView::new(vec![
            TabItem::new("General", page("Without glass, up to the edges")),
            TabItem::new("Colors", page("The other page")),
        ])
        .chrome_style(ChromeStyle::Simple)
        .tab_bar_placement(TabBarPlacement::Top)
        .frame(width, 88.0)
    }

    pub fn vertical_dividers() -> impl View + Clone + use<> {
        let line = || {
            Divider::new()
                .orientation(DividerOrientation::Vertical)
                .frame(1.0, 18.0)
        };
        let text = |text: &'static str| Text::new(text).text_style(TextStyle::Callout);
        hstack![text("Cut"), line(), text("Copy"), line(), text("Paste")]
            .spacing(12.0)
            .alignment(Alignment::Center)
    }

    pub fn elevations() -> impl View + Clone + use<> {
        let card = |name: &'static str, elevation| {
            Surface::new(
                Text::new(name)
                    .text_style(TextStyle::Callout)
                    .frame(72.0, 44.0),
                SurfaceRole::Floating,
            )
            .surface_style(SurfaceStyle::solid(SystemColor::Surface).elevation(elevation))
            .corner_radius(10.0)
        };
        FlowStack::new((
            card("Flat", ElevationRole::Flat),
            card("Raised", ElevationRole::Raised),
            card("Floating", ElevationRole::Floating),
            card("Overlay", ElevationRole::Overlay),
        ))
        .spacing(18.0)
        .line_spacing(18.0)
        .padding(12.0)
    }

    pub fn color_schemes(&self) -> impl View + Clone + use<> {
        let card = |name: &'static str| {
            Surface::new(
                vstack![
                    hstack![
                        Text::new(name)
                            .text_style(TextStyle::Callout)
                            .frame_width(60.0)
                            .content_alignment(Alignment::Leading),
                        Toggle::new(self.scheme_toggle.clone()).accessibility_label(name),
                    ]
                    .spacing(8.0),
                    Slider::new(self.scheme_slider.clone())
                        .accessibility_label(name)
                        .frame_width(110.0),
                ]
                .spacing(10.0)
                .alignment(Alignment::Leading)
                .padding(12.0),
                SurfaceRole::Canvas,
            )
            .corner_radius(10.0)
            .border_rounded(SystemColor::Border, 1.0, 10.0)
        };
        FlowStack::new((
            card("Light").color_scheme(ColorScheme::Light),
            card("Dark").color_scheme(ColorScheme::Dark),
            card("Tinted").tint(AdaptiveColor::new(
                Color::rgb(0x1Fu8, 0x7Au8, 0x5Cu8),
                Color::rgb(0x4Fu8, 0xC0u8, 0x98u8),
            )),
        ))
        .spacing(10.0)
        .line_spacing(10.0)
    }

    pub fn system_colors(width: f32) -> impl View + Clone + use<> {
        let colors = [
            ("Primary", SystemColor::Primary),
            ("Secondary", SystemColor::Secondary),
            ("Accent", SystemColor::Accent),
            ("Success", SystemColor::Success),
            ("Warning", SystemColor::Warning),
            ("Error", SystemColor::Error),
            ("Info", SystemColor::Info),
            ("Text", SystemColor::Text),
            ("Border", SystemColor::Border),
            ("Variant", SystemColor::SurfaceVariant),
        ];
        let swatches = colors.map(|(name, color)| {
            let swatch = Rectangle::new()
                .fill(color)
                .corner_radius(8.0)
                .border(1.0, SystemColor::Border)
                .frame(56.0, 28.0);
            captioned(swatch, name)
        });
        FlowStack::new(swatches.to_vec())
            .spacing(8.0)
            .line_spacing(8.0)
            .frame_width(width)
            .content_alignment(Alignment::Leading)
    }

    /// Pixels that the application computes, here from two waves.
    pub fn pixels() -> impl View + Clone + use<> {
        CanvasView::new(
            160.0,
            64.0,
            Rc::new(|pixels: &mut [u8], width, _| {
                for (index, pixel) in pixels.chunks_exact_mut(4).enumerate() {
                    let (x, y) = (index as u32 % width, index as u32 / width);
                    let wave = (x as f32 * 0.09).sin() + (y as f32 * 0.14 + x as f32 * 0.03).cos();
                    let part = (wave + 2.0) / 4.0;
                    let mix = |from: f32, to: f32| (from + (to - from) * part) as u8;
                    // Blue, green, red and opacity.
                    let color = [mix(140.0, 200.0), mix(60.0, 190.0), mix(70.0, 240.0), 255];
                    pixel.copy_from_slice(&color);
                }
            }),
        )
        .frame(160.0, 64.0)
        .clip_radius(8.0)
    }
}

/// Content that follows from its own states and this width. Describing the page
/// again leaves it alone, while a list would build all its rows anew.
#[derive(Clone)]
struct Steady<V: View + Clone> {
    width: f32,
    content: V,
}

impl<V: View + Clone> View for Steady<V> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(scarlet_ui::ComponentElement::new_with_builder(
            self.clone(),
            |view| Box::new(view.content.clone()),
        ))
    }

    fn is_unchanged_from(&self, previous: &dyn View) -> bool {
        (previous.as_any().downcast_ref::<Self>())
            .is_some_and(|previous| previous.width == self.width)
    }

    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
}

/// A small text below a view.
fn captioned<V: View + Clone>(view: V, caption: &'static str) -> impl View + Clone + use<V> {
    vstack![
        view,
        Text::new(caption)
            .text_style(TextStyle::Caption)
            .tone(TextTone::Secondary),
    ]
    .spacing(4.0)
    .alignment(Alignment::Center)
}

fn tile<V: View + Clone>(content: V) -> impl View + Clone + use<V> {
    content
        .frame(72.0, 72.0)
        .background(SystemColor::SurfaceVariant)
        .clip_radius(8.0)
}

fn image_phase(phase: ImagePhase) -> impl View + Clone {
    tile(match phase {
        ImagePhase::Ready(image) => Either::A(image.frame(72.0, 72.0)),
        ImagePhase::Loading => Either::B(IconView::new(Icon::Photo).color(SystemColor::Border)),
        ImagePhase::Failed(_) => {
            Either::B(IconView::new(Icon::AlertCircle).color(SystemColor::Error))
        }
    })
}

#[derive(View, Clone)]
#[view(body = content)]
struct ButtonStyles {
    added: State<u32>,
}

impl ButtonStyles {
    fn content(&self) -> impl View + Clone + use<> {
        let added = self.added.clone();
        FlowStack::new((
            Button::new("Search").icon(Icon::Search),
            Button::icon_only(Icon::Settings).accessibility_label("Settings"),
            Button::new("Send")
                .background_color(SystemColor::Primary)
                .text_color(Color::WHITE),
            Button::new("Delete").text_color(SystemColor::Error),
            Button::new(format!("Added {}", self.added.get()))
                .icon(Icon::Plus)
                .on_click(move || added.update(|added| *added += 1))
                .repeat_while_pressed(Duration::from_millis(400), Duration::from_millis(80))
                .help("Goes on while a finger holds it"),
        ))
        .spacing(8.0)
        .line_spacing(8.0)
    }
}

#[derive(View, Clone)]
#[view(body = content)]
struct MenuCard {
    command: State<String>,
    starred: State<bool>,
    #[view(untracked)]
    width: f32,
}

impl MenuCard {
    fn content(&self) -> impl View + Clone + use<> {
        let choose = |label: &'static str| {
            let command = self.command.clone();
            MenuItemContent::new(label).callback(move || command.set(format!("Chosen: {label}")))
        };
        let starred = self.starred.clone();
        let menu = Menu::new(vec![
            choose("Open"),
            choose("Copy").shortcut("Ctrl+C"),
            MenuItemContent::new("Starred")
                .checked(self.starred.get())
                .callback(move || starred.set(!starred.get())),
            MenuItemContent::separator(),
            choose("Delete").enabled(false),
        ]);
        let icon = IconView::new(Icon::Star).size(IconSize::Medium);
        hstack![
            if self.starred.get() {
                icon.filled().color(SystemColor::Warning)
            } else {
                icon
            },
            vstack![
                Text::new("Right-click here").text_style(TextStyle::Callout),
                Text::new(self.command.get())
                    .text_style(TextStyle::Caption)
                    .tone(TextTone::Secondary),
            ]
            .spacing(2.0)
            .alignment(Alignment::Leading),
        ]
        .spacing(12.0)
        .padding(12.0)
        .frame(self.width, 58.0)
        .content_alignment(Alignment::Leading)
        .background(SystemColor::SurfaceVariant)
        .clip_radius(10.0)
        .context_menu(menu)
    }
}

/// Lights up below the pointer and tells where that is.
#[derive(View, Clone)]
#[view(body = content)]
struct HoverCard {
    pointer: State<Option<(f32, f32)>>,
    #[view(untracked)]
    width: f32,
}

impl HoverCard {
    fn content(&self) -> impl View + Clone + use<> {
        let (entered, moved, left) = (
            self.pointer.clone(),
            self.pointer.clone(),
            self.pointer.clone(),
        );
        let (text, color) = match self.pointer.get() {
            Some((x, y)) => (
                format!("{x:.0} from the left, {y:.0} from the top"),
                SystemColor::Info.with_opacity(0.18),
            ),
            None => (
                String::from("Move the pointer here"),
                SystemColor::SurfaceVariant.into(),
            ),
        };
        Text::new(text)
            .text_style(TextStyle::Callout)
            .frame(self.width, 58.0)
            .background(color)
            .clip_radius(10.0)
            .on_hover(move || {
                if entered.get().is_none() {
                    entered.set(Some((0.0, 0.0)));
                }
            })
            .on_mouse_move(move |x, y| moved.set(Some((x, y))))
            .on_exit(move || left.set(None))
    }
}

#[derive(View, Clone)]
#[view(body = content)]
struct Choices {
    toppings: State<[bool; 3]>,
    #[view(untracked)]
    size: State<usize>,
}

impl Choices {
    fn content(&self) -> impl View + Clone + use<> {
        let on = self.toppings.get().iter().filter(|on| **on).count();
        let all = self.toppings.bind_map(
            |toppings| toppings.iter().all(|on| *on),
            |toppings, on| *toppings = [on; 3],
        );
        let topping = |name: &'static str, index: usize| {
            Checkbox::new(
                name,
                self.toppings.bind(move |toppings| &mut toppings[index]),
            )
        };
        hstack![
            Picker::new(self.size.clone())
                .options([(0, "Small"), (1, "Medium"), (2, "Large")])
                .style(PickerStyle::Radio)
                .label("Size"),
            vstack![
                Checkbox::new("Everything", all).mixed(on == 1 || on == 2),
                vstack![
                    topping("Basil", 0),
                    topping("Cheese", 1),
                    topping("Olives", 2)
                ]
                .alignment(Alignment::Leading)
                .padding_insets(EdgeInsets::new(22.0, 0.0, 0.0, 0.0)),
            ]
            .alignment(Alignment::Leading),
        ]
        .spacing(36.0)
        .alignment(Alignment::Top)
    }
}

const THINGS: [(Icon, &str); 12] = [
    (Icon::Sun, "Sun"),
    (Icon::Moon, "Moon"),
    (Icon::Cloud, "Cloud"),
    (Icon::Star, "Star"),
    (Icon::Heart, "Heart"),
    (Icon::Bell, "Bell"),
    (Icon::Camera, "Camera"),
    (Icon::Map, "Map"),
    (Icon::Music, "Music"),
    (Icon::Key, "Key"),
    (Icon::Rocket, "Rocket"),
    (Icon::Clock, "Clock"),
];

/// Icons that wrap to the width. A grid has a selection for the keyboard, too.
#[derive(View, Clone)]
#[view(body = content)]
struct ThingGrid {
    #[view(untracked)]
    things: State<Vec<(Icon, &'static str)>>,
    #[view(untracked)]
    thing: State<Option<usize>>,
    #[view(untracked)]
    opened: State<String>,
    #[view(untracked)]
    width: f32,
}

impl ThingGrid {
    fn content(&self) -> impl View + Clone + use<> {
        let (things, opened) = (self.things.clone(), self.opened.clone());
        let thing = self.thing.clone();
        vstack![
            GridView::new(
                self.things.clone(),
                self.thing.clone(),
                6,
                64.0,
                move |index, (icon, name), selected| {
                    let thing = thing.clone();
                    let is_selected = selected == Some(index);
                    let color = if is_selected {
                        SystemColor::Primary.with_opacity(0.14)
                    } else {
                        Color::TRANSPARENT.into()
                    };
                    vstack![
                        IconView::new(icon).size(IconSize::Pixels(26)),
                        Text::new(name).text_style(TextStyle::Caption),
                    ]
                    .spacing(4.0)
                    .frame(f32::INFINITY, 64.0)
                    .background(color)
                    .clip_radius(10.0)
                    .on_click(move || thing.set(Some(index)))
                },
            )
            .minimum_cell_width(68.0)
            .spacing(6.0)
            .row_spacing(6.0)
            .keyboard_selection(true)
            .on_activate(move |index| {
                if let Some((_, name)) = things.get().get(index) {
                    opened.set(format!("Opened {name}"));
                }
            })
            .frame(self.width, 148.0),
            Text::from_state(self.opened.clone())
                .text_style(TextStyle::Callout)
                .tone(TextTone::Secondary),
        ]
        .spacing(8.0)
        .alignment(Alignment::Leading)
    }
}

#[derive(Clone)]
struct City {
    name: &'static str,
    starred: bool,
}

/// By name, so that those with the same first letter are together.
const CITIES: [&str; 28] = [
    "Accra",
    "Athens",
    "Auckland",
    "Bergen",
    "Bogota",
    "Cairo",
    "Chennai",
    "Cork",
    "Dakar",
    "Dublin",
    "Edinburgh",
    "Fez",
    "Galway",
    "Geneva",
    "Hanoi",
    "Havana",
    "Helsinki",
    "Istanbul",
    "Jakarta",
    "Kobe",
    "Kyoto",
    "Lagos",
    "Lima",
    "Lisbon",
    "Malaga",
    "Montreal",
    "Nairobi",
    "Oslo",
];

fn cities(range: std::ops::Range<usize>) -> Vec<City> {
    CITIES[range]
        .iter()
        .map(|name| City {
            name,
            starred: *name == "Bergen",
        })
        .collect()
}

/// A long list: with headers, rows in two shades, and more that is loaded when
/// the end comes near.
#[derive(View, Clone)]
#[view(body = content)]
struct CityList {
    #[view(untracked)]
    cities: State<Vec<City>>,
    #[view(untracked)]
    city: State<Option<usize>>,
    loading: State<bool>,
    #[view(untracked)]
    width: f32,
}

impl CityList {
    fn content(&self) -> impl View + Clone + use<> {
        let width = self.width;
        let (starring, chosen) = (self.cities.clone(), self.city.clone());
        let (cities, loading) = (self.cities.clone(), self.loading.clone());
        let more = self.loading.get().then(|| {
            hstack![
                Spinner::new().size(14.0),
                Text::new("Loading more")
                    .text_style(TextStyle::Caption)
                    .tone(TextTone::Secondary),
            ]
            .spacing(8.0)
            .frame(width, 32.0)
        });
        ListView::new(
            self.cities.clone(),
            self.city.clone(),
            30.0,
            move |index, city: City, selected| {
                let (cities, chosen) = (starring.clone(), chosen.clone());
                let star = move || {
                    cities.update(|cities| {
                        if let Some(city) = cities.get_mut(index) {
                            city.starred = !city.starred;
                        }
                    });
                };
                let color = if selected == Some(index) {
                    SystemColor::Primary.with_opacity(0.18)
                } else if index % 2 == 0 {
                    SystemColor::SurfaceVariant.with_opacity(0.5)
                } else {
                    Color::TRANSPARENT.into()
                };
                hstack![
                    Text::new(city.name).text_style(TextStyle::Callout),
                    city.starred.then(|| {
                        IconView::new(Icon::Star)
                            .size(IconSize::Pixels(14))
                            .filled()
                            .color(SystemColor::Warning)
                    }),
                ]
                .spacing(8.0)
                .padding_insets(EdgeInsets::new(12.0, 0.0, 12.0, 0.0))
                .frame(width, 30.0)
                .content_alignment(Alignment::Leading)
                .background(color)
                .on_click(move || chosen.set(Some(index)))
                .swipe_actions(
                    SwipeActions::new().leading([SwipeAction::new(
                        if city.starred { "Remove star" } else { "Star" },
                        star,
                    )
                    .color(Color::rgb(0x9Au8, 0x67u8, 0x00u8))]),
                )
                .key(city.name)
            },
        )
        .section_headers(
            24.0,
            |city| city.name.chars().next(),
            move |letter| {
                hstack![
                    Text::new(letter.map_or(String::new(), String::from))
                        .text_style(TextStyle::Caption)
                        .bold(),
                ]
                .padding_insets(EdgeInsets::new(12.0, 0.0, 12.0, 0.0))
                .frame(width, 24.0)
                .content_alignment(Alignment::Leading)
                .background(SystemColor::BackgroundTertiary)
            },
        )
        .sticky_headers(true)
        .keyboard_selection(true)
        .footer(more)
        .on_reach_end(move || {
            let there = cities.get().len();
            if loading.get() || there == CITIES.len() {
                return;
            }
            loading.set(true);
            let (cities, loading) = (cities.clone(), loading.clone());
            // As long as a slow connection takes.
            after(Duration::from_millis(900), move || {
                let end = (there + 9).min(CITIES.len());
                cities.update(|cities| cities.extend(self::cities(there..end)));
                loading.set(false);
            })
            .detach();
        })
        .frame(width, 190.0)
        .clip_radius(10.0)
        .border_rounded(SystemColor::Border, 1.0, 10.0)
    }
}

const CODE: &str = "// Counts the boats in the harbour.
fn boats(names: &[&str]) -> usize {
    let there = names.iter().filter(|name| !name.is_empty());
    there.count()
}
";

/// An editor for code: line numbers, the current line, a hint that is no part
/// of the text, and long lines that wrap or not.
#[derive(View, Clone)]
#[view(body = content)]
struct CodeSample {
    code: State<TextDocument>,
    #[view(untracked)]
    selection: State<TextSelection>,
    wraps: State<bool>,
    #[view(untracked)]
    width: f32,
}

impl CodeSample {
    fn content(&self) -> impl View + Clone + use<> {
        let code = self.code.get();
        let code = code.as_str();
        let color = |light, dark| AdaptiveColor::new(light, dark).current();
        let comment = color(Color::rgb(92, 112, 92), Color::rgb(140, 170, 140));
        let word = color(Color::rgb(130, 60, 170), Color::rgb(205, 150, 240));
        let mut spans = Vec::new();
        let mut start = 0;
        for line in code.split_inclusive('\n') {
            let text = line.trim_start();
            let first = start + line.len() - text.len();
            let (length, color) = if text.starts_with("//") {
                (text.trim_end().len(), comment)
            } else if text.starts_with("fn ") {
                (2, word)
            } else if text.starts_with("let ") {
                (3, word)
            } else {
                (0, word)
            };
            if length > 0 {
                spans.push(TextStyleSpan {
                    range: first..first + length,
                    color,
                });
            }
            start += line.len();
        }
        let gray = color(Color::rgb(110, 114, 124), Color::rgb(150, 154, 166));
        let hints = (code.find("let there"))
            .map(|start| TextInlayHint::new(start + "let there".len(), ": Filter", gray));
        vstack![
            TextView::with_document(self.code.clone(), self.selection.clone())
                .text_spans(spans)
                .inlay_hints(hints.into_iter().collect())
                .line_numbers(true)
                .current_line_highlight(true)
                .current_line_color(SystemColor::Primary.with_opacity(0.08))
                .tab_mode(TabMode::Spaces(4))
                .wrap_mode(if self.wraps.get() {
                    WrapMode::Code
                } else {
                    WrapMode::None
                })
                .font_size(13.0)
                .padding(8.0)
                .accessibility_label("Code")
                .frame(self.width, 150.0),
            Checkbox::new("Wrap long lines", self.wraps.clone()),
        ]
        .spacing(8.0)
        .alignment(Alignment::Leading)
    }
}

/// Takes the focus, and moves its marker with the arrow keys.
#[derive(View, Clone)]
#[view(body = content)]
struct KeyBoard {
    marker: State<(i32, i32)>,
    focused: State<bool>,
}

impl KeyBoard {
    const COLUMNS: i32 = 7;
    const ROWS: i32 = 3;
    const CELL: f32 = 28.0;

    fn content(&self) -> impl View + Clone + use<> {
        let marker = self.marker.clone();
        let (x, y) = marker.get();
        let focused = self.focused.get();
        let (text, border, thickness) = if focused {
            ("Press the arrow keys", SystemColor::Primary, 2.0)
        } else {
            ("Click the board", SystemColor::Border, 1.0)
        };
        let size = Size::new(
            Self::COLUMNS as f32 * Self::CELL,
            Self::ROWS as f32 * Self::CELL,
        );
        let dots = Drawing::of((), |ctx, _, _| {
            let color = ColorPalette::current().border();
            for index in 0..Self::COLUMNS * Self::ROWS {
                let (column, row) = (index % Self::COLUMNS, index / Self::COLUMNS);
                let at = |cell: i32| (cell as f32 + 0.5) * Self::CELL - 2.0;
                let dot = Rect::new(Point::new(at(column), at(row)), Size::new(4.0, 4.0));
                ctx.fill_rounded_rect(dot, 2.0, color);
            }
        });
        vstack![
            ZStack::new((
                dots.frame(size.width, size.height),
                Rectangle::new()
                    .fill(SystemColor::Primary)
                    .corner_radius(9.0)
                    .frame(18.0, 18.0)
                    .offset(
                        (x - Self::COLUMNS / 2) as f32 * Self::CELL,
                        (y - Self::ROWS / 2) as f32 * Self::CELL,
                    )
                    .animation(Animation::ease_out(Duration::from_millis(120)), (x, y)),
            ))
            .frame(size.width, size.height)
            .background(SystemColor::Background)
            .clip_radius(10.0)
            .border_rounded(border, thickness, 10.0)
            .on_key(move |event| {
                let KeyEvent::Pressed { keycode, .. } = event else {
                    return false;
                };
                let (x, y) = match keycode {
                    KeyCode::Left => (-1, 0),
                    KeyCode::Right => (1, 0),
                    KeyCode::Up => (0, -1),
                    KeyCode::Down => (0, 1),
                    _ => return false,
                };
                marker.update(|marker| {
                    marker.0 = (marker.0 + x).clamp(0, Self::COLUMNS - 1);
                    marker.1 = (marker.1 + y).clamp(0, Self::ROWS - 1);
                });
                true
            })
            .focusable(self.focused.clone())
            .accessibility_label("Board"),
            Text::new(text)
                .text_style(TextStyle::Callout)
                .tone(TextTone::Secondary),
        ]
        .spacing(6.0)
        .alignment(Alignment::Leading)
    }
}

#[derive(View, Clone)]
#[view(body = content)]
struct ShortcutSample {
    saved: State<u32>,
}

impl ShortcutSample {
    fn content(&self) -> impl View + Clone + use<> {
        let (saved, cleared) = (self.saved.clone(), self.saved.clone());
        let keys = if cfg!(target_os = "macos") {
            "Command+S saves, with Shift it starts over"
        } else {
            "Ctrl+S saves, with Shift it starts over"
        };
        vstack![
            hstack![
                Button::new("Save")
                    .on_click(move || saved.update(|saved| *saved += 1))
                    .keyboard_shortcut(Shortcut::primary('s')),
                Text::new(match self.saved.get() {
                    0 => String::from("Not saved yet"),
                    1 => String::from("Saved once"),
                    times => format!("Saved {times} times"),
                })
                .text_style(TextStyle::Callout),
            ]
            .spacing(12.0),
            Text::new(keys)
                .text_style(TextStyle::Callout)
                .tone(TextTone::Secondary),
        ]
        .spacing(6.0)
        .alignment(Alignment::Leading)
        .on_shortcut(Shortcut::primary('s').shift(), move || cleared.set(0))
    }
}

/// Changes how the squares are drawn. Their places in the row stay the same.
#[derive(View, Clone)]
#[view(body = content)]
struct Effects {
    transformed: State<bool>,
}

impl Effects {
    fn content(&self) -> impl View + Clone + use<> {
        let on = self.transformed.get();
        let transformed = self.transformed.clone();
        let square = || {
            IconView::new(Icon::Rocket)
                .size(IconSize::Pixels(26))
                .color(Color::WHITE)
                .frame(44.0, 44.0)
                .background(SystemColor::Info)
                .clip_radius(10.0)
        };
        let part = |full: f32, plain: f32| if on { full } else { plain };
        vstack![
            FlowStack::new((
                captioned(square().scale_effect(part(0.6, 1.0)), "Smaller"),
                captioned(square().rotation_effect(part(30.0, 0.0)), "Turned"),
                captioned(
                    square()
                        .rotation_effect(part(-30.0, 0.0))
                        .anchor(Alignment::BottomLeading),
                    "By a corner",
                ),
                captioned(square().scale_effect_xy(part(-1.0, 1.0), 1.0), "Mirrored"),
            ))
            .spacing(20.0)
            .line_spacing(12.0)
            .animation(Animation::spring(Duration::from_millis(500), 0.6), on),
            Button::new(if on { "Reset" } else { "Apply" })
                .on_click(move || transformed.set(!transformed.get())),
        ]
        .spacing(12.0)
        .alignment(Alignment::Leading)
        .padding_insets(EdgeInsets::new(0.0, 16.0, 0.0, 0.0))
    }
}

#[derive(View, Clone)]
#[view(body = content)]
struct Transitions {
    shown: State<bool>,
}

impl Transitions {
    fn content(&self) -> impl View + Clone + use<> {
        let (shown, change) = (self.shown.get(), self.shown.clone());
        let slot = |name: &'static str, transition: Transition| {
            let chip = shown.then(|| {
                Text::new(name)
                    .text_style(TextStyle::Callout)
                    .frame(66.0, 32.0)
                    .background(SystemColor::SurfaceVariant)
                    .clip_radius(8.0)
                    .transition(transition)
            });
            // The outline stays, and hides what moves out of it.
            ZStack::new((chip,))
                .frame(66.0, 32.0)
                .clip_radius(8.0)
                .border_rounded(SystemColor::Border, 1.0, 8.0)
        };
        vstack![
            FlowStack::new((
                slot("Fade", Transition::opacity()),
                slot("Move", Transition::move_edge(Edge::Leading)),
                slot("Push", Transition::push(Edge::Bottom)),
                slot("Grow", Transition::scale(0.0)),
            ))
            .spacing(10.0)
            .line_spacing(10.0),
            Button::new(if shown { "Hide" } else { "Show" }).on_click(move || {
                with_animation(Animation::ease_in_out(Duration::from_millis(400)), || {
                    change.set(!change.get());
                });
            }),
        ]
        .spacing(12.0)
        .alignment(Alignment::Leading)
    }
}

/// The same way at the same time, each with another animation.
#[derive(View, Clone)]
#[view(body = content)]
struct Curves {
    moved: State<bool>,
    #[view(untracked)]
    width: f32,
}

impl Curves {
    fn content(&self) -> impl View + Clone + use<> {
        let (moved, change) = (self.moved.get(), self.moved.clone());
        let time = Duration::from_millis(900);
        let track = self.width - 100.0;
        let row = |name: &'static str, animation: Animation| {
            hstack![
                Text::new(name)
                    .text_style(TextStyle::Callout)
                    .frame_width(90.0)
                    .content_alignment(Alignment::Leading),
                ZStack::new((
                    Rectangle::new()
                        .fill(SystemColor::SurfaceVariant)
                        .corner_radius(3.0)
                        .frame(track, 6.0),
                    Rectangle::new()
                        .fill(SystemColor::Info)
                        .corner_radius(7.0)
                        .frame(14.0, 14.0)
                        // A spring goes a little too far.
                        .offset((track / 2.0 - 24.0) * if moved { 1.0 } else { -1.0 }, 0.0)
                        .animation(animation, moved),
                ))
                .frame(track, 16.0),
            ]
            .spacing(10.0)
        };
        vstack![
            row("Linear", Animation::linear(time)),
            row("Ease in", Animation::ease_in(time)),
            row("Ease out", Animation::ease_out(time)),
            row("Ease in out", Animation::ease_in_out(time)),
            row("Spring", Animation::spring(time, 0.5)),
            Button::new(if moved { "Back" } else { "Move" })
                .on_click(move || change.set(!change.get())),
        ]
        .spacing(8.0)
        .alignment(Alignment::Leading)
    }
}

/// Children on a circle, each as large as it likes to be.
#[derive(Clone, PartialEq)]
struct Ring {
    radius: f32,
}

impl Layout for Ring {
    /// The size of the largest child.
    type Cache = Size;

    fn size(
        &self,
        proposal: LayoutConstraints,
        children: &mut LayoutChildren<'_>,
        largest: &mut Size,
    ) -> Size {
        let offer = LayoutConstraints::loose(proposal.max_width, proposal.max_height);
        for mut child in children.iter_mut() {
            let size = child.measure(offer);
            largest.width = largest.width.max(size.width);
            largest.height = largest.height.max(size.height);
        }
        let across = 2.0 * self.radius;
        Size::new(across + largest.width, across + largest.height)
    }

    fn place(&self, bounds: Rect, children: &mut LayoutChildren<'_>, _: &mut Size) {
        let count = children.len() as f32;
        for (index, mut child) in children.iter_mut().enumerate() {
            // Clockwise from the top.
            let turn = index as f32 / count - 0.25;
            let (sin, cos) = (turn * std::f32::consts::TAU).sin_cos();
            let size = child.size();
            child.place(Point::new(
                (bounds.size.width - size.width) / 2.0 + cos * self.radius,
                (bounds.size.height - size.height) / 2.0 + sin * self.radius,
            ));
        }
    }

    fn is_same_as(&self, other: &Self) -> bool {
        self == other
    }
}

/// The icons keep their identity, so they glide to their new places.
#[derive(View, Clone)]
#[view(body = content)]
struct IconRing {
    turned: State<usize>,
}

impl IconRing {
    fn content(&self) -> impl View + Clone + use<> {
        const COUNT: usize = 8;
        let first = self.turned.get();
        let icons = (0..COUNT)
            .map(|place| {
                let (icon, name) = THINGS[(first + place) % COUNT];
                IconView::new(icon).size(IconSize::Pixels(24)).key(name)
            })
            .collect::<Vec<_>>();
        let turned = self.turned.clone();
        vstack![
            Ring { radius: 44.0 }.children(icons),
            Button::new("Turn").on_click(move || {
                with_animation(Animation::ease_in_out(Duration::from_millis(400)), || {
                    turned.update(|turned| *turned = (*turned + COUNT - 1) % COUNT);
                });
            }),
        ]
        .spacing(12.0)
        .alignment(Alignment::Center)
    }
}

/// Scrolls so that the chosen row can be seen.
#[derive(View, Clone)]
#[view(body = content)]
struct ChosenRow {
    row: State<Option<usize>>,
    #[view(untracked)]
    width: f32,
}

impl ChosenRow {
    const ROWS: usize = 1000;
    const HEIGHT: f32 = 28.0;

    fn content(&self) -> impl View + Clone + use<> {
        let width = self.width;
        let chosen = self.row.get();
        let go = |label: &'static str, further: usize| {
            let row = self.row.clone();
            // After the last row comes the first one.
            Button::new(label).on_click(move || {
                row.set(row.get().map(|row| (row + further) % Self::ROWS));
            })
        };
        let rows = LazyVStack::new(Self::ROWS, Self::HEIGHT, move |index| {
            hstack![Text::new(format!("Row {}", index + 1)).text_style(TextStyle::Callout)]
                .padding_insets(EdgeInsets::new(12.0, 0.0, 12.0, 0.0))
                .frame(width, Self::HEIGHT)
                .content_alignment(Alignment::Leading)
                .background(if chosen == Some(index) {
                    SystemColor::Primary.with_opacity(0.18)
                } else {
                    Color::TRANSPARENT.into()
                })
        });
        vstack![
            ScrollView::new(rows)
                .vertical()
                .scroll_to_index_state(self.row.clone(), Self::HEIGHT)
                .frame(width, 4.0 * Self::HEIGHT)
                .clip_radius(10.0)
                .border_rounded(SystemColor::Border, 1.0, 10.0),
            hstack![
                go("Previous", Self::ROWS - 1),
                go("Next", 1),
                go("100 further", 100),
            ]
            .spacing(8.0),
        ]
        .spacing(8.0)
        .alignment(Alignment::Leading)
    }
}

/// A frame around tabs that the application keeps itself.
#[derive(View, Clone)]
#[view(body = content)]
struct DocumentPane {
    document: State<usize>,
    #[view(untracked)]
    width: f32,
}

impl DocumentPane {
    fn content(&self) -> impl View + Clone + use<> {
        let shown = self.document.get();
        let tab = |index: usize, name: &'static str| {
            let document = self.document.clone();
            let text = Text::new(name).text_style(TextStyle::Callout);
            let color = if index == shown {
                SystemColor::Primary.with_opacity(0.14)
            } else {
                Color::TRANSPARENT.into()
            };
            text.padding_insets(EdgeInsets::new(10.0, 5.0, 10.0, 5.0))
                .background(color)
                .clip_radius(8.0)
                .on_click(move || document.set(index))
        };
        let bar = hstack![tab(0, "Notes.md"), tab(1, "Plan.md")]
            .spacing(4.0)
            .padding(6.0)
            .frame_width(self.width)
            .content_alignment(Alignment::Leading);
        let text = [
            "Buy a rope and two buckets.",
            "Leave at nine, be back by five.",
        ][shown];
        TabPane::new(
            bar,
            Text::new(text)
                .text_style(TextStyle::Callout)
                .padding(12.0)
                .frame(self.width, 60.0)
                .content_alignment(Alignment::TopLeading)
                .background(SystemColor::Background),
        )
        .corner_radius(12.0)
        .frame(self.width, 100.0)
    }
}

/// A terminal is dark in both schemes, as most are.
const TERMINAL: Color = Color::rgb_f32(0.09, 0.10, 0.13);

fn terminal() -> TextGridBuffer {
    let shade = |red: u8, green: u8, blue: u8| Color::rgb(red, green, blue);
    let plain = shade(220, 223, 230);
    let green = shade(130, 210, 140);
    let yellow = shade(235, 200, 110);
    let blue = shade(125, 175, 250);
    let gray = shade(140, 146, 160);
    let mut grid = TextGridBuffer::new(34, 6, TextGridCell::blank(plain, TERMINAL));
    let mut write = |column, row, text: &str, color| {
        grid.write_text(column, row, text, color, TERMINAL);
    };
    write(0, 0, "$", green);
    write(2, 0, "list", plain);
    write(0, 1, "photos    notes.txt boat.svg", plain);
    write(0, 1, "photos", blue);
    write(
        0,
        2,
        "\u{250c}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{252c}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2510}",
        gray,
    );
    write(0, 3, "\u{2502} passed \u{2502} 128  \u{2502}", gray);
    write(2, 3, "passed", green);
    write(11, 3, "128", yellow);
    write(
        0,
        4,
        "\u{2514}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2534}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2518}",
        gray,
    );
    write(0, 5, "$", green);
    // Some cells look different.
    for (column, change) in [
        (
            22,
            TextGridCell::bold as fn(TextGridCell, bool) -> TextGridCell,
        ),
        (23, TextGridCell::underline),
        (24, TextGridCell::strikethrough),
        (25, TextGridCell::inverse),
    ] {
        for (offset, letter) in ['a', 'b'].into_iter().enumerate() {
            let cell = TextGridCell::new(letter, plain, TERMINAL);
            grid.set_cell((column - 22) * 3 + 20 + offset, 3, change(cell, true));
        }
    }
    grid
}
