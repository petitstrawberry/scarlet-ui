use super::*;
use crate::animation::without_animation;
use crate::element::{ComponentElement, Element, RenderElement};
use crate::event::{Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent};
use crate::geometry::Size;
use crate::icon::Icon;
use crate::pipeline::RenderingPipeline;
use crate::renderer::PresentedFrame;
use crate::state::{Listenable, State, generate_state_id};
use crate::view::{View, ViewExt};
use crate::views::style::GlassMaterial;
use crate::views::{
    Button, Divider, HStack, HeaderBar, IconView, Menu, MenuItem, MenuItemContent, NavigationLink,
    NavigationView, ProgressView, Rectangle, RichText, ScrollView, Select, Slider, Spacer,
    SplitView, Surface, SurfaceStyle, TabItem, TabPane, TabStyle, TabView, Text, TextField,
    TextPosition, TextSpan, TextTone, TextView, Toggle, VStack, Window,
};
use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::any::Any;
use core::cell::Cell;
use core::time::Duration;

const WIDTH: u32 = 320;
const HEIGHT: u32 = 200;

fn state<T: Clone + 'static>(value: T) -> State<T> {
    State::new(generate_state_id(), value)
}

struct Host {
    pipeline: RenderingPipeline,
    screen: Vec<u32>,
}

impl Host {
    fn new(root: impl View) -> Self {
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(root.create_element());
        pipeline.layout_initial();
        let mut host = Self {
            pipeline,
            screen: Vec::new(),
        };
        host.settle();
        host
    }

    fn snapshot(&mut self) -> Option<Vec<u32>> {
        let PresentedFrame::Cpu { buffer, .. } = self.pipeline.render_for_present().unwrap() else {
            return None;
        };
        Some(
            (0..WIDTH * HEIGHT)
                .map(|at| buffer.get_pixel(at % WIDTH, at / WIDTH).unwrap())
                .collect(),
        )
    }

    /// Present, let animations end, and check that nothing on screen is stale.
    fn settle(&mut self) -> &[u32] {
        for _ in 0..3 {
            if let Some(screen) = self.snapshot() {
                self.screen = screen;
            }
            self.pipeline
                .advance_visual_animations(Duration::from_secs(1));
        }
        self.pipeline.request_redraw();
        let full = self.snapshot().expect("a requested redraw presents");
        assert!(full == self.screen, "stale pixels");
        &self.screen
    }

    fn mouse(&mut self, button: MouseButton, x: f32, y: f32) {
        for event in [
            MouseEvent::Moved { x, y },
            MouseEvent::ButtonPressed {
                button,
                x,
                y,
                click_count: 1,
            },
            MouseEvent::ButtonReleased {
                button,
                x,
                y,
                click_count: 1,
            },
        ] {
            self.pipeline.handle_event(&Event::Mouse(event));
        }
        self.settle();
    }

    fn at(&self, x: u32, y: u32) -> u32 {
        self.screen[(y * WIDTH + x) as usize]
    }
}

fn window<V: View + Clone>(content: V) -> Window<V> {
    Window::new("Test", content)
        .decorated(false)
        .size(Size::new(WIDTH as f32, HEIGHT as f32))
}

/// Describes its content from a function whenever the state changes.
#[derive(Clone)]
struct Following<T: Clone + 'static, F>(State<T>, F);

impl<T: Clone, V: View + Clone, F: Fn(T) -> V + Clone + 'static> View for Following<T, F> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |view| {
            Box::new((view.1)(view.0.get()))
        }))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        alloc::vec![&self.0]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Lets a list have views of different types.
#[derive(Clone)]
struct Any1(Rc<dyn Fn() -> Box<dyn Element>>);

