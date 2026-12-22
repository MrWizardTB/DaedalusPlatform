//! Installing a plugin, in two steps: [`stage`] unpacks or copies it into a staging
//! folder and checks it, so the user can see what it adds and the commands it can run
//! before anything is installed; [`Staged::commit`] then puts it in place, or
//! [`Staged::cancel`] throws it away. Nothing of the plugin is run while installing.

use std::path::{Component, Path, PathBuf};

use super::Installed;

/// A plugin unpacked and checked, not installed yet.
#[derive(Debug)]
pub struct Staged {
    pub plugin: Installed,
    /// The version installed now, when this one would take its place.
    pub replaces: Option<String>,
    /// The staging folder; `None` once committed or cancelled.
    staging: Option<PathBuf>,
}

/// What `from` is: a plugin folder, or an archive of one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Folder,
    TarGz,
    Zip,
}

fn kind(from: &Path) -> Result<Kind, String> {
    let name = from.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    if from.is_dir() {
        Ok(Kind::Folder)
    } else if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        Ok(Kind::TarGz)
    } else if name.ends_with(".zip") {
        Ok(Kind::Zip)
    } else {
        Err("Choose a plugin folder, or a .zip or .tar.gz file of one.".into())
    }
}

/// A path of an archive is safe to unpack: relative, without `..`.
fn safe_entry(name: &str) -> bool {
    let p = Path::new(name);
    !name.is_empty()
        && !name.contains('\\')
        && p.components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

/// Runs a system tool (`tar`, `unzip`) and gives its output, or why it failed.
fn output(program: &str, args: &[&std::ffi::OsStr]) -> Result<String, String> {
    crate::process::tool(program, args)
        .map_err(|e| e.replace("is not installed", "is needed to open this file and is not installed"))
}

/// Every entry of the archive must be safe before any is unpacked.
fn check_entries(list: &str) -> Result<(), String> {
    match list
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .find(|l| !safe_entry(l))
    {
        Some(bad) => Err(format!("The archive has a file outside its folder: {bad}")),
        None => Ok(()),
    }
}

/// Copies the folder `from` into `to`, files and folders only.
fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    for entry in std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let t = entry.file_type().map_err(|e| e.to_string())?;
        let (src, dst) = (entry.path(), to.join(entry.file_name()));
        if t.is_symlink() {
            return Err(format!("A plugin cannot have links: {}", src.display()));
        } else if t.is_dir() {
            copy_tree(&src, &dst)?;
        } else {
            std::fs::copy(&src, &dst).map_err(|e| format!("{}: {e}", src.display()))?;
        }
    }
    Ok(())
}

/// No links anywhere under `folder`: what was unpacked stays inside it.
fn no_links(folder: &Path) -> Result<(), String> {
    for entry in std::fs::read_dir(folder).map_err(|e| e.to_string())?.flatten() {
        let t = entry.file_type().map_err(|e| e.to_string())?;
        if t.is_symlink() {
            return Err(format!("A plugin cannot have links: {}", entry.path().display()));
        }
        if t.is_dir() {
            no_links(&entry.path())?;
        }
    }
    Ok(())
}

/// The plugin's own folder in what was unpacked: the top, or its only folder.
fn root(staging: &Path) -> Result<PathBuf, String> {
    if staging.join(super::MANIFEST).is_file() {
        return Ok(staging.to_path_buf());
    }
    let dirs: Vec<PathBuf> = std::fs::read_dir(staging)
        .map_err(|e| e.to_string())?
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .collect();
    match dirs.as_slice() {
        [one] if one.join(super::MANIFEST).is_file() => Ok(one.clone()),
        _ => Err(format!("This is not a plugin: it has no {}.", super::MANIFEST)),
    }
}

