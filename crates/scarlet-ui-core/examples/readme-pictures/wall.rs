//! A wall of tiles, each with one part of the library.
use crate::{
    HEIGHT, Studio, WIDTH,
    glass::cloth,
    parts::{at, dial, quiet, shadow, text},
    silk::{self, hex},
    state,
};
use scarlet_ui_core::{event::TouchPhase, prelude::*};

const RADIUS: f32 = 26.0;

fn tile(
    width: f32,
    height: f32,
    fill: Color,
    content: impl View + Clone + 'static,
) -> impl View + Clone {
    let shadow = shadow(Size::new(width, height), RADIUS, 6.0, 20.0, 0.15);
    let body = content
        .frame(width, height)
        .background(fill)
        .clip_radius(RADIUS)
        .border_rounded(SystemColor::Text.with_opacity(0.08), 1.0, RADIUS);
    ZStack::new((shadow, body))
}

/// A row of the table: a name, a kind, a size in KB and a day.
type File = (&'static str, &'static str, u32, &'static str);

fn files() -> impl View + Clone {
    let files: Vec<File> = vec![
        ("Budget", "Table", 84, "12 May"),
        ("Floor plan", "Drawing", 1260, "10 May"),
        ("Guest list", "Table", 36, "11 May"),
        ("Invitation", "Text", 52, "7 May"),
        ("Photos", "Folder", 48200, "2 May"),
    ];
    let size = |file: &File| match file.2 {
        size if size < 1000 => format!("{size} KB"),
        size => format!("{:.1} MB", size as f32 / 1000.0),
    };
    let columns = [
        TableColumn::text("Name", |file: &File| file.0).sort_by_key(|file| file.0),
        TableColumn::text("Kind", |file: &File| file.1)
            .sort_by_key(|file| file.1)
            .width(120.0),
        TableColumn::text("Size", size)
            .sort_by_key(|file| file.2)
            .alignment(Alignment::Trailing)
            .width(110.0),
        TableColumn::text("Changed", |file: &File| file.3)
            .alignment(Alignment::Trailing)
            .width(120.0),
    ];
    Table::new(state(files), |file: &File| file.0, columns)
        .selection(state(Some("Guest list")))
        .sort_order(state(Some(TableSort::ascending(0))))
        .row_height(35.0)
        .frame(564.0, 204.0)
}

fn heat(dark: bool) -> impl View + Clone {
    let tint = if dark {
        hex(0x1C0810).with_opacity(0.45)
    } else {
        Color::WHITE.with_opacity(0.58)
    };
    let ring = dial(state(0.72), 0.0..=1.0, 176.0, 17.0, hex(0xD81B3C));
    let label = VStack::new((
        text("72", 48.0).weight(FontWeight::Bold),
        quiet("Drive", 15.0),
    ))
    .spacing(0.0);
    let plate = ZStack::new((ring, label))
        .frame(216.0, 216.0)
        .surface_style(
            SurfaceStyle::bubble_glass()
                .material(GlassMaterial::new(64.0, tint))
                .elevation(ElevationRole::Overlay),
        )
        .corner_radius(108.0);
    ZStack::new((
        silk::view(hex(0x14060E), cloth(dark)).frame(280.0, 268.0),
        plate,
    ))
}

fn month() -> impl View + Clone {
    let day = |day| Date::new(2027, 5, day).unwrap();
    Calendar::new(state(day(22)))
        .today(day(12))
        .format(CalendarFormat::english())
}

fn range() -> impl View + Clone {
    let names = [(0, "Day"), (1, "Week"), (2, "Month")];
    VStack::new((
        HStack::new((
            text("Activity", 18.0).weight(FontWeight::Semibold),
            Spacer::new(),
            quiet("5 h 20 min", 15.0),
        ))
        .alignment(Alignment::Center)
        .frame_width(248.0),
        Picker::new(state(0))
            .options(names)
            .style(PickerStyle::Segmented)
            .frame_width(190.0)
            .scale_effect(1.3)
            .frame(248.0, 48.0),
    ))
    .spacing(18.0)
}

fn words(dark: bool) -> impl View + Clone {
    let mark = if dark { hex(0xFF7A6A) } else { hex(0xC2183A) };
    RichText::new("Set ")
        .span(TextSpan::new("bold").bold())
        .text(", ")
        .span(TextSpan::new("slanted").italic())
        .text(" and ")
        .span(TextSpan::new("code").code())
        .text(" on one line, in any ")
        .span(
            TextSpan::new("size")
                .font_size(32.0)
                .weight(FontWeight::Semibold),
        )
        .text(" or ")
        .span(
            TextSpan::new("color")
                .color(mark)
                .weight(FontWeight::Semibold),
        )
        .text(", with ")
        .span(
            TextSpan::new("marks").background(hex(0xFFB066).with_opacity(if dark {
                0.38
            } else {
                0.55
            })),
        )
        .text(".")
        .font_size(18.0)
        .line_limit(None)
        .frame_width(244.0)
}

const NIGHT: u32 = 0x1A0D13;

fn terminal() -> impl View + Clone {
    let ground = hex(NIGHT);
    let [plain, faint, red, amber, green] =
        [0xF3E4E2, 0x8F6F74, 0xFF6A5C, 0xFFB866, 0x8FD6A4].map(hex);
    let mut grid = TextGridBuffer::new(27, 6, TextGridCell::blank(plain, ground));
    for (column, row, text, color) in [
        (0, 0, "$", red),
        (2, 0, "check --all", plain),
        (0, 1, "╭──────────┬──────┬───────╮", faint),
        (0, 2, "│          │      │       │", faint),
        (0, 3, "│          │      │       │", faint),
        (0, 4, "╰──────────┴──────┴───────╯", faint),
        (2, 2, "tables", plain),
        (13, 2, " 214", amber),
        (20, 2, "ok", green),
        (2, 3, "pictures", plain),
        (13, 3, "  96", amber),
        (20, 3, "ok", green),
        (0, 5, "$", red),
    ] {
        grid.write_text(column, row, text, color, ground);
    }
    TextGrid::new(state(grid))
        .cell_size(9.0, 20.0)
        .font_size(15.0)
        .background_color(ground)
        .cursor(Some(TextGridCursor::new(2, 5)))
        .cursor_color(red)
        .frame(243.0, 120.0)
}

fn waves() -> impl View + Clone {
    Drawing::new(|ctx, size| {
        let bars = 23;
        let step = size.width / bars as f32;
        for bar in 0..bars {
            let x = bar as f32 / (bars - 1) as f32;
            let swell = (-(x - 0.40) * (x - 0.40) / 0.05).exp();
            let height = 0.16
                + 0.78 * swell * (0.62 + 0.38 * (x * 41.0).sin())
                + 0.12 * (x * 9.0).cos().abs();
            let height = height.min(1.0) * size.height;
            let rect = Rect::from_xywh(
                step * bar as f32 + 2.0,
                (size.height - height) / 2.0,
                step - 4.0,
                height,
            );
            let color = Color::WHITE.with_opacity(if bar <= 11 { 1.0 } else { 0.38 });
            ctx.fill_rounded_rect(rect, 4.0, color);
        }
        let x = step * 12.0;
        ctx.fill_rounded_rect(
            Rect::from_xywh(x - 1.0, -8.0, 2.0, size.height + 16.0),
            1.0,
            hex(0xFFD9A8),
        );
        ctx.fill_circle(Point::new(x, -8.0), 5.0, hex(0xFFD9A8));
    })
    .paint_outsets(EdgeInsets::all(16.0))
    .frame(244.0, 88.0)
}

fn accent() -> impl View + Clone {
    let names = [
        ("Scarlet", 0xD81B3C),
        ("Coral", 0xFF6A4D),
        ("Amber", 0xFFB066),
        ("Leaf", 0x3FA85B),
        ("Lagoon", 0x2A9DA6),
        ("Sky", 0x2F6FDE),
        ("Iris", 0x834CC4),
        ("Coal", 0x2A1A20),
    ];
    let picker = ColorPicker::new(state(hex(0xD81B3C)))
        .label("Accent")
        .presets(names.map(|(name, color)| (name, hex(color))));
    HStack::new((
        text("Accent", 18.0)
            .weight(FontWeight::Semibold)
            .frame_width(96.0)
            .content_alignment(Alignment::Leading),
        picker,
        quiet("Scarlet", 15.0)
            .frame_width(96.0)
            .content_alignment(Alignment::Trailing),
    ))
    .spacing(0.0)
    .alignment(Alignment::Center)
}

fn tasks(dark: bool) -> impl View + Clone {
    let rows = state(vec![
        (0xD81B3C, "Sketch the cover", "Mon"),
        (0xFF8A55, "Pick two typefaces", "Tue"),
        (0x2A9DA6, "Print a proof", "Thu"),
        (0x834CC4, "Send invitations", "Fri"),
    ]);
    let card = if dark { hex(0x24161C) } else { Color::WHITE };
    ListView::new(
        rows,
        state(None::<usize>),
        44.0,
        move |_, (color, name, day), _| {
            HStack::new((
                Rectangle::new()
                    .fill(hex(color))
                    .corner_radius(5.0)
                    .frame(10.0, 10.0),
                text(name, 16.0),
                Spacer::new(),
                quiet(day, 14.0),
            ))
            .spacing(12.0)
            .alignment(Alignment::Center)
            .padding_insets(EdgeInsets::new(14.0, 0.0, 14.0, 0.0))
            .frame(268.0, 40.0)
            .background(silk::blend(
                card,
                hex(color),
                if dark { 0.26 } else { 0.13 },
            ))
            .clip_radius(12.0)
            .key(name)
        },
    )
    .reorderable(true)
    .frame(268.0, 176.0)
}

pub fn picture(scheme: ColorScheme) -> Studio {
    set_glass_lens(GlassLens::Drop);
    let dark = scheme == ColorScheme::Dark;
    let card = if dark { hex(0x24161C) } else { Color::WHITE };
    let ground = if dark { hex(0x10070B) } else { hex(0xF7E9E3) };
    let scene = ZStack::new(vec![
        at(0.0, 0.0, Rectangle::new().fill(ground).frame(WIDTH, HEIGHT)),
        at(28.0, 28.0, tile(280.0, 300.0, card, month())),
        at(28.0, 344.0, tile(280.0, 268.0, card, heat(dark))),
        at(324.0, 28.0, tile(600.0, 240.0, card, files())),
        at(324.0, 284.0, tile(292.0, 160.0, card, range())),
        at(632.0, 284.0, tile(292.0, 160.0, card, words(dark))),
        at(324.0, 460.0, tile(292.0, 152.0, hex(NIGHT), terminal())),
        at(632.0, 460.0, tile(292.0, 152.0, hex(0xD81B3C), waves())),
        at(
            940.0,
            28.0,
            tile(
                312.0,
                360.0,
                card,
                VStack::new((accent(), Spacer::new())).padding(20.0),
            ),
        ),
        at(940.0, 404.0, tile(312.0, 208.0, card, tasks(dark))),
    ])
    .alignment(Alignment::TopLeading);
    let mut studio = Studio::new(scheme, scene);
    studio.touch(1, TouchPhase::Down, 380.0, 390.0);
    studio.wait(900);
    studio.touch(1, TouchPhase::Move, 430.0, 390.0);
    studio.wait(400);
    studio.click(1096.0, 62.0);
    studio
}
