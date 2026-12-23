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
| Work at every frame (keep in step with what is open) | `ticks` |
| Keys before the editor gets them, and drawing at the caret | `editor_hooks` |
| Colours written in code: a swatch in the gutter and a picker | `colors` (`ColorFinder`) |
| The picture a place names, shown on hover | `pictures` (`PictureFinder`) |
| Its logo, kind and credits in the Plugins window and About | `Plugin::logo`, `category`, `credits` |

A plugin keeps its own state for each window in `Ide::part::<T>()`. Problems it
finds go in an editor's `problems` under its own name; a problem's `raw` may
carry `daedalusFixes`, code actions with an edit, which Show Fixes lists and
applies with no language server (the Web plugin's `npm.rs` does this for newer
packages).

A generator also says which file shows that it made the project
(`Generator::made`, such as `package.json`): Git starts once that file is there.

## Daedalus AI

`crates/daedalus-ai` is a plugin like any other, kept beside the core so every
edition can choose it. The core never depends on it: a test checks that the
manifests of the core crates and of `editions/plain` name no model crate. To
add it to an edition:

1. Depend on `daedalus-ai` in the edition's `app`.
2. First thing in `main`: `if daedalus_ai::helper::main(&args) { return; }`.
   The edition's own program is the helper that holds the model, started with
   `--daedalus-ai-helper`, so it must answer that before anything else.
3. List `Box::new(daedalus_ai::DaedalusAi)` in the edition's plugins.
4. Ship `crates/daedalus-ai/NOTICE.txt` with the package's licences (see
   `DaedalusWeb/packaging/linux`).
5. Ship llama.cpp's server in the package's `lib/llama` (`llama-server` and the
   libraries beside it, with its MIT licence): `DaedalusWeb/scripts/bundle` fetches
   the pinned release. Without it the IDE looks for `llama-server` on the PATH.

The models (Qwen2.5-Coder-1.5B-Instruct, Qwen2.5-0.5B-Instruct, SmolLM2-360M-Instruct)
are downloaded once, on request, or taken from a file already on the computer, into
the user's data folder, and shared by every Daedalus IDE on the computer.

## Steps

1. Copy `editions/plain` beside the platform, as `Daedalus<Name>/app`. Give it a
   name, a settings folder (`<Name>1.0`), an accent and a tile.
2. Write its plugins as crates in `Daedalus<Name>/plugins/`. See
   `DaedalusWeb/plugins/web` for a full one.
3. List them in `Product::plugins`.
4. `scripts/check` checks every `Daedalus*` folder beside the platform.