/// Unpacks or copies the plugin at `from` and checks it. `built_in` are the ids of the
/// plugins that are part of the program, which an installed one cannot take.
pub fn stage(config: &Path, from: &Path, built_in: &[&str]) -> Result<Staged, String> {
    let how = kind(from)?;
    let plugins = super::dir(config);
    std::fs::create_dir_all(&plugins).map_err(|e| format!("{}: {e}", plugins.display()))?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let staging = plugins.join(format!(".staging-{}-{stamp}", std::process::id()));
    std::fs::create_dir(&staging).map_err(|e| format!("{}: {e}", staging.display()))?;
    // From here on, the staging folder goes away with the `Staged`, or now on a mistake.
    let mut staged = Staged {
        plugin: Installed {
            manifest: super::Manifest {
                id: String::new(),
                name: String::new(),
                version: String::new(),
                description: String::new(),
                author: String::new(),
                actions: Vec::new(),
            },
            folder: PathBuf::new(),
            themes: Vec::new(),
            icon_packs: Vec::new(),
        },
        replaces: None,
        staging: Some(staging.clone()),
    };
    let os = |s: &Path| s.as_os_str().to_owned();
    match how {
        Kind::Folder => copy_tree(from, &staging)?,
        Kind::TarGz => {
            check_entries(&output("tar", &[&os(Path::new("-tzf")), &os(from)])?)?;
            output(
                "tar",
                &[
                    "-xzf".as_ref(),
                    from.as_os_str(),
                    "-C".as_ref(),
                    staging.as_os_str(),
                    "--no-same-owner".as_ref(),
                    "--no-same-permissions".as_ref(),
                ],
            )?;
        }
        Kind::Zip => {
            check_entries(&output("unzip", &["-Z1".as_ref(), from.as_os_str()])?)?;
            output(
                "unzip",
                &["-q".as_ref(), from.as_os_str(), "-d".as_ref(), staging.as_os_str()],
            )?;
        }
    }
    no_links(&staging)?;
    let plugin = Installed::read(&root(&staging)?)?;
    let id = plugin.manifest.id.clone();
    if built_in.contains(&id.as_str()) {
        return Err(format!(
            "\"{id}\" is a plugin that comes with the IDE; this one cannot take its place."
        ));
    }
    staged.replaces = super::folder(config, &id)
        .and_then(|f| Installed::read(&f).ok())
        .map(|i| i.manifest.version);
    staged.plugin = plugin;
    Ok(staged)
}

impl Staged {
    /// Puts the plugin in place, in `<config>/plugins/<id>`. A version installed before
    /// is kept until the new one is in place, and put back if it cannot be.
    pub fn commit(mut self, config: &Path) -> Result<Installed, String> {
        let staging = self.staging.take().ok_or("It was already installed.")?;
        let result = self.put_in_place(config, &staging);
        let _ = std::fs::remove_dir_all(&staging);
        result
    }

    fn put_in_place(&self, config: &Path, staging: &Path) -> Result<Installed, String> {
        let id = &self.plugin.manifest.id;
        let target = super::folder(config, id).ok_or("The plugin's id is not valid.")?;
        let old = super::dir(config).join(format!(".old-{id}-{}", std::process::id()));
        let had = target.exists();
        if had {
            std::fs::rename(&target, &old).map_err(|e| format!("{}: {e}", target.display()))?;
        }
        if let Err(e) = std::fs::rename(&self.plugin.folder, &target) {
            if had {
                let _ = std::fs::rename(&old, &target);
            }
            return Err(format!("{}: {e}", target.display()));
        }
        if had {
            let _ = std::fs::remove_dir_all(&old);
        }
        // The staging folder may have held the plugin's folder itself.
        let _ = staging;
        Installed::read(&target)
    }

