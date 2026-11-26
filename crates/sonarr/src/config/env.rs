//! Environment variables, injectable for tests.
//!
//! Upstream binds `Sonarr:<Section>:<Key>` from .NET's environment-variable
//! configuration provider, which turns `__` into the `:` separator and matches
//! keys case-insensitively. So `SONARR__SERVER__PORT=8990` (or
//! `Sonarr__Server__Port`) sets `ServerOptions.Port`.

use std::collections::HashMap;

/// A snapshot of environment variables.
#[derive(Debug, Clone, Default)]
pub struct Env {
    vars: Vec<(String, String)>,
}

impl Env {
    /// The process environment. Variables that are not valid UTF-8 are skipped.
    pub fn from_process() -> Self {
        let vars = std::env::vars_os()
            .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
            .collect();
        Env { vars }
    }

    /// An explicit set of variables (for tests).
    pub fn from_pairs<K, V>(pairs: impl IntoIterator<Item = (K, V)>) -> Self
    where
        K: Into<String>,
        V: Into<String>,
    {
        Env {
            vars: pairs
                .into_iter()
                .map(|(k, v)| (k.into(), v.into()))
                .collect(),
        }
    }

    /// The value of a variable, matched exactly (POSIX semantics).
    pub fn get(&self, name: &str) -> Option<&str> {
        self.vars
            .iter()
            .rev()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    /// The `Sonarr:<Section>:<Key>` overrides found in this environment.
    pub fn sonarr_overrides(&self) -> EnvOverrides {
        let mut map = HashMap::new();
        for (name, value) in &self.vars {
            let normalized = name.replace("__", ":").to_ascii_lowercase();
            let mut parts = normalized.split(':');
            let (Some("sonarr"), Some(section), Some(key), None) =
                (parts.next(), parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            // Later variables win, like the last provider entry in .NET.
            map.insert((section.to_string(), key.to_string()), value.clone());
        }
        EnvOverrides { map }
    }
}

/// `SONARR__SECTION__KEY` overrides, keyed by lowercase `(section, key)`.
#[derive(Debug, Clone, Default)]
pub struct EnvOverrides {
    map: HashMap<(String, String), String>,
}

impl EnvOverrides {
    /// The raw value for `section`/`key` (both case-insensitive).
    pub fn get(&self, section: &str, key: &str) -> Option<&str> {
        self.map
            .get(&(section.to_ascii_lowercase(), key.to_ascii_lowercase()))
            .map(String::as_str)
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_double_underscore_sections_case_insensitively() {
        let env = Env::from_pairs([
            ("SONARR__SERVER__PORT", "1234"),
            ("Sonarr__Auth__ApiKey", "k"),
            ("sonarr:log:level", "trace"),
            ("SONARR__SERVER", "ignored"),
            ("SONARR__A__B__C", "ignored"),
            ("RADARR__SERVER__PORT", "ignored"),
            ("PATH", "/bin"),
        ]);
        let o = env.sonarr_overrides();
        assert_eq!(o.get("Server", "Port"), Some("1234"));
        assert_eq!(o.get("auth", "APIKEY"), Some("k"));
        assert_eq!(o.get("Log", "Level"), Some("trace"));
        assert_eq!(o.get("a", "b"), None);
        assert_eq!(env.get("PATH"), Some("/bin"));
        assert_eq!(env.get("path"), None);
    }

    #[test]
    fn later_variables_win() {
        let env = Env::from_pairs([("SONARR__SERVER__PORT", "1"), ("sonarr__server__port", "2")]);
        assert_eq!(env.sonarr_overrides().get("server", "port"), Some("2"));
    }
}
