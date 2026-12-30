# Tables

A `Table` shows the items of a collection in rows and columns. People can sort
it by a column, change the widths of columns and select rows:

```rust
use scarlet_ui_core::prelude::*;

#[derive(Clone)]
struct File {
    path: String,
    size: u64,
}

let files: State<Vec<File>> = State::new(StateId::new(1), load_files());
let selected = State::new(StateId::new(2), None);

let table = Table::new(
    files.clone(),
    |file: &File| file.path.clone(),
    [
        TableColumn::text("Name", |file: &File| file.path.clone())
            .sort_by_key(|file| file.path.clone()),
        TableColumn::text("Size", |file: &File| format!("{} B", file.size))
            .sort_by_key(|file| file.size)
            .alignment(Alignment::Trailing)
            .width(90.0),
    ],
)
.selection(selected.clone())
.on_activate(|path: &String| open(path));
```

The second argument is the key that identifies an item. It must be different for
each. A selection consists of keys, so the same items stay selected when the
order or the collection changes. An item that is removed is not removed from the
selection.

A table fills the space it is offered. Give it a height with `frame` where that
is unlimited, such as in a `ScrollView`.

## Columns

`TableColumn::text` shows a line of text that is shortened to fit.
`TableColumn::new` shows any view, which may contain controls:

```rust
TableColumn::new("Done", |task: &Task| Toggle::new(task.done.clone()))
```

| Modifier | Effect |
| --- | --- |
| `sort_by`, `sort_by_key` | A click on the title sorts by this column, another one reverses it |
| `alignment` | Where the title and the cells are placed. The default is `Leading` |
| `width` | The initial width. Columns without one share what the others leave |
| `min_width` | How narrow the column can get. The default is 48 |
| `resizable(false)` | Dragging the edge of the title does not change the width |

Dragging an edge sets the width of its column and keeps the columns before it as
they are; columns after it that have no width go on sharing what is left. A
double click on the edge returns to the initial width. When the
columns are wider than the table, it scrolls horizontally and the titles follow.

## Order

Sorting changes the rows, not the collection. Items that compare equal keep the
order they have there. To choose the first order, or to save the one people
chose, keep it in a state:

```rust
let order = State::new(StateId::new(3), Some(TableSort::descending(1)));
let table = table.sort_order(order.clone());
```

`None` is the order of the collection.

## Selection

`selection` lets people select one row and `multiple_selection` any number, in a
`State<BTreeSet<K>>`. A table with neither has no selection.

| Input | Effect |
| --- | --- |
| Click | Selects the row; below the last row, clears the selection |
| Ctrl or Command and click | Adds the row, or removes it |
| Shift and click | Selects from the last clicked row to this one |
| Up, Down | Selects the previous or next row and scrolls to it. Shift extends |
| Ctrl or Command and A | Selects all rows |
| Escape | Clears a selection of any number of rows |
| Page Up, Page Down, Home, End | Scroll and leave the selection alone |
| Double click, Enter | Calls `on_activate` |

The keys need the focus, which a click on a row or Tab gives to the table. Turn on
`selecting` to have each tap or click add a row or remove it, as fingers have no
other way to select several. See [Selecting several items](LISTS.md#selecting-several-items).

## Large collections

Only the rows near the visible region have views, whatever the number of items.
Every row has the same height, 28 unless set with `row_height`. A change of the
collection copies and sorts it once, so change many items in one `update`.
Scrolling, selecting rows and changing widths do not sort again.

## Assistive technology

The table is reported with its column headers and their order, and each row with
its position, its cells and whether it is selected. Activating a header sorts,
and activating a row selects it.
