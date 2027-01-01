# Controls for forms

All of these take a `State` or a `Binding` of what they change, work with the mouse,
fingers, the keyboard and screen readers, and follow light and dark.

| To change | Use |
| --- | --- |
| Yes or no | `Checkbox`, or `Toggle` for what takes effect at once |
| One of a few values | `Picker` |
| A number | `NumberField`, `Stepper`, or `Slider` where the exact value does not matter |
| A number, with a look of your own | [`ValueControl`](CUSTOM_CONTROLS.md) |
| A smallest and a largest number | `RangeSlider` |
| A day | `DatePicker`, or `Calendar` to show the month |
| A time | `TimePicker`, or `DateTimePicker` for a day and a time |
| A color | `ColorPicker` |
| Text | `TextField`, `SearchField`, `TextView` for several lines |

Buttons and toggles can get [a look of your own](CUSTOM_CONTROLS.md#buttons-and-toggles).

```rust
let form = VStack::new((
    Checkbox::new("Send a receipt", receipt),
    Picker::new(unit)
        .option(Unit::Metric, "Metric")
        .option(Unit::Imperial, "Imperial")
        .style(PickerStyle::Segmented),
    HStack::new((
        NumberField::new(copies.clone()).range(1..=99).frame_width(60.0),
        Stepper::new(copies).range(1..=99),
    )),
    DatePicker::new(due).range(first..=last),
));
```

Every control has `enabled`, and `.disabled(true)` turns off all controls in a view.
Most have `on_change`, which runs only for changes that people make.

## Picker

`PickerStyle::Menu` takes the least room, `Segmented` suits two to five short options,
and `Radio` puts them one below the other. The values can be of any type that can be
compared, so that no index has to be kept.

The pill of a segmented picker can be picked up and moved to another option. The value
changes when it is let go.

## Numbers

A `Stepper` and a `NumberField` take every integer and floating point type. The field
sets the value while typing as long as it is within the range. Enter and leaving the
field bring it to the range, and anything that is no number back to the last value. The
arrow keys take a step, except in a browser, which keeps them to itself.

A `RangeSlider` has two values, which do not pass each other. Tab goes from one thumb
to the other, and two fingers move a thumb each:

```rust
let price = RangeSlider::new(lowest, highest)
    .range(0.0..=200.0)
    .step(5.0)
    .minimum_distance(10.0)
    .labels("Lowest price", "Highest price");
```

## Dates

`Date` is a day without a time zone. The library does not ask for the current time, so
give `today` if it should be marked. `CalendarFormat::japanese()` and `english()` have
the names, and each part can be set for other languages:

```rust
let format = CalendarFormat::english()
    .first_weekday(0)
    .weekdays(["So", "Mo", "Di", "Mi", "Do", "Fr", "Sa"])
    .month_buttons("Voriger Monat", "Nächster Monat");
let view = DatePicker::new(due).format(format);
```

`CalendarFormat::system()` has the names of the user's language if it is one of these
two, English otherwise, and the first day of the week that the system tells. A calendar
only uses it when asked to.

In a calendar, the arrow keys go to other days and weeks, and Page Up and Page Down to
other months.

## Times

`Time` is a time of a day to the second, and `DateTime` a day with a time. Neither knows
a time zone.

```rust
let alarm = TimePicker::new(alarm)
    .range(Time::new(6, 0, 0).unwrap()..=Time::new(22, 0, 0).unwrap())
    .minute_step(5)
    .format(TimeFormat::english().twelve_hour(true));
let start = DateTimePicker::new(start).range(first..=last);
```

The columns of a time are dragged, clicked or turned with the wheel. With the keyboard,
up and down change a column, left, right and Tab go to another one, and digits set it.
`seconds(true)` adds a column. `TimeFormat::japanese()` and `english()` have the names,
and `text` writes a time in any other way.

A `DateTimePicker` offers fewer times on the first and the last day of its range. To
place the day and the time yourself, bind each to its part:

```rust
let day = DatePicker::new(start.bind(|start| &mut start.date));
let time = TimePicker::new(start.bind(|start| &mut start.time));
```

## Colors

```rust
let ink = ColorPicker::new(ink)
    .label("Ink")
    .opacity(true)
    .preset("Black", Color::BLACK)
    .preset("Red", Color::rgb(0xD9, 0x3A, 0x32));
```

The picker has an area for saturation and brightness, a bar for the hue, and a field for
a hexadecimal number with 3, 4, 6 or 8 digits. `opacity(true)` adds a bar for the
opacity, which otherwise stays as it is. The color is set all through a drag. A gray
color has no hue, but the picker keeps the one it was at while it is on the page.

Give the presets names, since a screen reader can say nothing else about them. `names`
sets what it calls the other parts.

## Editing text

A line that is longer than its field moves with the caret. `TextField` and `TextView`
share these keys, with Command and Option in place of Control on macOS:

| Keys | |
| --- | --- |
| Control and left or right | To the end of a word. In Japanese, a word ends where the script changes. |
| Control and Backspace or Delete | Delete up to there |
| Control and Z | Take back the last edit, or the last word that was typed |
| Control, Shift and Z, or Control and Y | Make it again |

The edits are forgotten when the application sets another text. A `TextView` leaves
these keys to the application if a view has a shortcut with them, with
`on_edit_action`, and with `undo(false)`.

`TextField::secure(true)` is for passwords: it shows dots, and the text can be neither
copied nor read by assistive technology.

`SearchField` has a magnifying glass and a button that clears it.

## Showing more

`DisclosureGroup` opens and closes what is below its title. `Spinner` shows that
something is going on when it is not known for how long; `ProgressView` is for when it
is. To tell about something that has happened, see
[toasts](SHEETS_AND_ALERTS.md#toasts).

## Text that changes

The controls stay in place while their value changes. All digits in them have the same
width. A `TimePicker` and a `DatePicker` have room for the widest time or day of their
format, and a `Stepper` for the widest label in its range. Without a range, a `Stepper`
only gets wider. A `frame` around a control still decides about its width.

To find the widest text, a `TimeFormat`, a `CalendarFormat` or a `Stepper` calls your
function with other values than the current one, so the function should do nothing but
make the text.

An open popover or menu stays where it is when the view it belongs to gets another
size. It follows the view when that is scrolled or the window gets another size.

For text of your own, see [text that changes](RICH_TEXT.md#text-that-changes).

## Gauges

A `Gauge` shows where a value is within a range, such as how full a disk is. It takes no
input.

```rust
let disk = Gauge::new(used)
    .range(0.0..=512.0)
    .label("Disk")
    .value_text(format!("{used:.0} GB"))
    .band(0.0..=400.0, SystemColor::Success)
    .band(400.0..=512.0, SystemColor::Error)
    .style(GaugeStyle::Circular);
```

The gauge has the color of the band that the value is in, and the others show faintly.
Without bands, it has the color of the brand. Not everybody can tell the colors apart,
so let the text say what matters. A circular gauge grows with a `frame` around it.

## Badges

A badge says that something is new, or how much of it:

```rust
let tabs = TabView::new(vec![
    TabItem::new("Inbox", inbox).badge(unread),
    TabItem::new("Updates", updates).badge(has_updates),
]);
let link = NavigationLink::new("Inbox", inbox).badge(unread);
let button = Button::new("Messages")
    .badge(Badge::count(unread).label(format!("{unread} unread messages")));
```

A number is a count and `true` is a dot. Zero and `false` show nothing, and more than 99
is shown as `99+`. On a view, the badge is on the top right corner and takes no room, so
leave some space there, also within a `ScrollView`, which cuts off what is outside.

It covers a small part of an icon, and a gap around it, cut out of the icon, keeps the two
apart on every background. For this, put `.badge` on the `IconView` before other modifiers.
A longer count grows away from the icon.

On a button, the badge reaches as far beyond the top as beyond the right, and a longer count
grows to the left, over the button. Its right end stays where it is. Any other view, such as
a text, is hardly covered, and the count grows away from it.

Screen readers say the count in full after the name of the view, tab or link, or the
`label` if there is one. A dot without a label is "New".
