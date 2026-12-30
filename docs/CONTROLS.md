# Controls for forms

All of these take a `State` or a `Binding` of what they change, work with the mouse,
fingers, the keyboard and screen readers, and follow light and dark.

| To change | Use |
| --- | --- |
| Yes or no | `Checkbox`, or `Toggle` for what takes effect at once |
| One of a few values | `Picker` |
| A number | `NumberField`, `Stepper`, or `Slider` where the exact value does not matter |
| A day | `DatePicker`, or `Calendar` to show the month |
| Text | `TextField`, `SearchField`, `TextView` for several lines |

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

## Numbers

A `Stepper` and a `NumberField` take every integer and floating point type. The field
sets the value while typing as long as it is within the range. Enter and leaving the
field bring it to the range, and anything that is no number back to the last value. The
arrow keys take a step, except in a browser, which keeps them to itself.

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
