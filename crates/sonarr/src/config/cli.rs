//! Command-line arguments, compatible with upstream's `StartupContext`.
//!
//! Upstream accepts `-data=/config`, `/data=/config`, `--data=/config` and
//! flags such as `-nobrowser`, case-insensitively, and ignores anything it
//! does not recognise. Those forms are normalised into GNU-style long options
//! before `clap` parses them, so `--data /config` and `--help` work as well.

use std::ffi::OsString;
use std::path::PathBuf;

use clap::Parser;

/// Startup options.
#[derive(Debug, Clone, Default, PartialEq, Eq, Parser)]
#[command(
    name = "sonarr",
    version = env!("SONARR_BUILD_VERSION"),
    about = "Smart PVR for newsgroup and bittorrent users",
    after_help = "Upstream-style arguments are accepted too, e.g. `sonarr -nobrowser -data=/config`."
)]
pub struct StartupArgs {
    /// Folder holding config.xml, the databases and logs (upstream `-data=`).
    #[arg(long = "data", value_name = "PATH")]
    pub data: Option<PathBuf>,

    /// Do not open a browser on startup (upstream `-nobrowser`).
    #[arg(long = "nobrowser", alias = "no-browser")]
    pub no_browser: bool,

    /// Terminate an already running instance (upstream `-terminateexisting`).
    #[arg(long = "terminateexisting", alias = "terminate-existing")]
    pub terminate_existing: bool,

    /// Started by a restart of the application (upstream `-restart`).
    #[arg(long = "restart")]
    pub restart: bool,

    /// Register the URL reservation (Windows only upstream, `-registerurl`).
    #[arg(long = "registerurl", hide = true)]
    pub register_url: bool,

    /// Skip the single-instance check (upstream `-nosingleinstancecheck`).
    #[arg(long = "nosingleinstancecheck", alias = "no-single-instance-check")]
    pub no_single_instance_check: bool,

    /// Exit straight after startup (upstream `-exitimmediately`).
    #[arg(long = "exitimmediately", hide = true)]
    pub exit_immediately: bool,

    /// Install as a Windows service (upstream `-i`); not supported.
    #[arg(long = "install-service", hide = true)]
    pub install_service: bool,

    /// Uninstall the Windows service (upstream `-u`); not supported.
    #[arg(long = "uninstall-service", hide = true)]
    pub uninstall_service: bool,
}

/// Upstream flag name (lowercase) → long option, and whether it takes a value.
const KNOWN: &[(&str, &str, bool)] = &[
    ("data", "--data", true),
    ("nobrowser", "--nobrowser", false),
    ("no-browser", "--nobrowser", false),
    ("terminateexisting", "--terminateexisting", false),
    ("terminate-existing", "--terminateexisting", false),
    ("restart", "--restart", false),
    ("registerurl", "--registerurl", false),
    ("nosingleinstancecheck", "--nosingleinstancecheck", false),
    ("no-single-instance-check", "--nosingleinstancecheck", false),
    ("exitimmediately", "--exitimmediately", false),
    ("i", "--install-service", false),
    ("install-service", "--install-service", false),
    ("u", "--uninstall-service", false),
    ("uninstall-service", "--uninstall-service", false),
    ("?", "--help", false),
    ("help", "--help", false),
    ("h", "--help", false),
    ("version", "--version", false),
    ("v", "--version", false),
];

/// Result of parsing: the options plus arguments that were ignored, as upstream ignores them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedArgs {
    pub args: StartupArgs,
    pub ignored: Vec<String>,
}

impl StartupArgs {
    /// Parses `std::env::args_os()`; prints help/version or a usage error and exits on failure.
    pub fn from_process() -> ParsedArgs {
        match Self::try_parse_upstream(std::env::args_os()) {
            Ok(parsed) => parsed,
            Err(e) => e.exit(),
        }
    }

    /// Parses an argument list whose first item is the program name.
    pub fn try_parse_upstream<I, T>(args: I) -> Result<ParsedArgs, clap::Error>
    where
        I: IntoIterator<Item = T>,
        T: Into<OsString>,
    {
        let (normalized, ignored) = normalize(args);
        let args = StartupArgs::try_parse_from(normalized)?;
        Ok(ParsedArgs { args, ignored })
    }

    /// Upstream's `PreservedArguments`: what to pass on a restart.
    pub fn preserved_arguments(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(data) = &self.data {
            out.push(format!("-data={}", data.display()));
        }
        if self.no_browser {
            out.push("-nobrowser".to_string());
        }
        out
    }
}

