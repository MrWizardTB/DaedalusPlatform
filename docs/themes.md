# Themes, colour schemes and icon packs

Everything here is chosen in **Settings › Appearance** and **Settings › Editor ›
Color Scheme**. Nothing needs a restart.

## Built-in themes

| Id | Name |
|---|---|
| `dark` | Dark |
| `light` | Light |
| `light-dark-toolbar` | Light with Dark Toolbar |
| `high-contrast` | High Contrast (text stands out 7 to 1 or more) |

`theme = "system"` in `settings.toml` follows the system: Dark or Light.

## A theme file

A theme is one `.toml` file in the **themes folder**: `themes/` in the IDE's
settings folder (`~/.config/Daedalus/Web1.0/themes` for Daedalus Web on Linux).
*Open the themes folder* on the Appearance page opens it, and *Save these colours
as a theme file* writes the colours in use there, every one written out, as a
start. After changing a file, use *Read the themes again*.

```toml
name = "Night Blue"      # shown under its picture
base = "dark"            # "dark" or "light": every colour not given comes from it
accent = "#5b7bff"       # optional: what is selected, links, the focus ring
icons = "my-pack"        # optional: an icon pack that comes with the theme
terminal = ["#000000", "#cd3131", "…16 colours, black to bright white"]

# Tables come after the plain keys: in TOML a key under [code] belongs to [code].
[colors]                 # the interface, by name (all optional)
panel = "#1d2230"
editor = "#161a24"

[code]                   # code, by kind (all optional)
keyword = "#c792ea"
string = "#c3e88d"

[toolbar]                # optional: the toolbar in other colours
base = "dark"
[toolbar.colors]
panel = "#101010"
```

Colours are `#rgb`, `#rrggbb` or `#rrggbbaa`. A colour that cannot be read, or a
name that does not exist, is told once in a notification; the rest of the theme is
used, and what is wrong comes from the base. A file that cannot be read at all is
shown with a warning sign on the Appearance page, and cannot be chosen.

The accent the user picks on the Appearance page comes first, then the theme's,
then the product's own colour. The colours made from the accent (`accent`,
`focus`, `link`, `on_accent`, `selected`, `text_selection`) are made readable on
the theme's grounds, unless the file gives them.

### Colours of the interface

`panel` (toolbar, stripes, tool windows, status bar), `editor`, `line` (between
areas), `popup` and `edge` (menus and dialogs), `text`, `dim`, `faint`, `accent`,
`focus`, `link`, `on_accent` (text on the accent), `selected`, `selected_idle`
(selected in a list without the focus), `hover`, `pressed`, `field`, `field_edge`,
`caret_line`, `text_selection`, `same_word`, `found`, `hint_ground`, `guide`
(indentation lines), `line_number`, `green`, `red`, `yellow`, `blue`,
`added_ground`, `removed_ground`, `changed_ground`, `scroll`.

### Kinds of code

`text`, `keyword`, `string`, `escape`, `number`, `comment`, `function`, `type`,
`constant`, `property`, `variable`, `parameter`, `tag`, `attribute`, `operator`,
`punctuation`, `heading`, `link`, `strong`, `emphasis`.

## Fonts

**Settings › Editor › Font** picks the editor's font from the fonts installed on
the computer and those in the **fonts folder** (`fonts/` in the IDE's settings
folder; *Open the fonts folder* opens it). Font files there (`.ttf`, `.otf`,
`.ttc`) are used without installing them. The list shows code fonts only (every
letter as wide as the next) unless that box is cleared. *Ligatures* draws signs
such as `=>` and `!=` as one, in fonts that have them; it is off by default.

**Settings › Appearance › Font of menus and windows** picks the interface's font
and its size (13 is normal). Medium, semibold and light text take the family's
nearest weights.

A font is checked before it is used. A font that is not on the computer, or a
file that cannot be read, is told once in a notification, and the bundled font
(JetBrains Mono for code, Inter for the interface) is used instead. The bundled
fonts stay behind every chosen one, for the signs it lacks.

## Colour schemes

**Settings › Editor › Color Scheme** gives the editor the colours of another theme
(a light window with dark code, for instance), and changes single kinds of code.
Changed kinds are kept in `settings.toml` as `[code_colors]` and come on top of
whatever scheme is chosen; *As the theme* takes a change back.

## Themes from a plugin

A plugin adds a theme with the text of a theme file:

```rust
registry.themes.push(("my-plugin.night", include_str!("night.toml")));
```

## Icon packs

An icon pack is a folder of SVG files in the **icons folder** (`icons/` in the
IDE's settings folder; *Open the icons folder* on the Appearance page opens it).
Each file takes the place of the built-in icon with the same name, and any icon
the pack does not have stays as it is:

```
icons/
  Round/
    folder.svg          the folder in the project tree and on the stripe
    search.svg
    typescript.svg      a file icon, by the key its plugin gives it
    typescript_dark.svg for dark themes; without it the plain one is used
```

An SVG that uses `currentColor` is drawn in the colour of where it stands (dim in
the tree, the accent when selected), as the built-in interface icons are; one with
its own colours keeps them. An SVG that cannot be drawn is left out, told once,
and the built-in icon is used. After changing files, use *Read the icons again*.

The names are the files of `assets/icons/ui` and `assets/icons/pair` of the
platform, and the keys of the plugins' file icons (`typescript`, `react`, `json`,
`lock`, `test`, `image`, …).

A theme file may name a pack (`icons = "Round"`); it is used while the theme is,
unless a pack is chosen on the Appearance page. A plugin adds a pack with:

```rust
registry.icon_packs.push(IconPack { id: "my-plugin.round", name: "Round", icons: &[("folder", FOLDER_SVG)] });
```
