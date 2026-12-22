//! Which plugins run: those not turned off in the settings, unless the command line
//! chose for this run only with `--plugins a,b` or `--disable-plugin x`.

/// What the command line said about plugins. It holds for one run and is never saved.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    /// Only these, when given.
    pub only: Option<Vec<String>>,
    /// Not these.
    pub off: Vec<String>,
}

impl Selection {
    /// Takes the plugin options out of `args`, in any place among the other arguments,
    /// and gives back the rest.
    pub fn parse(args: &[String]) -> Result<(Self, Vec<String>), String> {
        let mut s = Self::default();
        let mut rest = Vec::new();
        let mut it = args.iter();
        while let Some(a) = it.next() {
            let (flag, inline) = match a.split_once('=') {
                Some((f, v)) if f.starts_with("--") => (f, Some(v.to_string())),
                _ => (a.as_str(), None),
            };
            match flag {
                "--plugins" | "--disable-plugin" => {
                    let value = inline
                        .or_else(|| it.next().cloned())
                        .ok_or_else(|| format!("{flag} needs plugin ids, such as {flag} web"))?;
                    let ids = value
                        .split(',')
                        .map(str::trim)
                        .filter(|v| !v.is_empty())
                        .map(String::from);
                    if flag == "--plugins" {
                        s.only.get_or_insert_with(Vec::new).extend(ids);
                    } else {
                        s.off.extend(ids);
                    }
                }
                _ => rest.push(a.clone()),
            }
        }
        Ok((s, rest))
    }

    /// Nothing was chosen on the command line.
    pub fn is_empty(&self) -> bool {
        self.only.is_none() && self.off.is_empty()
    }

    /// Every id named must be a plugin of `known`.
    pub fn check(&self, known: &[&str]) -> Result<(), String> {
        let named = self.only.iter().flatten().chain(&self.off);
        let unknown: Vec<&str> = named
            .filter(|n| !known.contains(&n.as_str()))
            .map(String::as_str)
            .collect();
        if unknown.is_empty() {
            Ok(())
        } else {
            Err(format!(
                "No plugin is called {}. The plugins are: {}.",
                unknown.join(", "),
                known.join(", ")
            ))
        }
    }

    /// Whether plugin `id` runs, `disabled` being the settings' list.
    pub fn runs(&self, id: &str, disabled: &[String]) -> bool {
        match &self.only {
            Some(only) => only.iter().any(|o| o == id),
            None => !disabled.iter().any(|d| d == id) && !self.off.iter().any(|o| o == id),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn options_come_anywhere_and_hold_for_the_run() {
        let (s, rest) = Selection::parse(&args(&["--plugins", "web,database", "shop", "--disable-plugin=x"])).unwrap();
        assert_eq!(rest, ["shop"]);
        assert_eq!(
            s.only.as_deref(),
            Some(&["web".to_string(), "database".to_string()][..])
        );
        assert_eq!(s.off, ["x"]);
        assert!(s.runs("web", &["web".into()]), "--plugins wins over the settings");
        assert!(!s.runs("tools", &[]));
        let (off, _) = Selection::parse(&args(&["--disable-plugin", "database"])).unwrap();
        assert!(!off.runs("database", &[]) && off.runs("web", &[]));
        assert!(!off.runs("web", &["web".into()]));
        assert!(Selection::parse(&args(&["--plugins"])).is_err());
        let e = off.check(&["web", "shop-tools"]).unwrap_err();
        assert!(e.contains("database") && e.contains("web, shop-tools"), "{e}");
        assert!(Selection::default().is_empty());
    }
}
