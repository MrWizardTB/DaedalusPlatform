//! An installed plugin, made from its `plugin.toml`: a [`Plugin`] like those that are
//! part of the program, so it is loaded, turned off and shown the same way. Its
//! commands run in the Terminal; its themes and icon packs join the built-in ones.
//! Its texts are kept for the whole run, as the program's own plugins' are.

use std::path::{Path, PathBuf};

use daedalus_platform::ext::{IconPack, Launch};
use daedalus_platform::plugins::Installed;

use crate::ext::{Action, Extensions, Plugin};
use crate::ide::Ide;

fn keep(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

pub struct InstalledPlugin {
    plugin: Installed,
    id: &'static str,
    name: &'static str,
    description: &'static str,
}

impl InstalledPlugin {
    pub fn new(plugin: Installed) -> Self {
        let m = &plugin.manifest;
        let description = if m.description.is_empty() {
            "A plugin installed from disk.".to_string()
        } else {
            m.description.clone()
        };
        Self {
            id: keep(m.id.clone()),
            name: keep(m.name.clone()),
            description: keep(description),
            plugin,
        }
    }

    /// The id a theme of this plugin is chosen by.
    pub fn theme_id(plugin: &str, file: &Path) -> String {
        format!("{plugin}/{}", file.file_stem().unwrap_or_default().to_string_lossy())
    }
}

/// Runs `command` in the Terminal, in the project's folder (or the home folder).
fn run_command(ide: &mut Ide, title: &str, command: &str) {
    // In Safe Mode nothing starts in the project, a plugin's command neither.
    if ide.project.is_some() && !ide.trusted {
        ide.dialogs.push(Box::new(crate::dialogs::Trust));
        return;
    }
    let dir: PathBuf = ide.project.as_ref().map_or_else(
        || std::env::var_os("HOME").map_or_else(std::env::temp_dir, PathBuf::from),
        |p| p.root.clone(),
    );
    let launch = Launch {
        program: "sh".into(),
        args: vec!["-c".into(), command.into()],
        ..Launch::default()
    };
    crate::run::generate(ide, title, &launch, &dir, false);
}

impl Plugin for InstalledPlugin {
    fn id(&self) -> &'static str {
        self.id
    }
    fn name(&self) -> &'static str {
        self.name
    }
    fn description(&self) -> &'static str {
        self.description
    }
    fn version(&self) -> Option<&str> {
        Some(&self.plugin.manifest.version)
    }
    fn author(&self) -> &str {
        &self.plugin.manifest.author
    }
    fn folder(&self) -> Option<&Path> {
        Some(&self.plugin.folder)
    }

    fn register(&self, to: &mut Extensions) {
        let m = &self.plugin.manifest;
        // Its commands are in Tools › its name, in Find Action and in the Plugins window.
        let menu = keep(format!("Tools/{}", m.name));
        for (n, a) in m.actions.iter().enumerate() {
            let (title, command) = (a.name.clone(), a.command.clone());
            let name = format!("{}: {}", m.name, a.name);
            to.actions.push(
                Action::new(&m.action_id(n), &name, menu, "", move |ide| {
                    run_command(ide, &title, &command)
                })
                .icon("terminal"),
            );
        }
        for file in &self.plugin.themes {
            if let Ok(text) = std::fs::read_to_string(file) {
                to.core
                    .themes
                    .push((keep(InstalledPlugin::theme_id(self.id, file)), keep(text)));
            }
        }
        for (pack, folder) in &self.plugin.icon_packs {
            let mut icons: Vec<(&'static str, &'static [u8])> = std::fs::read_dir(folder)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e == "svg"))
                .filter_map(|p| {
                    let stem = p.file_stem()?.to_string_lossy().into_owned();
                    let bytes = std::fs::read(&p).ok()?;
                    Some((keep(stem), &*Box::leak(bytes.into_boxed_slice())))
                })
                .collect();
            icons.sort_by_key(|(n, _)| *n);
            to.core.icon_packs.push(IconPack {
                id: keep(format!("{}/{pack}", self.id)),
                name: keep(pack.clone()),
                icons: Box::leak(icons.into_boxed_slice()),
            });
        }
    }
}
