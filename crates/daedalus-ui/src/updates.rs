//! Check for Updates: whether the product's GitHub page has a newer release. Once a
//! day by itself (Settings › Appearance & Behavior › System), or from Help. The only
//! thing sent is the request for the release page; nothing is downloaded or installed.

use std::path::PathBuf;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::ide::{Ide, Tone};

/// A day between checks made by themselves.
const DAY: u64 = 24 * 60 * 60;

/// The newest release, as GitHub tells it.
#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub version: String,
    pub page: String,
}

/// Called each frame: checks once a day, the first time the window is up.
pub fn tick(ide: &mut Ide) {
    if ide.updates_asked || ide.releases.is_empty() || !ide.settings.check_updates {
        return;
    }
    ide.updates_asked = true;
    if now().saturating_sub(ide.settings.updates_checked) < DAY {
        return;
    }
    check(ide, false);
}

/// Help › Check for Updates: says the result whatever it is.
pub fn check_now(ide: &mut Ide) {
    if ide.releases.is_empty() {
        ide.note(
            Tone::Info,
            "No release page",
            &format!("{} is not published, so it has no updates to look for.", ide.name),
        );
        return;
    }
    check(ide, true);
}

fn check(ide: &mut Ide, asked: bool) {
    let url = format!("https://api.github.com/repos/{}/releases/latest", ide.releases);
    let (curl, wget) = (ide.env.find("curl"), ide.env.find("wget"));
    ide.jobs.run(
        move || fetch(&url, curl, wget).and_then(|text| latest(&text)),
        move |ide: &mut Ide, found: Result<Release, String>| {
            // Only an answer counts as a check: a start without the network tries again
            // the next time.
            if found.is_ok() {
                ide.settings.updates_checked = now();
                ide.save_settings();
            }
            match found {
                Ok(r) if newer(&r.version, ide.version) => told(ide, r),
                Ok(_) if asked => ide.note(
                    Tone::Info,
                    "You have the newest version",
                    &format!("{} {} is the latest release.", ide.name, ide.version),
                ),
                Err(e) if asked => ide.note(Tone::Warning, "Could not check for updates", &e),
                _ => {}
            }
        },
    );
}

fn told(ide: &mut Ide, r: Release) {
    let page = r.page.clone();
    let title = format!("{} {} is out", ide.name, r.version);
    let text = format!(
        "You have {}. The release page has the packages and what changed.",
        ide.version
    );
    ide.note_with(
        Tone::Info,
        &title,
        &text,
        vec![
            (
                "See the Release".to_string(),
                Rc::new(move |ide: &mut Ide| {
                    if let Err(e) = daedalus_platform::process::open_with_system(std::path::Path::new(&page)) {
                        ide.note(Tone::Warning, "The page did not open", &e);
                    }
                }),
            ),
            (
                "Stop Checking".to_string(),
                Rc::new(|ide: &mut Ide| {
                    ide.settings.check_updates = false;
                    ide.save_settings();
                }),
            ),
        ],
    );
}

/// The page's text, with curl or wget; ten seconds at most.
fn fetch(url: &str, curl: Option<PathBuf>, wget: Option<PathBuf>) -> Result<String, String> {
    const ACCEPT: &str = "Accept: application/vnd.github+json";
    let (program, args): (PathBuf, Vec<&str>) = if let Some(curl) = curl {
        (curl, vec!["-fsSL", "--max-time", "10", "-H", ACCEPT, url])
    } else if let Some(wget) = wget {
        (wget, vec!["-q", "-T", "10", "-O", "-", url])
    } else {
        return Err("Neither curl nor wget is on this computer.".into());
    };
    let args: Vec<&std::ffi::OsStr> = args.iter().map(std::ffi::OsStr::new).collect();
    daedalus_platform::process::tool(&program.to_string_lossy(), &args).map_err(|e| {
        // 404: the repository has no release (or is not public). Other errors are
        // the connection, or GitHub's limit on requests.
        if e.contains(" 404") {
            "GitHub has no release of it yet.".into()
        } else {
            "GitHub did not answer: check the connection, or try again later.".into()
        }
    })
}

/// The release in GitHub's answer for the latest release.
pub fn latest(text: &str) -> Result<Release, String> {
    let v: Value = serde_json::from_str(text).map_err(|_| "GitHub's answer was not understood.".to_string())?;
    let tag = v["tag_name"].as_str().ok_or("GitHub's answer has no release.")?;
    Ok(Release {
        version: tag.trim_start_matches(['v', 'V']).to_string(),
        page: v["html_url"].as_str().unwrap_or_default().to_string(),
    })
}

/// Whether `found` is a later version than `have`: numbers compared in turn, a
/// pre-release part ("-beta.1") left out.
pub fn newer(found: &str, have: &str) -> bool {
    let parts = |s: &str| -> Vec<u64> {
        s.trim_start_matches(['v', 'V'])
            .split(['-', '+'])
            .next()
            .unwrap_or_default()
            .split('.')
            .map(|n| n.parse().unwrap_or(0))
            .collect()
    };
    let (a, b) = (parts(found), parts(have));
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    false
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_compared_as_numbers() {
        assert!(newer("1.0.10", "1.0.4"));
        assert!(newer("v2.0", "1.9.9"));
        assert!(!newer("1.0.4", "1.0.4"));
        assert!(!newer("1.0.3", "1.0.4"));
        assert!(!newer("1.0.4-beta.1", "1.0.4"));
    }

    #[test]
    fn the_latest_release_is_read() {
        let r = latest(r#"{"tag_name":"v1.0.5","html_url":"https://github.com/o/r/releases/tag/v1.0.5"}"#).unwrap();
        assert_eq!(r.version, "1.0.5");
        assert!(r.page.ends_with("/v1.0.5"));
        assert!(latest(r#"{"message":"Not Found"}"#).is_err());
    }
}
