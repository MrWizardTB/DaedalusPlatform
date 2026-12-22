//! The plugins of the plugins folder, and what each one brings.

use std::path::{Path, PathBuf};

use super::Manifest;
use crate::themes;

#[derive(Clone, Debug)]
pub struct Installed {
    pub manifest: Manifest,
    pub folder: PathBuf,
    /// Its theme files.
    pub themes: Vec<PathBuf>,
    /// Its icon packs: name and folder of SVGs.
    pub icon_packs: Vec<(String, PathBuf)>,
}

impl Installed {
    /// The plugin in `folder`, if its description can be read.
    pub fn read(folder: &Path) -> Result<Self, String> {
        let manifest = Manifest::read(folder)?;
        let mut theme_files: Vec<PathBuf> = std::fs::read_dir(folder.join("themes"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "toml"))
            .collect();
        theme_files.sort();
        Ok(Self {
            manifest,
            folder: folder.to_path_buf(),
            themes: theme_files,
            icon_packs: themes::folders(&folder.join("icons")),
        })
    }
}

/// Every plugin of the folder, in the order of their names. A folder that is not a
/// plugin is told about with why, so the user can mend or remove it. The folders
/// `install` and `uninstall` work in (their names begin with a dot) are left out.
pub fn installed(config: &Path) -> Vec<Result<Installed, (PathBuf, String)>> {
    let mut folders: Vec<PathBuf> = std::fs::read_dir(super::dir(config))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .collect();
    folders.sort();
    folders
        .into_iter()
        .map(|f| {
            let read = Installed::read(&f).map_err(|why| (f.clone(), why))?;
            // The folder's name is the plugin's id: install keeps them so.
            let name = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if name == read.manifest.id {
                Ok(read)
            } else {
                Err((
                    f,
                    format!(
                        "The folder is named \"{name}\" but the plugin is \"{}\".",
                        read.manifest.id
                    ),
                ))
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::test_dir;

    #[test]
    fn the_folder_lists_its_plugins_and_says_what_is_wrong() {
        let config = test_dir("installed plugins");
        let good = super::super::dir(&config).join("shop-tools");
        std::fs::create_dir_all(good.join("themes")).unwrap();
        std::fs::create_dir_all(good.join("icons/sea")).unwrap();
        std::fs::write(
            good.join("plugin.toml"),
            "id = \"shop-tools\"\nname = \"Shop\"\nversion = \"1\"\n",
        )
        .unwrap();
        std::fs::write(good.join("themes/harbour.toml"), "").unwrap();
        let bad = super::super::dir(&config).join("odd");
        std::fs::create_dir_all(&bad).unwrap();
        std::fs::create_dir_all(super::super::dir(&config).join(".staging-1")).unwrap();
        let all = installed(&config);
        assert_eq!(all.len(), 2, "the staging folder is not a plugin");
        let shop = all.iter().find_map(|r| r.as_ref().ok()).unwrap();
        assert_eq!((shop.themes.len(), shop.icon_packs.len()), (1, 1));
        assert!(all.iter().any(|r| r.as_ref().is_err_and(|(f, _)| f == &bad)));
    }
}
