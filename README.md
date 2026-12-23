# Daedalus Platform

What every Daedalus IDE is built on: a window, an editor, projects, Git, search,
runs, a debugger, a terminal and language servers. It knows no language. A
plugin brings a language with everything around it, and a product is the
platform plus a few plugins.

| Crate | What it is |
|---|---|
| `daedalus-text` | Text, carets, undo, editing commands, search. No files, no window. |
| `daedalus-platform` | Files, settings, syntax trees, language servers, Git, programs, terminal. No window. |
| `daedalus-ui` | The window: editor, tool windows, dialogs, themes, shortcuts. |

`crates/daedalus-ui/tests/architecture.rs` keeps these borders.

- Make a product or a plugin: [docs/plugins.md](docs/plugins.md)
- First product: `../DaedalusWeb`

## Work on it

    scripts/check           # format, lint, tests
    scripts/look PROGRAM OUT FOLDER ACTION…   # pictures from a hidden display

`scripts/cargo-safe` is cargo with a limit on memory. All products share the
build folder `../.build`.

Open source, under the [MIT licence](LICENSE). The first product on it is
[Daedalus Web](https://github.com/MrWizardTB/DaedalusWeb-IDE).
