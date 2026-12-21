# Products and plugins

## A product

A product is one `main.rs`. The whole of Daedalus Web:

```rust
daedalus_ui::launch(Product {
    name: "Daedalus Web",
    folder: "Web1.0",          // its own settings folder
    version: env!("CARGO_PKG_VERSION"),
    about: "For web pages and web apps.",
    accent: Color32::from_rgb(0x5b, 0x7b, 0xff),
    tile: include_bytes!("../../brand/web.svg"),
    tile_small: include_bytes!("../../brand/web-small.svg"),
    plugins: vec![Box::new(daedalus_plugin_web::Web), Box::new(daedalus_plugin_database::Database)],
})
```

A new IDE is a new folder beside `DaedalusWeb` with its own plugin. Never copy the
platform, and never add a language to it.

## A plugin

A plugin has a `register(&self, x: &mut Extensions)`, which fills lists. The user
can switch it off in Settings | Plugins.

| List | What goes in |
|---|---|
| `x.core.languages` | `Language`: grammar, colours, structure, folding, comments, pairs, closing tags, abbreviations |
| `x.core.file_types` | Icons for files that are not a language |
| `x.core.servers` | `ServerSpec`: how to start a language server, its settings, and for which projects. Several may help in one file; the first with an answer wins, and completions are joined |
| `x.core.formatters` | `Formatter`: formats a text where no server does, or where the project wants it |
| `x.core.run_types` | `RunType`: finds what can be run, starts it, and may debug it |
| `x.core.templates` | Starters for New Project |
| `x.core.generated_dirs` | Folders that search and the file watcher leave out |
| `x.windows` | `ToolWindow` at the left, right or bottom |
| `x.actions` | `Action`: a name, a place in the menu, a shortcut |
| `x.completers` | Completions a plugin knows by itself, such as tables |
| `x.previews` | Shows a file in the Preview window |
| `x.corners` | Buttons over the editor at the top right |
| `x.settings` | A page in Settings |

A debugger implements `Debugger::run`: breakpoints and commands come in, events go
out. `DaedalusWeb/plugins/web/src/inspector.rs` is a complete one.

## Rules

- A small format without a grammar gives `Language::lexer`, which colours line by line.
- Nothing of an opened project is run, or read by tools, before the user trusts it
  (`ide.trusted`).
- Programs are found with `env.bundled` and `env.find`, never inside the project.
- Work that takes time goes through `ide.jobs`, so the window never waits.