    /// Throws the unpacked plugin away; nothing was installed.
    pub fn cancel(mut self) {
        if let Some(s) = self.staging.take() {
            let _ = std::fs::remove_dir_all(s);
        }
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        if let Some(s) = self.staging.take() {
            let _ = std::fs::remove_dir_all(s);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::test_dir;

    fn plugin(at: &Path, id: &str, version: &str) {
        std::fs::create_dir_all(at.join("themes")).unwrap();
        std::fs::write(
            at.join("plugin.toml"),
            format!("id = \"{id}\"\nname = \"Shop\"\nversion = \"{version}\"\n[[actions]]\nname = \"Lint\"\ncommand = \"npx eslint .\"\n"),
        )
        .unwrap();
        std::fs::write(at.join("themes/harbour.toml"), "name = \"Harbour\"").unwrap();
    }

    #[test]
    fn a_folder_is_staged_then_installed_and_a_new_version_replaces_it() {
        let config = test_dir("install folder");
        let src = test_dir("install folder src");
        plugin(&src, "shop-tools", "1.0.0");
        let staged = stage(&config, &src, &["web"]).unwrap();
        assert_eq!(
            (staged.plugin.manifest.actions.len(), staged.replaces.as_deref()),
            (1, None)
        );
        assert!(
            super::super::installed(&config).is_empty(),
            "nothing is installed before commit"
        );
        let done = staged.commit(&config).unwrap();
        assert_eq!(done.folder, super::super::dir(&config).join("shop-tools"));
        assert_eq!(done.themes.len(), 1);
        plugin(&src, "shop-tools", "2.0.0");
        let again = stage(&config, &src, &[]).unwrap();
        assert_eq!(again.replaces.as_deref(), Some("1.0.0"));
        assert_eq!(again.commit(&config).unwrap().manifest.version, "2.0.0");
        let left: Vec<String> = std::fs::read_dir(super::super::dir(&config))
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(left, ["shop-tools"], "no staging or old folders are left");
    }

    #[test]
    fn cancelling_or_a_bad_plugin_leaves_nothing() {
        let config = test_dir("install cancel");
        let src = test_dir("install cancel src");
        plugin(&src, "web", "1");
        assert!(
            stage(&config, &src, &["web"])
                .unwrap_err()
                .contains("comes with the IDE")
        );
        plugin(&src, "shop", "1");
        stage(&config, &src, &[]).unwrap().cancel();
        let empty = test_dir("install cancel empty");
        assert!(stage(&config, &empty, &[]).unwrap_err().contains("plugin.toml"));
        assert_eq!(std::fs::read_dir(super::super::dir(&config)).unwrap().count(), 0);
    }

    #[test]
    fn archives_are_unpacked_and_unsafe_ones_refused() {
        let config = test_dir("install archive");
        let src = test_dir("install archive src");
        plugin(&src.join("shop-tools"), "shop-tools", "1");
        let archive = src.join("shop-tools.tar.gz");
        output(
            "tar",
            &[
                "-czf".as_ref(),
                archive.as_os_str(),
                "-C".as_ref(),
                src.as_os_str(),
                "shop-tools".as_ref(),
            ],
        )
        .unwrap();
        let staged = stage(&config, &archive, &[]).unwrap();
        assert_eq!(
            staged.plugin.manifest.id, "shop-tools",
            "the plugin may be in a folder of the archive"
        );
        staged.cancel();
        for (bad, ok) in [
            ("../x", false),
            ("/etc/x", false),
            ("a/../../x", false),
            ("a/b.toml", true),
            ("./a", true),
        ] {
            assert_eq!(safe_entry(bad), ok, "{bad}");
        }
        assert!(check_entries("a/plugin.toml\n../evil\n").is_err());
        assert!(kind(&src.join("x.rar")).is_err());
    }

    #[test]
    fn links_are_refused() {
        let config = test_dir("install link");
        let src = test_dir("install link src");
        plugin(&src, "shop", "1");
        std::os::unix::fs::symlink("/etc/passwd", src.join("themes/sneaky.toml")).unwrap();
        assert!(stage(&config, &src, &[]).unwrap_err().contains("links"));
    }
}
