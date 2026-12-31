//! A room behind glass: a player, the heating and the time of day. All of it is one
//! state, and each control changes its part of it.
use crate::{
    FRAMES, HEIGHT, Studio, WIDTH,
    parts::{Watch, at, dial, text},
    silk::{self, Fold, hex},
    state,
};
use scarlet_ui_core::{event::TouchPhase, prelude::*};
use std::time::Duration;

const SCARLET: u32 = 0xD81B3C;
const TIMES: [&str; 3] = ["Day", "Evening", "Night"];
/// How long the recording is, in seconds.
const LENGTH: f32 = 221.0;

fn colors(colors: [u32; 6]) -> Vec<(f32, Color)> {
    let places = [0.0, 0.16, 0.34, 0.52, 0.78, 1.0];
    places.into_iter().zip(colors.map(hex)).collect()
}

/// Two large folds. The edge of the first one comes down from the top and leaves at
/// the right, only through the lens of the title. The second one is weaker and lies
/// behind the cards, so that their glass has something to blur.
pub fn cloth(dark: bool) -> Vec<Fold> {
    const EDGE: &[f32] = &[-0.75, -0.50, -0.14, 0.27, 0.47];
    vec![
        Fold {
            from: &[-1.2, -1.0, -0.7, -0.4, -0.1],
            to: EDGE,
            colors: colors(if dark {
                [0x7A1029, 0x7A1029, 0x841129, 0x94142E, 0xA81934, 0xBC1F3A]
            } else {
                [0xD81B3C, 0xD81B3C, 0xDC213D, 0xE22B3F, 0xEA3842, 0xF14646]
            }),
            steps: 260,
        },
        Fold {
            from: EDGE,
            to: &[0.65, 0.80, 1.0, 1.3, 1.5],
            colors: colors(if dark {
                [0x35081A, 0x430A1D, 0x510C21, 0x5C0D24, 0x640E26, 0x680F27]
            } else {
                [0xAE1233, 0xBC1536, 0xC81839, 0xD21A3B, 0xD81B3C, 0xDA1E3D]
            }),
            steps: 260,
        },
        Fold {
            from: &[0.68, 0.61, 0.66, 0.79, 0.90],
            to: &[1.18, 1.15, 1.22, 1.38, 1.50],
            colors: colors(if dark {
                [0x981A37, 0x8C1733, 0x7C142E, 0x6C112A, 0x5E0E26, 0x540C23]
            } else {
                [0xF04348, 0xEB3B45, 0xE43142, 0xDC263F, 0xD41D3C, 0xCE1A3A]
            }),
            steps: 260,
        },
    ]
}

/// What can be set in the room.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Settings {
    time: usize,
    degrees: f32,
    seconds: f32,
}

