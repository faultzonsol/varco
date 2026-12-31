# Varco UI

The look of the Varco applications: two palettes, a few sizes, the shared controls, the bar and the edge of a window,
icons and fonts. It knows nothing of the browser or the system; of the desktop session only how to ask for a place.

`cargo run -p varco-ui --example gallery` shows every control. `VARCO_APPEARANCE=light` or `dark` chooses the palette
for one program, any of them, without changing the desktop's.

## How a window is made

- **One bar, 44 high.** `titlebar::bar`: what goes back and forward, the title or the path, the search, one or two
  actions, `…`, the window's buttons. No name of the application, no icon of it, no second row of tools. What does not
  fit is in `…`, with its key beside it.
- **Places in a column as high as the window**, `side`, at the left of the bar. The content lies on plain `page` up to
  the edges. No boxes around things: space and alignment part them, and a thin `line` where that is not enough. The bar
  gets a line under it only once the content is scrolled.
- **Stone greys, ink for actions, one blue.** The chosen row is `selected` with its text unchanged. The one main button
  of a window or a dialog is `fill`. `accent` is for the focus, the caret, links, what is unread, switches and sliders,
  never for a button or a row. `danger` is for words, not for filled buttons.
- **Few sizes**, in [`theme::size`](src/theme.rs): text at 13, notes at 12, the title of a dialog at 15, of a page at 20;
  regular, medium for names and buttons, semibold for titles. Buttons and menu lines are 30 high, fields and rows 32.
  Corners of 6, of 10 for windows and what floats. Space comes in steps of 4.
- **Every action has a place on the screen and a key.** The shared controls are stops of the Tab key, are pressed with
  Enter or Space and show a ring when the keyboard is in use. `reachable` does the same for an element of your own,
  `reachable_on` for a filled one. An icon has a tooltip with its name and, after two spaces, its key: `Find  Ctrl+F`.
- **What can't be used is not there**, or says why. An empty list uses `empty`: what would be here and how it gets here.
- **What is wrong with what you see is a `banner`** in the window it is about. **What was just done is the message at the
  `foot`**, with `Undo`, for six seconds. **A question is a `dialog`**, only before what can't be undone.

The root of a window is `relative` and ends with `titlebar::frame`, which draws the outline, the edges to pull and the
menu that is open:

```rust
div().relative().size_full().flex().bg(p.page).text_color(p.text)
    .child(side(&p).children(places))
    .child(div().flex_1().min_w_0().flex().flex_col()
        .child(titlebar::bar("bar", window, cx)
            .child(titlebar::title(name, window, &p)).child(div().flex_1())
            .child(menu::opens(opener("more", "ellipsis", "More", menu::opened("more", window, cx), &p), rows))
            .children(titlebar::captions(window, &p, close)))
        .child(content))
    .children(titlebar::frame(window, cx, &p))
```

`titlebar::sized` gives the `window_bounds`: as large as the window was left the last time, halves and full displays aside.
`titlebar::search` stands in place of the title while one searches, with what it found (“3 of 12”) at the end of the field.
`titlebar::closing` is for a window that only asks something: it has no other button than the way out.

With two panes there is a bar over each, and the buttons of the window are in the last. `titlebar::titled` is the whole
bar when there is only a title.

## Controls

| Function | Use it for |
| --- | --- |
| `button`, `plain`, `danger` | An action with a name. One main button in a window. |
| `tool`, `tool_on`, `small` | An action with an icon. `tool_on` stays lit while what it opens is open. |
| `opener` with `menu::opens` | An icon that opens a menu. |
| `menu::show` | The menu of a right click. |
| `menu::Row::with` | A line of a menu with buttons of its own, such as the zoom. |
| `tabs` | One of two to four, as plain words in a bar. |
| `choice` | One of several: the value, which opens a menu. |
| `switch`, `checkbox` | On or off, at once or for later. |
| `slider` | A quantity from 0 to 1. |
| `field` | One line of text, with an icon when it searches. |
| `side`, `side_row`, `side_over` | Places or pages at the left of a window, over the content when it is narrower than `size::FOLD`. |
| `row` | A line of a list. |
| `group`, `setting`, `heading` | Settings, in groups with a name. |
| `panel`, `menu_row`, `rule` | What else floats over a window. |
| `banner`, `foot`, `dialog`, `empty` | Notices, what was done, questions, empty lists. `foot_held` and `foot_clock` keep the message while the pointer is on it. |
| `count`, `key`, `spinner` | Unread, keys, waiting. |

`Palette::system` follows the desktop's light or dark setting. Call `theme::apply` before drawing, so that
text fields, menus and tooltips of the toolkit take the same colours.

A menu leaves the focus where it is. A window that reads the keys with `capture_key_down` hears them too, Escape and Enter
included: there, begin with `if menu::is_open(window, cx) { return }`.

## The frame

GPUI clips what is in a window only to rectangles, so a window can't round its own corners. In the Varco session the
windows leave the frame to the compositor (`titlebar::decorations`): it rounds the corners by 10 and gives the shadow,
and `titlebar::frame` draws the outline over them. On another desktop the toolkit draws a square frame.

## Icons and fonts

`icon` draws a line icon in one colour, `app_icon` the icon of a Varco application, from [`assets/apps`](assets/apps):
a glyph in white, its second part fainter, on a graphite tile; the browser's tile is blue. The shape tells them apart,
the same in light and dark.

The line icons are [Lucide](https://lucide.dev)'s, with a stroke of 1.5, under [their license](assets/icons/LICENSE.txt).
Add one as `assets/icons/<name>.svg` and its name to the list in [`assets.rs`](src/assets.rs).

The text is in Inter, code and the terminal in JetBrains Mono (`assets::MONO`), both under the SIL Open Font License.
