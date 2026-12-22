# Making a new edition

An edition (Daedalus Web, and the ones to come) is a small program that names
itself and chooses its plugins. The platform (`daedalus-text`,
`daedalus-platform`, `daedalus-ui`) knows no edition and no language. Every
language, framework, runtime and file icon comes from a plugin.

## The rules that keep it so

`crates/daedalus-ui/tests/architecture.rs` fails the build when the core code:

- names a language or its tools (`javascript`, `npm`, `vite`, `cargo`, …),
  or files such as `package.json`;
- names an edition (`daedalus_plugin_…`, `Daedalus Web`);
- brings a language's icon in `assets/`.

The rules read only code, not comments. They also check that lower crates do
not use higher ones, and that programs start only through `process.rs`.

`editions/plain` is the platform with no plugins at all. `scripts/check`
builds it and starts it on a screen of its own. If the core ever comes to need
an edition, the check fails.

## Where an edition plugs in

The core's extension points are in `daedalus-ui/src/ext.rs` (`Plugin`,
`Extensions`) and `daedalus-platform/src/ext.rs` (`Registry`). A plugin fills
them in `register`:

| What | Field |
| --- | --- |
| Languages, file types, language servers, formatters | `core.languages`, `core.file_types`, `core.servers`, `core.formatters` |
| Run configurations | `core.run_types` |
| New Project templates and generators | `core.templates`, `core.generators`, `core.package_managers` |
| Folders never written by hand | `core.generated_dirs` |
| Runtimes the edition brings (put after the user's PATH) | `core.bundled_path` |
| Themes and icon packs | `core.themes`, `core.icon_packs` |
| Tool windows, actions, settings pages | `windows`, `actions`, `settings` |
| Completions and previews of its own | `completers`, `previews` |

A generator also says which file shows that it made the project
(`Generator::made`, such as `package.json`): Git starts once that file is there.

## Steps

1. Copy `editions/plain` beside the platform, as `Daedalus<Name>/app`. Give it a
   name, a settings folder (`<Name>1.0`), an accent and a tile.
2. Write its plugins as crates in `Daedalus<Name>/plugins/`. See
   `DaedalusWeb/plugins/web` for a full one.
3. List them in `Product::plugins`.
4. `scripts/check` checks every `Daedalus*` folder beside the platform.
