//! Uninstalling a plugin: its folder in the plugins folder goes, and nothing else.
//! Only installed plugins can be uninstalled; those that are part of the program can
//! be turned off instead.

use std::path::Path;

/// Removes the installed plugin `id`. The folder is checked first: a direct child of
/// the plugins folder, a real folder and not a link, with a `plugin.toml` of that id.
/// It is renamed out of the way before it is deleted, so a half-deleted plugin is
/// never read as installed.
pub fn uninstall(config: &Path, id: &str) -> Result<(), String> {
    let folder = super::folder(config, id).ok_or_else(|| format!("\"{id}\" is not a plugin id."))?;
    let meta = std::fs::symlink_metadata(&folder).map_err(|_| format!("The plugin \"{id}\" is not installed."))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(format!("{} is not a plugin's folder.", folder.display()));
    }
    let manifest = super::Manifest::read(&folder)?;
    if manifest.id != id {
        return Err(format!(
            "{} holds the plugin \"{}\", not \"{id}\".",
            folder.display(),
            manifest.id
        ));
    }
    let away = super::dir(config).join(format!(".removing-{id}-{}", std::process::id()));
    std::fs::rename(&folder, &away).map_err(|e| format!("{}: {e}", folder.display()))?;
    // `remove_dir_all` removes links themselves, never what they point to.
    std::fs::remove_dir_all(&away).map_err(|e| format!("{}: {e}", away.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::test_dir;

    #[test]
    fn only_the_plugins_folder_goes() {
        let config = test_dir("uninstall");
        let plugins = super::super::dir(&config);
        let shop = plugins.join("shop");
        std::fs::create_dir_all(&shop).unwrap();
        std::fs::write(
            shop.join("plugin.toml"),
            "id = \"shop\"\nname = \"Shop\"\nversion = \"1\"\n",
        )
        .unwrap();
        // A link inside the plugin to a file outside: the file stays.
        let outside = test_dir("uninstall outside");
        std::fs::write(outside.join("keep.txt"), "keep").unwrap();
        std::os::unix::fs::symlink(outside.join("keep.txt"), shop.join("link")).unwrap();
        uninstall(&config, "shop").unwrap();
        assert!(!shop.exists());
        assert!(outside.join("keep.txt").exists());
        assert_eq!(std::fs::read_dir(&plugins).unwrap().count(), 0);
        assert!(uninstall(&config, "shop").unwrap_err().contains("not installed"));
        assert!(
            uninstall(&config, "../uninstall outside")
                .unwrap_err()
                .contains("not a plugin id")
        );
        // A link where a plugin's folder should be is not followed.
        std::os::unix::fs::symlink(&outside, plugins.join("away")).unwrap();
        assert!(uninstall(&config, "away").is_err());
        assert!(outside.join("keep.txt").exists());
    }
}
