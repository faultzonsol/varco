# Varco UI

The look of the Varco applications: two palettes, a few sizes, the shared controls, the title bar, icons and fonts.
It knows nothing of the browser, the desktop session or the system.

`cargo run -p varco-ui --example gallery` shows every control. `VARCO_APPEARANCE=light` or `dark` chooses the palette
for one program, any of them, without changing the desktop's.

## How a window is made

- **Content first.** The title bar and the column of places are in `bar`, a shade darker than the content on `page`.
  Lists and groups of settings go on `card`. A thin `line` parts them. Shadows are for what floats: `panel`.
- **One accent.** It marks what is chosen and the one `button` a window is there for. Everything else is grey. Red is for
  what can't be undone and for what failed.
- **Few sizes**, in [`theme::size`](src/theme.rs): text at 13.5, notes at 12, a title at 15, a page's name at 21.
  Controls are 32 high, rows 36, the side column 200 wide. Space comes in steps of 4.
- **Every action has a place on the screen and a key.** The shared controls are stops of the Tab key, are pressed with
  Enter or Space and show a ring when the keyboard is in use. `reachable` does the same for an element of your own, `reachable_on` for one filled with a strong colour. A tool with
  only an icon has a tooltip with its name.
- **What can't be used is not there**, or says why. An empty list uses `empty`: what would be here and how it gets here.
- **Messages stay in the window they are about**: `banner`, with a button when there is something to do.

## Controls

| Function | Use it for |
| --- | --- |
| `button`, `danger` | An action with a name. One main button in a window. |
| `tool`, `tool_on`, `small` | An action with an icon. `tool_on` stays lit while what it opens is open. |
| `opener` | An icon that opens a menu. |
| `segmented` | One of two to four choices, all in sight. |
| `switch` | On or off, applied at once. |
| `slider` | A quantity from 0 to 1. |
| `field` | One line of text, with an icon when it searches. |
| `side`, `side_row` | Places or pages at the left of a window. |
| `card`, `setting`, `heading` | Settings, in groups with a name. |
| `panel`, `menu_row`, `rule` | Menus and what floats over a window. |
| `banner`, `empty`, `count`, `key`, `spinner` | Messages, empty lists, unread counters, keys, waiting. |

`Palette::system` follows the desktop's light or dark setting. Call `theme::apply` before drawing, so that
text fields, menus and tooltips of the toolkit take the same colours.

## Icons

`icon` draws a line icon in one colour, `app_icon` the coloured icon of a Varco application, from
[`assets/apps`](assets/apps): a glyph in white on a rounded square of its own colour.

The line icons are [Lucide](https://lucide.dev)'s, with a stroke of 1.75, under [their license](assets/icons/LICENSE.txt). Add one as
`assets/icons/<name>.svg` and its name to the list in [`assets.rs`](src/assets.rs).
