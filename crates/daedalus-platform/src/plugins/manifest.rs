//! `plugin.toml`: who the plugin is and what it adds.
//!
//! ```toml
//! id = "shop-tools"
//! name = "Shop Tools"
//! version = "1.0.0"
//! description = "Commands for the shop project."
//! author = "Ada"
//!
//! [[actions]]
//! name = "Lint"
//! command = "npx eslint ."
//! ```
//!
//! Themes are the `.toml` files of its `themes` folder, and icon packs the folders of
//! SVGs in its `icons` folder.

use std::path::Path;

use serde::Deserialize;

/// A command the plugin adds: found by its name in Find Action and the Plugins window,
/// and run in the Terminal, in the project's folder.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ActionDef {
    pub name: String,
    pub command: String,
    /// One sentence shown with it.
    #[serde(default)]
    pub description: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub actions: Vec<ActionDef>,
}

/// Ids are lowercase letters, digits and dashes, so an id is always one folder name.
pub fn valid_id(id: &str) -> Result<(), String> {
    let ok = !id.is_empty()
        && id.len() <= 64
        && !id.starts_with('-')
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if ok {
        Ok(())
    } else {
        Err(format!(
            "\"{id}\" is not a plugin id: use lowercase letters, digits and dashes, such as \"shop-tools\"."
        ))
    }
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Self, String> {
        let m: Self = toml::from_str(text).map_err(|e| format!("{}: {}", super::MANIFEST, e.message()))?;
        valid_id(&m.id)?;
        if m.name.trim().is_empty() {
            return Err(format!("{} has no name.", super::MANIFEST));
        }
        if m.version.trim().is_empty() {
            return Err(format!("{} has no version.", super::MANIFEST));
        }
        for a in &m.actions {
            if a.name.trim().is_empty() || a.command.trim().is_empty() {
                return Err(format!(
                    "Every action of {} needs a name and a command.",
                    super::MANIFEST
                ));
            }
        }
        Ok(m)
    }

    /// The description of the plugin in `folder`.
    pub fn read(folder: &Path) -> Result<Self, String> {
        let file = folder.join(super::MANIFEST);
        let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        Self::parse(&text)
    }

    /// The id of action `n` of this plugin, unique among every plugin's actions.
    pub fn action_id(&self, n: usize) -> String {
        format!("plugin:{}:{n}", self.id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_manifest_is_read_and_checked() {
        let m = Manifest::parse(
            "id = \"shop-tools\"\nname = \"Shop Tools\"\nversion = \"1.0.0\"\n\n[[actions]]\nname = \"Lint\"\ncommand = \"npx eslint .\"\n",
        )
        .unwrap();
        assert_eq!((m.id.as_str(), m.actions.len()), ("shop-tools", 1));
        assert_eq!(m.action_id(0), "plugin:shop-tools:0");
        for bad in ["../x", "Shop", "", "-x", "a/b", "a b"] {
            assert!(valid_id(bad).is_err(), "{bad:?}");
        }
        assert!(
            Manifest::parse("id = \"x\"\nname = \"X\"")
                .unwrap_err()
                .contains("version")
        );
        assert!(
            Manifest::parse("id = \"x\"\nname = \"X\"\nversion = \"1\"\nrun = \"rm\"").is_err(),
            "unknown keys are mistakes"
        );
        assert!(
            Manifest::parse("id = \"x\"\nname = \"X\"\nversion = \"1\"\n[[actions]]\nname = \"A\"\ncommand = \"\"")
                .is_err()
        );
    }
}