impl Settings {
    /// As it is shown, so that two that look the same are the same.
    fn shown(&self) -> [String; 3] {
        let seconds = self.seconds.round() as u32;
        [
            TIMES[self.time].into(),
            format!("{:.1}°", self.degrees),
            format!("{}:{:02}", seconds / 60, seconds % 60),
        ]
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Room {
    now: Settings,
    saved: Settings,
    playing: bool,
    /// The way back to what is saved, from where it began.
    undo: Option<(Settings, f32)>,
}

impl Room {
    /// What is not as it was saved.
    fn changes(&self) -> Vec<String> {
        let pairs = self.now.shown().into_iter().zip(self.saved.shown());
        pairs
            .filter(|(now, saved)| now != saved)
            .map(|(now, _)| now)
            .collect()
    }

    fn undo(&mut self) {
        self.now.time = self.saved.time;
        self.undo = Some((self.now, 0.0));
    }

    /// Go on for one frame.
    fn advance(&mut self, elapsed: Duration) {
        const WAY: f32 = 0.7;
        if let Some((from, time)) = &mut self.undo {
            *time = (*time + elapsed.as_secs_f32() / WAY).min(1.0);
            let part = *time * *time * (3.0 - 2.0 * *time);
            let mix = |from: f32, to: f32| from + (to - from) * part;
            self.now.degrees = mix(from.degrees, self.saved.degrees);
            self.now.seconds = mix(from.seconds, self.saved.seconds);
            if *time == 1.0 {
                self.now = self.saved;
                self.undo = None;
            }
        } else if self.playing {
            self.now.seconds = (self.now.seconds + elapsed.as_secs_f32()).min(LENGTH);
        }
    }
}

/// Where the pointer holds the mark of the title: on the last and the first letters.
const TITLE_ENDS: [f32; 2] = [988.0, 244.0];
const TITLE_MIDDLE: f32 = 146.0;

/// The name with a mark that is as wide on its first letters as on its last ones.
fn title() -> impl View + Clone {
    let word = |text: &str| {
        Text::new(text)
            .font_size(211.0)
            .weight(FontWeight::Heavy)
            .color(Color::WHITE)
    };
    let last = word("UI")
        .offset(0.0, -24.0)
        .padding_insets(EdgeInsets::new(82.0, 0.0, 82.0, 0.0))
        .frame_height(208.0)
        .selection_item(1_usize);
    let first = Spacer::new()
        .frame(369.5, 208.0)
        .selection_item(0_usize)
        .offset(-4.0, 0.0);
    HStack::new((
        ZStack::new((word("Scarlet"), first)).alignment(Alignment::Leading),
        last,
    ))
    .spacing(14.0)
    .selection_mark(state(1_usize))
    .fill(Color::WHITE.with_opacity(0.0))
    .corner_radius(60.0)
}

fn pane(
    dark: bool,
    width: f32,
    height: f32,
    content: impl View + Clone + 'static,
) -> impl View + Clone {
    let tint = if dark {
        hex(0x1C0810).with_opacity(0.50)
    } else {
        Color::WHITE.with_opacity(0.64)
    };
    content
        .frame(width, height)
        .surface_style(
            SurfaceStyle::bubble_glass()
                .material(GlassMaterial::new(64.0, tint))
                .elevation(ElevationRole::Overlay),
        )
        .corner_radius(32.0)
}

fn ink(dark: bool) -> Color {
    if dark { Color::WHITE } else { hex(0x2A0716) }
}

/// Text that is less important, but on glass of any color.
fn second(dark: bool, content: &str, size: f32) -> Text {
    text(content, size)
        .monospaced_digits()
        .color(ink(dark).with_opacity(0.78))
}

fn player(dark: bool, room: &State<Room>) -> impl View + Clone {
    let names = VStack::new((
        text("Interview", 32.0)
            .weight(FontWeight::Semibold)
            .color(ink(dark)),
        second(dark, "Part 2 of 3", 20.0),
    ))
    .spacing(4.0)
    .alignment(Alignment::Leading);
    let play = Watch::new(room, |room| {
        let icon = if room.get().playing {
            Icon::PlayerPause
        } else {
            Icon::PlayerPlay
        };
        let room = room.clone();
        Button::icon_only(icon)
            .icon_size(IconSize::Pixels(40))
            .icon_filled()
            .background_color(hex(SCARLET))
            .text_color(Color::WHITE)
            .on_click(move || room.update(|room| room.playing = !room.playing))
            .frame(88.0, 88.0)
    });
    let top = HStack::new((play, names, Spacer::new()))
        .spacing(20.0)
        .alignment(Alignment::Center)
        .frame_width(360.0);
    let times = HStack::new((
        Watch::new(room, move |room| {
            second(dark, &room.get().now.shown()[2], 17.0)
        }),
        Spacer::new(),
        second(dark, "3:41", 17.0),
    ))
    .frame_width(360.0);
    let place = Slider::new(room.bind(|room| &mut room.now.seconds))
        .max(LENGTH)
        .frame_width(382.0);
    let place = VStack::new((place, times)).spacing(4.0);
    pane(dark, 424.0, 248.0, VStack::new((top, place)).spacing(32.0))
}

fn heating(dark: bool, room: &State<Room>) -> impl View + Clone {
    let ring = dial(
        room.bind(|room| &mut room.now.degrees),
        15.0..=25.0,
        208.0,
        18.0,
        hex(SCARLET),
    );
    let value = Watch::new(room, move |room| {
        text(&room.get().now.shown()[1], 48.0)
            .monospaced_digits()
            .weight(FontWeight::Bold)
            .color(ink(dark))
    });
    let label = second(dark, "Heating", 18.0).offset(0.0, 78.0);
    // A ring that is open below seems to sit too high.
    let content = ZStack::new((ring, value, label)).offset(0.0, 8.0);
    pane(dark, 248.0, 248.0, content)
}

fn times(room: &State<Room>) -> impl View + Clone {
    let empty = || Spacer::new().frame(1.0, 1.0);
    let names = TIMES.map(|name| TabItem::new(name, empty)).to_vec();
    TabView::with_selected_index(names, room.bind(|room| &mut room.now.time))
        .tab_bar_placement(TabBarPlacement::Top)
        .tab_bar_height(60.0)
        .tab_padding(39.3)
        .font_size(20.0)
        .frame(400.0, 90.0)
}

fn changes(dark: bool, room: &State<Room>) -> impl View + Clone {
    let content = Watch::new(room, move |state| {
        let room = state.get();
        let changes = room.changes();
        let count = changes.len();
        let button = |name: &str, fill: Color, label: Color, action: fn(&mut Room)| {
            let state = state.clone();
            Button::new(name)
                .font_size(18.0)
                .background_color(fill)
                .text_color(label)
                .enabled(count > 0 || room.undo.is_some())
                .on_click(move || state.update(action))
                .frame(170.0, 48.0)
        };
        let title = match count {
            0 => "No changes".into(),
            1 => "1 change".into(),
            count => format!("{count} changes"),
        };
        let list = match count {
            0 => "Nothing to save".into(),
            _ => changes.join(", "),
        };
        let words = VStack::new((
            text(&title, 22.0)
                .weight(FontWeight::Semibold)
                .color(ink(dark)),
            second(dark, &list, 17.0),
        ))
        .spacing(5.0);
        let buttons = HStack::new((
            button("Undo", ink(dark).with_opacity(0.10), ink(dark), Room::undo),
            button("Save", hex(SCARLET), Color::WHITE, |room| {
                room.saved = room.now;
            }),
        ))
        .spacing(12.0);
        VStack::new((words, buttons)).spacing(18.0)
    });
    pane(dark, 400.0, 172.0, content)
}

fn scene(scheme: ColorScheme, room: &State<Room>) -> Studio {
    set_glass_lens(GlassLens::SoapBubble);
    let dark = scheme == ColorScheme::Dark;
    let cloth = silk::view(hex(0x14060E), cloth(dark)).frame(WIDTH, HEIGHT);
    let line = text("Declarative UI for Rust.", 30.0)
        .weight(FontWeight::Medium)
        .color(Color::WHITE);
    let scene = ZStack::new(vec![
        at(0.0, 0.0, cloth),
        at(63.0, 18.0, title()),
        at(70.0, 272.0, line),
        at(72.0, 344.0, player(dark, room)),
        at(528.0, 344.0, heating(dark, room)),
        at(808.0, 344.0, times(room)),
        at(808.0, 420.0, changes(dark, room)),
    ])
    .alignment(Alignment::TopLeading);
    let mut studio = Studio::new(scheme, scene);
    studio.press(TITLE_ENDS[0], TITLE_MIDDLE);
    // The mark follows a pointer that has moved a little.
    studio.move_to(TITLE_ENDS[0] - 6.0, TITLE_MIDDLE);
    studio.move_to(TITLE_ENDS[0], TITLE_MIDDLE);
    studio.wait(1500);
    studio
}

const SAVED: Settings = Settings {
    time: 0,
    degrees: 21.5,
    seconds: 84.0,
};

fn room(now: Settings) -> State<Room> {
    state(Room {
        now,
        saved: SAVED,
        playing: false,
        undo: None,
    })
}

/// The marks of the title and of the tabs are held, so that both are lenses.
pub fn picture(scheme: ColorScheme) -> Studio {
    let now = Settings {
        time: 1,
        degrees: 19.0,
        seconds: 84.0,
    };
    let mut studio = scene(scheme, &room(now));
    studio.touch(1, TouchPhase::Down, 1008.0, 374.0);
    studio.wait(1000);
    studio
}

/// Something that a finger does: from when until when it is down, and its way.
struct Drag {
    down: [f32; 2],
    from: (f32, f32),
    to: (f32, f32),
}

/// One after the other, each before the last one has ended. Times are in seconds.
const DRAGS: [Drag; 4] = [
    // From Day to Evening.
    Drag {
        down: [2.4, 3.5],
        from: (866.0, 374.0),
        to: (1000.0, 374.0),
    },
    // The place in the recording.
    Drag {
        down: [3.3, 4.5],
        from: (240.0, 515.0),
        to: (331.0, 515.0),
    },
    // The heating, down, by the left side of its ring.
    Drag {
        down: [4.3, 5.5],
        from: (558.0, 462.0),
        to: (558.0, 492.0),
    },
    // The button that undoes all of it.
    Drag {
        down: [5.9, 6.1],
        from: (917.0, 541.0),
        to: (917.0, 541.0),
    },
];
const FILM: f32 = 7.6;

/// How far a movement between two times has come, slow at both ends.
fn part(time: f32, from: f32, to: f32) -> f32 {
    let part = ((time - from) / (to - from)).clamp(0.0, 1.0);
    part * part * part * (part * (6.0 * part - 15.0) + 10.0)
}

/// Everything is moved by a pointer or a finger, and ends as it began. The pointer
/// holds the mark of the title all the time.
pub fn film(scheme: ColorScheme, mut show: impl FnMut(u32, &mut Studio)) {
    let room = room(SAVED);
    let mut studio = scene(scheme, &room);
    for frame in 0..(FILM * FRAMES as f32) as u32 {
        let time = frame as f32 / FRAMES as f32;
        let along = part(time, 0.4, 1.5) - part(time, 1.6, 2.7);
        let [last, first] = TITLE_ENDS;
        let x = last + (first - last) * along;
        studio.send_mouse(MouseEvent::Moved { x, y: TITLE_MIDDLE });
        for (id, Drag { down, from, to }) in (1..).zip(DRAGS) {
            let is_down = |time: f32| (down[0]..down[1]).contains(&time);
            let phase = match (is_down(time - 1.0 / FRAMES as f32), is_down(time)) {
                (false, true) => TouchPhase::Down,
                (true, true) => TouchPhase::Move,
                (true, false) => TouchPhase::Up,
                (false, false) => continue,
            };
            // It rests a little before and after it moves.
            let part = part(time, down[0] + 0.15, down[1] - 0.1);
            let x = from.0 + (to.0 - from.0) * part;
            let y = from.1 + (to.1 - from.1) * part;
            studio.send_touch(id, phase, x, y);
        }
        let elapsed = Duration::from_secs(1) / FRAMES;
        if room.get().undo.is_some() {
            room.update(|room| room.advance(elapsed));
        }
        studio.advance(elapsed);
        show(frame, &mut studio);
    }
}