impl View for Any1 {
    fn create_element(&self) -> Box<dyn Element> {
        (self.0)()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

fn any(view: impl View + Clone + 'static) -> Any1 {
    Any1(Rc::new(move || view.create_element()))
}

const SCHEMES: [ColorScheme; 2] = [ColorScheme::Light, ColorScheme::Dark];

/// One of each view that has colors of its own.
fn every_view() -> Vec<(&'static str, Any1)> {
    let words = || state(String::from("Words"));
    let cursor = || state(crate::views::TextSelection::collapsed(0));
    let menu = || Menu::new(alloc::vec![MenuItemContent::new("Open")]);
    alloc::vec![
        ("text", any(Text::new("Words"))),
        ("tone", any(Text::new("Words").tone(TextTone::Secondary))),
        (
            "rich text",
            any(RichText::new("Read ")
                .span(TextSpan::new("this").link("https://example.com"))
                .span(TextSpan::new("code").code())),
        ),
        ("button", any(Button::new("Press"))),
        ("disabled button", any(Button::new("Press").enabled(false))),
        ("header button", any(Button::new("Press").header_style())),
        ("icon", any(IconView::new(Icon::Search))),
        ("text field", any(TextField::new(words()))),
        (
            "disabled field",
            any(TextField::new(words()).enabled(false))
        ),
        (
            "text view",
            any(TextView::new(words(), cursor())
                .line_numbers(true)
                .current_line_highlight(true)),
        ),
        ("header", any(HeaderBar::new(Text::new("Title")))),
        ("section", any(Surface::section(Text::new("Words")))),
        ("overlay", any(Surface::overlay(Text::new("Words")))),
        ("raised", any(Surface::section(Text::new("Words")).raised())),
        (
            "glass",
            any(Text::new("Words").surface_style(SurfaceStyle::bubble_glass())),
        ),
        (
            "tabs",
            any(TabView::new(alloc::vec![
                TabItem::new("One", || Text::new("First")),
                TabItem::new("Two", || Text::new("Second")),
            ])),
        ),
        (
            "simple tabs",
            any(
                TabView::new(alloc::vec![TabItem::new("One", || Text::new("First"))])
                    .chrome_style(crate::views::style::ChromeStyle::Simple)
            ),
        ),
        (
            "tab pane",
            any(TabPane::new(Text::new("Bar"), Text::new("Content"))),
        ),
        (
            "split",
            any(SplitView::new(Text::new("One"), Text::new("Two"))),
        ),
        ("divider", any(Divider::new())),
        ("toggle", any(Toggle::new(state(false)))),
        ("slider", any(Slider::new(state(0.5_f32)))),
        ("progress", any(ProgressView::new(0.5))),
        (
            "select",
            any(Select::new(alloc::vec!["One".into()], state(0_usize))),
        ),
        (
            "scroll view",
            any(ScrollView::new(Spacer::new().frame(100.0, 2000.0))
                .scrollbar_visibility(crate::views::ScrollbarVisibility::Always)),
        ),
        ("menu item", any(MenuItem::new("Open").selected(true))),
        ("menu", any(menu())),
        (
            "navigation",
            any(NavigationView::new((
                NavigationLink::new("Home", || Text::new("Home")),
                NavigationLink::new("Other", || Text::new("Other")),
            ))),
        ),
        ("role", any(Rectangle::new().fill(SystemColor::Surface))),
    ]
}

/// How light the lightest color that covers a part of the screen is.
fn brightest_area(screen: &[u32]) -> f32 {
    let mut counts = alloc::collections::BTreeMap::new();
    for pixel in screen {
        *counts.entry(*pixel).or_insert(0) += 1;
    }
    (counts.into_iter())
        .filter(|(_, count)| *count > 5000)
        .map(|(pixel, _)| {
            [16, 8, 0]
                .map(|at| (pixel >> at & 0xff) as f32)
                .iter()
                .sum::<f32>()
                / 765.0
        })
        .fold(0.0, f32::max)
}

#[test]
fn every_view_follows_the_scheme_when_it_is_made_and_when_it_changes() {
    for (name, view) in every_view() {
        let shown = |scheme| {
            let content = view.clone();
            Host::new(window(content.frame(300.0, 160.0)).color_scheme(scheme))
                .screen
                .clone()
        };
        let [light, dark] = SCHEMES.map(shown);
        assert!(light != dark, "{name} looks the same");
        // Values keep the color of the brand, which is a medium one.
        assert!(brightest_area(&dark) < 0.65, "{name} is light in the dark");

        // The view is the same, so only what surrounds it says that it changed.
        let scheme = state(ColorScheme::Light);
        let content = view.clone();
        let mut host = Host::new(Following(scheme.clone(), move |scheme| {
            window(content.clone().frame(300.0, 160.0)).color_scheme(scheme)
        }));
        assert!(host.screen == light, "{name}");
        without_animation(|| scheme.set(ColorScheme::Dark));
        assert!(host.settle() == dark, "{name} did not follow");
        without_animation(|| scheme.set(ColorScheme::Light));
        assert!(host.settle() == light, "{name} did not come back");
    }
}

#[test]
fn nothing_changes_where_no_colors_are_set() {
    for (name, view) in every_view() {
        let plain = Host::new(window(view.clone().frame(300.0, 160.0))).screen;
        let light = Host::new(
            window(view.frame(300.0, 160.0))
                .palettes(ColorPalette::light(), ColorPalette::dark())
                .color_scheme(ColorScheme::Light),
        );
        assert!(plain == light.screen, "{name}");
    }
}

/// The colors that a view sees while it is described.
fn seen(around: impl Fn(Any1) -> Any1) -> (ColorScheme, ColorPalette) {
    let found = Rc::new(Cell::new(None));
    let find = found.clone();
    let probe = Following(state(()), move |()| {
        find.set(Some((ColorScheme::current(), ColorPalette::current())));
        Text::new("")
    });
    around(any(probe)).create_element();
    found.take().unwrap()
}

#[test]
fn schemes_palettes_and_tints_combine() {
    let navy = Color::rgb(10u8, 20u8, 60u8);
    let cream = Color::rgb(250u8, 240u8, 220u8);
    let night = ColorPalette::dark().with(SystemColor::Surface, navy);
    let day = ColorPalette::light().with(SystemColor::Surface, cream);

    assert_eq!(
        seen(|view| view),
        (ColorScheme::Light, ColorPalette::light())
    );
    assert_eq!(
        seen(|view| any(view.color_scheme(ColorScheme::Dark))),
        (ColorScheme::Dark, ColorPalette::dark())
    );
    // A palette brings its scheme.
    let given = night.clone();
    assert_eq!(
        seen(move |view| any(view.palette(given.clone()))),
        (ColorScheme::Dark, night.clone())
    );
    // It is still there when the scheme goes back and forth inside of it.
    let given = night.clone();
    let (_, inside) = seen(move |view| {
        any(view
            .color_scheme(ColorScheme::Dark)
            .color_scheme(ColorScheme::Light)
            .palette(given.clone()))
    });
    assert_eq!(inside, night);
    // Both can be set without choosing.
    let (light, dark) = (day.clone(), night.clone());
    let (_, inside) = seen(move |view| any(view.palettes(light.clone(), dark.clone())));
    assert_eq!(inside, day);
    // The tint stays when the scheme changes, and adapts itself.
    let tint = AdaptiveColor::new(Color::RED, Color::GREEN);
    for (scheme, expected) in [
        (ColorScheme::Light, Color::RED),
        (ColorScheme::Dark, Color::GREEN),
    ] {
        let (_, inside) = seen(|view| any(view.color_scheme(scheme).tint(tint)));
        assert_eq!(inside.primary(), expected);
        assert_ne!(inside.color(SystemColor::PrimaryDark), expected);
        assert_eq!(inside.text(), ColorPalette::of(scheme).text());
    }
}

#[test]
fn every_role_can_be_replaced() {
    use SystemColor::*;
    let roles = [
        Background,
        BackgroundSecondary,
        BackgroundTertiary,
        Text,
        TextSecondary,
        TextTertiary,
        TextInverse,
        Primary,
        PrimaryLight,
        PrimaryDark,
        Secondary,
        Accent,
        AccentHighlight,
        Success,
        Error,
        Warning,
        Info,
        Border,
        Divider,
        Surface,
        SurfaceVariant,
        ButtonBackground,
        HeaderButtonHover,
        HeaderButtonPressed,
        MenuHover,
        MenuActive,
        Overlay,
        Shadow,
        WindowBackground,
        WindowBorder,
        WindowTitlebarBackground,
        WindowTitlebarTextActive,
        WindowTitlebarTextInactive,
        WindowTitlebarBorder,
        WindowShadow,
        Gray,
        Blue,
        Green,
        Orange,
        Pink,
        Purple,
        Red,
        Yellow,
    ];
    let odd = Color::rgb(1u8, 2u8, 3u8);
    for role in roles {
        let changed = ColorPalette::dark().with(role, odd);
        for other in roles {
            let expected = match other == role {
                true => odd,
                false => ColorPalette::dark().color(other),
            };
            assert_eq!(changed.color(other), expected, "{other:?} with {role:?}");
        }
    }
    let palette = ColorPalette::light();
    assert_eq!(palette.color(MenuHover), palette.menu_hover());
    assert_eq!(palette.color(Text), palette.text());
    assert_eq!(palette.color(Blue), palette.blue().base);
}

#[test]
fn colors_say_what_they_are_in_the_palette_around_them() {
    let (light, dark) = (ColorPalette::light(), ColorPalette::dark());
    let own = AdaptiveColor::new(Color::WHITE, Color::BLACK);
    assert_eq!(own.resolve(&light), Color::WHITE);
    assert_eq!(own.resolve(&dark), Color::BLACK);
    let fixed = AdaptiveColor::from(Color::RED);
    assert_eq!(fixed.resolve(&dark), Color::RED);
    assert_eq!(
        SystemColor::Blue.with_opacity(0.5).resolve(&dark),
        dark.blue().base.with_opacity(0.5)
    );
    assert_eq!(own.with_opacity(0.25).resolve(&dark).a, 0.25);
    // A color of an application is the same everywhere.
    for scheme in SCHEMES {
        let host = Host::new(window(Rectangle::new().fill(Color::RED)).color_scheme(scheme));
        assert_eq!(host.at(50, 50), Color::RED.to_bgra());
    }
}

#[test]
fn a_part_of_a_window_can_differ() {
    let half = |scheme: Option<ColorScheme>| {
        let content = Spacer::new()
            .frame(100.0, 100.0)
            .background(SystemColor::Background);
        match scheme {
            Some(scheme) => any(content.color_scheme(scheme)),
            None => any(content),
        }
    };
    let both = HStack::new((half(None), half(Some(ColorScheme::Light))))
        .spacing(0.0)
        .frame(320.0, 100.0)
        .content_alignment(crate::Alignment::Leading);
    let host = Host::new(window(both).color_scheme(ColorScheme::Dark));
    let middle = (0..HEIGHT)
        .find(|y| host.at(150, *y) == ColorPalette::light().background().to_bgra())
        .expect("the light part")
        + 50;
    assert_eq!(
        host.at(50, middle),
        ColorPalette::dark().background().to_bgra()
    );
    assert_eq!(
        host.at(150, middle),
        ColorPalette::light().background().to_bgra()
    );
    assert_eq!(
        host.at(300, 5),
        ColorPalette::dark().window_background().to_bgra()
    );
}

#[test]
fn what_opens_from_a_view_looks_like_the_view() {
    let kinds: [(&str, fn(State<bool>) -> Any1); 3] = [
        ("sheet", |shown| {
            any(Text::new("Behind").sheet(shown, || Text::new("Sheet").frame(120.0, 80.0)))
        }),
        ("alert", |shown| {
            any(Text::new("Behind").alert(shown, crate::views::Alert::new("Really?")))
        }),
        ("popover", |shown| {
            any(Text::new("Behind").popover(shown, || Text::new("More").frame(120.0, 60.0)))
        }),
    ];
    for (name, make) in kinds {
        let open = |scheme: ColorScheme| {
            // Only the view is dark. The window is not.
            let host = Host::new(window(make(state(true)).color_scheme(scheme)));
            host.screen
        };
        let [light, dark] = SCHEMES.map(open);
        // Panels let 40 % of the light window behind them through.
        let count = |screen: &[u32], like: fn(f32) -> bool| {
            screen
                .iter()
                .filter(|pixel| like(brightness(**pixel)))
                .count()
        };
        assert!(count(&light, |panel| panel > 0.9) > 1500, "{name}");
        assert!(count(&dark, |panel| panel < 0.55) > 1500, "{name}");

        // And one that is open follows.
        let scheme = state(ColorScheme::Light);
        let shown = state(true);
        let mut host = Host::new(Following(scheme.clone(), move |scheme| {
            window(make(shown.clone()).color_scheme(scheme))
        }));
        assert!(host.screen == light, "{name}");
        scheme.set(ColorScheme::Dark);
        assert!(host.settle() == dark, "{name} did not follow");
    }
}

#[test]
fn a_context_menu_looks_like_its_view() {
    let menu = || Menu::new(alloc::vec![MenuItemContent::new("Open")]);
    let open = |scheme: ColorScheme, inside: bool| {
        let content = Rectangle::new().fill(Color::BLUE).context_menu(menu());
        let mut host = match inside {
            true => Host::new(window(content.color_scheme(scheme))),
            false => {
                let mut host = Host::new(window(Spacer::new()).color_scheme(scheme));
                let at = crate::geometry::Point::new(20.0, 20.0);
                host.pipeline.open_context_menu_at(menu(), at);
                host.settle();
                host
            }
        };
        if inside {
            host.mouse(MouseButton::Right, 20.0, 20.0);
        }
        assert!(host.pipeline.context_menu_is_open());
        // Beside the label, inside the menu.
        host.at(30, 30)
    };
    for inside in [true, false] {
        let light = open(ColorScheme::Light, inside);
        let dark = open(ColorScheme::Dark, inside);
        assert!(brightness(light) > 0.6, "{light:x}");
        assert!(brightness(dark) < 0.4, "{dark:x}");
    }
}

fn brightness(pixel: u32) -> f32 {
    [16, 8, 0]
        .map(|at| (pixel >> at & 0xff) as f32)
        .iter()
        .sum::<f32>()
        / 765.0
}

#[test]
fn a_window_colors_its_own_frame() {
    let framed = |scheme| {
        Host::new(
            Window::new("Title", Spacer::new())
                .size(Size::new(WIDTH as f32, HEIGHT as f32))
                .color_scheme(scheme),
        )
    };
    let [light, dark] = SCHEMES.map(framed);
    let palette = ColorPalette::dark();
    assert_eq!(
        dark.at(6, 8),
        palette.window_titlebar_background().to_bgra()
    );
    assert_eq!(dark.at(160, 150), palette.window_background().to_bgra());
    assert_ne!(light.at(6, 8), dark.at(6, 8));
    // The buttons are part of the title bar, with icons that stand out from it.
    for host in [&light, &dark] {
        let bar = host.at(6, 8);
        assert_eq!(host.at(WIDTH - 4, 8), bar);
        let contrast = (WIDTH - 60..WIDTH - 4)
            .flat_map(|x| (4..24).map(move |y| (x, y)))
            .map(|(x, y)| (brightness(host.at(x, y)) - brightness(bar)).abs())
            .fold(0.0, f32::max);
        assert!(contrast > 0.5, "{contrast}");
    }

    let scheme = state(ColorScheme::Light);
    let mut host = Host::new(Following(scheme.clone(), |scheme| {
        Window::new("Title", Spacer::new())
            .size(Size::new(WIDTH as f32, HEIGHT as f32))
            .color_scheme(scheme)
    }));
    scheme.set(ColorScheme::Dark);
    assert!(host.settle() == dark.screen);
    // The first call is the outermost, as for the modifiers inside.
    let both = window(Spacer::new())
        .tint(Color::RED)
        .background_color(SystemColor::Primary)
        .color_scheme(ColorScheme::Dark);
    assert_eq!(Host::new(both).at(9, 9), Color::RED.to_bgra());
}

#[test]
fn colors_set_by_hand_win() {
    let own = TabStyle {
        background_color: Color::RED,
        ..TabStyle::default()
    };
    let tabs = TabView::new(alloc::vec![TabItem::new("One", Spacer::new)])
        .chrome_style(crate::views::style::ChromeStyle::Simple)
        .style(own);
    let host = Host::new(window(tabs).color_scheme(ColorScheme::Dark));
    let red = host
        .screen
        .iter()
        .filter(|pixel| **pixel == Color::RED.to_bgra());
    assert!(red.count() > 5000);

    let material = GlassMaterial::regular().tint(Color::GREEN).blur_radius(0.0);
    let glass = Surface::section(Spacer::new().frame(320.0, 200.0)).material(material.opacity(1.0));
    let host = Host::new(window(glass).color_scheme(ColorScheme::Dark));
    assert_eq!(host.at(160, 100), Color::GREEN.to_bgra());
}

#[test]
fn selected_text_and_marked_text_use_the_palette() {
    let text = || state(String::from("Selected words"));
    let cursor = state(crate::views::TextSelection {
        anchor: TextPosition { byte: 0 },
        caret: TextPosition { byte: 8 },
    });
    for scheme in SCHEMES {
        let palette = ColorPalette::of(scheme);
        let highlight =
            crate::views::style::text_selection_highlight(palette.primary(), palette.background());
        let view = TextView::new(text(), cursor.clone());
        let given = view.clone().selection_color(highlight);
        let shown = |view: TextView| Host::new(window(view).color_scheme(scheme)).screen;
        assert!(shown(view) == shown(given));

        let code = RichText::new(TextSpan::new("code").code());
        let marked = palette.text().with_opacity(0.08);
        let given = RichText::new(TextSpan::new("code").monospaced().background(marked));
        let shown = |view: RichText| Host::new(window(view).color_scheme(scheme)).screen;
        assert!(shown(code) == shown(given));
    }
}

#[test]
fn hover_and_focus_use_the_palette_too() {
    let field = || {
        any(VStack::new((
            Button::new("One").header_style(),
            TextField::new(state(String::new())),
        )))
    };
    let used = |scheme| {
        let mut host = Host::new(window(field()).color_scheme(scheme));
        let (keycode, modifiers) = (KeyCode::Tab, KeyModifiers::empty());
        for _ in 0..2 {
            (host.pipeline)
                .handle_event(&Event::Keyboard(KeyEvent::Pressed { keycode, modifiers }));
            (host.pipeline)
                .handle_event(&Event::Keyboard(KeyEvent::Released { keycode, modifiers }));
        }
        host.settle();
        host.screen
    };
    assert!(brightest_area(&used(ColorScheme::Dark)) < 0.5);
}

/// Counts how often it is told about a new description of itself.
#[derive(Clone)]
struct Counted(Rc<Cell<usize>>);

impl View for Counted {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_children_and_updater(
            self.clone(),
            |_| crate::views::modifiers::BackgroundRenderObject::new(Color::RED),
            |_, view: &Self| {
                view.0.set(view.0.get() + 1);
                crate::element::UpdateResult::NoChange
            },
            |_| Vec::new(),
        ))
    }