fn normalize<I, T>(args: I) -> (Vec<OsString>, Vec<String>)
where
    I: IntoIterator<Item = T>,
    T: Into<OsString>,
{
    let mut iter = args.into_iter().map(Into::into);
    let mut out: Vec<OsString> = Vec::new();
    let mut ignored = Vec::new();
    out.push(iter.next().unwrap_or_else(|| OsString::from("sonarr")));

    let mut expecting_value = false;
    for arg in iter {
        let Some(text) = arg.to_str() else {
            // Not UTF-8: only meaningful as the value of a preceding `--data`.
            if expecting_value {
                out.push(arg);
            } else {
                ignored.push(arg.to_string_lossy().into_owned());
            }
            expecting_value = false;
            continue;
        };

        if expecting_value {
            expecting_value = false;
            out.push(arg.clone());
            continue;
        }

        // Upstream: `s.Trim(' ', '/', '-')`, then split on `=`. Only leading
        // characters are stripped here so a value such as `/config/` survives.
        let stripped = text.trim_start_matches([' ', '/', '-']);
        let has_prefix = stripped.len() != text.len();
        let (name, value) = match stripped.split_once('=') {
            Some((n, v)) => (
                n.trim().to_ascii_lowercase(),
                Some(v.trim_matches([' ', '"'])),
            ),
            None => (stripped.trim().to_ascii_lowercase(), None),
        };

        let known = has_prefix
            .then(|| KNOWN.iter().find(|(n, _, _)| *n == name))
            .flatten();

        match (known, value) {
            (Some((_, long, true)), Some(v)) => out.push(OsString::from(format!("{long}={v}"))),
            (Some((_, long, true)), None) => {
                out.push(OsString::from(*long));
                expecting_value = true;
            }
            (Some((_, long, false)), None) => out.push(OsString::from(*long)),
            // A value on a plain flag (`-nobrowser=1`) or anything unknown: upstream ignores it.
            _ => ignored.push(text.to_string()),
        }
    }
    (out, ignored)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn parse(args: &[&str]) -> ParsedArgs {
        let mut all = vec!["sonarr"];
        all.extend_from_slice(args);
        match StartupArgs::try_parse_upstream(all) {
            Ok(p) => p,
            Err(e) => panic!("parse failed: {e}"),
        }
    }

    #[test]
    fn upstream_single_dash_forms() {
        let p = parse(&["-nobrowser", "-data=/config"]);
        assert_eq!(p.args.data, Some(PathBuf::from("/config")));
        assert!(p.args.no_browser);
        assert!(p.ignored.is_empty());
    }

    #[test]
    fn slash_and_case_insensitive_forms() {
        let p = parse(&[
            "/Data=\"/my config\"",
            "/NoBrowser",
            "-NOSINGLEINSTANCECHECK",
        ]);
        assert_eq!(p.args.data, Some(PathBuf::from("/my config")));
        assert!(p.args.no_browser);
        assert!(p.args.no_single_instance_check);
    }

    #[test]
    fn gnu_long_forms() {
        let p = parse(&["--data", "/config/", "--no-browser", "--restart"]);
        assert_eq!(p.args.data, Some(PathBuf::from("/config/")));
        assert!(p.args.no_browser && p.args.restart);
        let p = parse(&["--data=/x", "-terminateexisting", "-exitimmediately"]);
        assert_eq!(p.args.data, Some(PathBuf::from("/x")));
        assert!(p.args.terminate_existing && p.args.exit_immediately);
    }

    #[test]
    fn unknown_arguments_are_ignored_like_upstream() {
        let p = parse(&["-foo", "bar", "--nobrowser=1", "-data=/c"]);
        assert_eq!(p.ignored, vec!["-foo", "bar", "--nobrowser=1"]);
        assert_eq!(p.args.data, Some(PathBuf::from("/c")));
        assert!(!p.args.no_browser);
    }

    #[test]
    fn no_arguments() {
        assert_eq!(parse(&[]), ParsedArgs::default());
    }

    #[test]
    fn help_and_version_are_clap_errors() {
        for flag in ["-?", "--help", "-h"] {
            let e = StartupArgs::try_parse_upstream(["sonarr", flag]).err();
            assert_eq!(
                e.map(|e| e.kind()),
                Some(clap::error::ErrorKind::DisplayHelp)
            );
        }
        let e = StartupArgs::try_parse_upstream(["sonarr", "--version"]).err();
        assert_eq!(
            e.map(|e| e.kind()),
            Some(clap::error::ErrorKind::DisplayVersion)
        );
    }

    #[test]
    fn preserved_arguments() {
        let p = parse(&["-data=/config", "-nobrowser", "-restart"]);
        assert_eq!(
            p.args.preserved_arguments(),
            vec!["-data=/config", "-nobrowser"]
        );
    }

    #[test]
    fn clap_definition_is_valid() {
        use clap::CommandFactory;
        StartupArgs::command().debug_assert();
    }
}