    fn is_unchanged_from(&self, _: &dyn View) -> bool {
        true
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[test]
fn setting_the_same_colors_again_costs_the_views_inside_nothing() {
    let (tick, count) = (state(0), Rc::new(Cell::new(0)));
    let counted = Counted(count.clone());
    let mut host = Host::new(Following(tick.clone(), move |tick| {
        let scheme = SCHEMES[usize::from(tick >= 3)];
        window(counted.clone().tint(Color::RED).disabled(false))
            .color_scheme(scheme)
            .tint(SystemColor::Green)
    }));
    let before = count.get();
    for value in 1..3 {
        tick.set(value);
        host.settle();
    }
    assert_eq!(count.get(), before, "nothing changed");
    tick.set(3);
    host.settle();
    assert_eq!(count.get(), before + 1);
}

#[test]
fn a_window_follows_the_system_only_if_it_says_so() {
    use crate::update_system_preferences;

    let tell = |scheme| {
        update_system_preferences(|preferences| preferences.color_scheme = scheme);
    };
    let content = || Surface::floating(Toggle::new(state(true)).padding(20.0)).frame(200.0, 100.0);
    let shown = |scheme| {
        let window = window(content()).decorated(true).color_scheme(scheme);
        Host::new(window).screen
    };
    let [light, dark] = SCHEMES.map(shown);

    let mut follows = Host::new(Following(state(()), move |()| {
        window(content())
            .decorated(true)
            .follow_system_color_scheme()
    }));
    let mut plain = Host::new(Following(state(()), move |()| {
        window(content()).decorated(true)
    }));
    for (scheme, expected) in [
        (None, &light),
        (Some(ColorScheme::Dark), &dark),
        (Some(ColorScheme::Light), &light),
        (Some(ColorScheme::Dark), &dark),
        (None, &light),
    ] {
        tell(scheme);
        follows.pipeline.invalidate_descriptions();
        assert!(follows.settle() == expected, "{scheme:?}");
        plain.pipeline.invalidate_descriptions();
        assert!(plain.settle() == light, "light is the default");
    }
}

#[test]
fn following_the_system_combines_with_palettes_and_the_last_choice_wins() {
    use crate::update_system_preferences;

    let night = ColorPalette::dark().with(SystemColor::Surface, Color::RED);
    let day = ColorPalette::light().with(SystemColor::Surface, Color::GREEN);
    let surface = |around: &dyn Fn(Window<Any1>) -> Window<Any1>| {
        seen(|view| any(around(window(view)))).1.surface()
    };
    for (scheme, own) in [
        (ColorScheme::Light, Color::GREEN),
        (ColorScheme::Dark, Color::RED),
    ] {
        update_system_preferences(|preferences| preferences.color_scheme = Some(scheme));
        let both = |window: Window<Any1>| window.palettes(day.clone(), night.clone());
        let follow = Window::follow_system_color_scheme;
        assert_eq!(surface(&|window| follow(both(window))), own);
        assert_eq!(surface(&|window| both(follow(window))), own, "either order");
        // One palette is for its scheme, and chooses it when it comes last.
        let palette = |window: Window<Any1>| window.palette(night.clone());
        assert_eq!(surface(&|window| palette(follow(window))), Color::RED);
        let is_night = surface(&|window| follow(palette(window))) == Color::RED;
        assert_eq!(is_night, scheme == ColorScheme::Dark);
        let light = surface(&|window| follow(window).color_scheme(ColorScheme::Light));
        assert_eq!(light, ColorPalette::light().surface());
    }
}

/// Notes the first day of the week whenever it is described, and is otherwise
/// always the same.
#[derive(Clone)]
struct Weekday(Rc<Cell<Option<u8>>>);

impl View for Weekday {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |view| {
            view.0
                .set(crate::SystemPreferences::current().first_weekday);
            Box::new(Text::new("Day"))
        }))
    }

    fn is_unchanged_from(&self, _: &dyn View) -> bool {
        true
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[test]
fn what_reads_the_system_is_described_again_wherever_it_is() {
    use crate::views::{GeometryReader, GridView, LazyVStack, ListView, Table, TableColumn};
    let none = || state(None::<usize>);
    let items = || state(alloc::vec![1]);
    let places: Vec<(&str, Box<dyn Fn(Weekday) -> Any1>)> = alloc::vec![
        ("plain", Box::new(|day| any(day.padding(4.0)))),
        ("same colors", Box::new(|day| any(day.tint(Color::RED)))),
        (
            "lazy",
            Box::new(|day| any(ScrollView::new(
                LazyVStack::new(3, 20.0, move |_| day.clone())
            ))),
        ),
        (
            "list",
            Box::new(move |day| any(
                ListView::new(items(), none(), 20.0, move |_, _, _| day.clone())
            )),
        ),
        (
            "grid",
            Box::new(move |day| any(
                GridView::new(items(), none(), 2, 20.0, move |_, _, _| day.clone())
            )),
        ),
        (
            "table",
            Box::new(move |day| any(Table::new(
                items(),
                |item| *item,
                alloc::vec![TableColumn::new("Day", move |_: &i32| day.clone())],
            ))),
        ),
        (
            "geometry",
            Box::new(|day| any(GeometryReader::new(move |_| day.clone()))),
        ),
        (
            "tab",
            Box::new(|day| any(TabView::new(alloc::vec![
                TabItem::new("One", move || day.clone())
            ]))),
        ),
        (
            "navigation",
            Box::new(|day| {
                any(NavigationView::new((
                    NavigationLink::new("One", move || day.clone()),
                    NavigationLink::new("Two", || Text::new("Two")),
                )))
            }),
        ),
        (
            "sheet",
            Box::new(|day| any(Text::new("Behind").sheet(state(true), move || day.clone()))),
        ),
    ];
    for (name, place) in places {
        crate::update_system_preferences(|preferences| preferences.first_weekday = None);
        let seen = Rc::new(Cell::new(Some(9)));
        let content = place(Weekday(seen.clone()));
        let mut host = Host::new(Following(state(()), move |()| window(content.clone())));
        assert_eq!(seen.get(), None, "{name}");
        crate::update_system_preferences(|preferences| preferences.first_weekday = Some(1));
        host.pipeline.invalidate_descriptions();
        host.settle();
        assert_eq!(seen.get(), Some(1), "{name}");
        seen.set(None);
        host.pipeline.request_redraw();
        host.settle();
        assert_eq!(seen.get(), None, "{name}: once is enough");
    }
}
