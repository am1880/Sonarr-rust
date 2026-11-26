//! Port of upstream's `NzbDrone.Common/Instrumentation/CleanseLogMessage.cs`:
//! scrubs API keys, passwords, tracker passkeys, user names in home-folder
//! paths, e-mail addresses and remote IP addresses from rendered log lines.
//!
//! The regexes are upstream's, with these mechanical adaptations for
//! `fancy-regex`:
//!
//! * .NET allows a named group to appear twice (`(?<secret>…)|(?<secret>…)`);
//!   here the second one is called `secret2`. Every group whose name starts
//!   with `secret` is replaced.
//! * .NET records every capture of a repeated group; Rust only the last. The
//!   IPTorrents rule repeats its `secret` group, so its secrets are found
//!   with an inner regex over the whole match instead.
//! * .NET's 1 s match timeout becomes a backtrack limit. Each rule also has
//!   a cheap literal prefilter, so pathological messages that cannot match
//!   never reach the backtracking engine.

use std::net::Ipv4Addr;
use std::sync::OnceLock;

use fancy_regex::{Regex, RegexBuilder};

const TIMED_OUT_MESSAGE: &str = "(removed, cleansing the log message timed out)";
const TRUNCATED_MESSAGE_LENGTH: usize = 4096;
const REMOVED: &str = "(removed)";
const BACKTRACK_LIMIT: usize = 1_000_000;

struct Rule {
    regex: Regex,
    /// Indices of the groups named `secret*`.
    secret_groups: Vec<usize>,
    /// For rules with a repeated secret group: every group-1 match of this
    /// regex inside the outer match is a secret.
    inner: Option<Regex>,
    /// The rule can only match when the (ASCII-lowercased) message contains
    /// at least one of these.
    needles: &'static [&'static str],
}

/// `(pattern, case-insensitive, needles, inner pattern)`.
type RuleSpec = (
    &'static str,
    bool,
    &'static [&'static str],
    Option<&'static str>,
);

const RULES: &[RuleSpec] = &[
    // Url
    (
        r#"(?<=\?|&|\\u0026)(apikey|token|passkey|auth|authkey|user|uid|api|[a-z_]*apikey|account|passwd)=(?<secret>[^&="]+?)(?=[ "&=]|\\u0026|$)"#,
        true,
        &["="],
        None,
    ),
    (
        r"(?<=\?|&)[^=&?]*?(username|password)=(?<secret>[^&=]+?)(?= |&|$)",
        true,
        &["="],
        None,
    ),
    (
        r"rss(24h)?\.torrentleech\.org/(?!rss)(?<secret>[0-9a-z]+)",
        true,
        &["torrentleech"],
        None,
    ),
    (
        r"torrentleech\.org/rss/download/[0-9]+/(?<secret>[0-9a-z]+)",
        true,
        &["torrentleech"],
        None,
    ),
    (
        r"iptorrents\.com/[/a-z0-9?&;]*?(?:[?&;](u|tp)=(?<secret>[^&=;]+?))+(?= |;|&|$)",
        true,
        &["iptorrents"],
        Some(r"(?i)[?&;](?:u|tp)=([^&=;]+)"),
    ),
    (
        r"/fetch/[a-z0-9]{32}/(?<secret>[a-z0-9]{32})",
        false,
        &["/fetch/"],
        None,
    ),
    (
        r"(getnzb|rss)(?:(?!getnzb|rss).)*?(?<=\?|&)(r)=(?<secret>[^&=]+?)(?= |&|$)",
        true,
        &["r="],
        None,
    ),
    (
        r"\b(\w*)?(_?(?<!use|get_)token|username|passwo?rd)=(?<secret>[^&=]+?)(?= |&|$|;)",
        true,
        &["="],
        None,
    ),
    (
        r"-hd.me/torrent/[a-z0-9-]\.[0-9]+\.(?<secret>[0-9a-z]+)",
        true,
        &["/torrent/"],
        None,
    ),
    // Trackers Announce Keys; Designed for Qbit Json; should work for all in theory
    (
        r"announce(\.php)?(/|%2f|%3fpasskey%3d)(?<secret>[a-z0-9]{16,})|(?:(?<![a-z0-9])|(?<=%2f))(?<secret2>[a-z0-9]{16,})(/|%2f)announce",
        true,
        &["announce"],
        None,
    ),
    // Path
    (
        r#"C:\\Users\\(?<secret>[^"]+?)(\\|$)"#,
        true,
        &["c:\\users\\"],
        None,
    ),
    (
        r#"/(home|Users)/(?<secret>[^/"]+?)(/|$)"#,
        true,
        &["/home/", "/users/"],
        None,
    ),
    // Email
    (
        r"(?<![a-z0-9._%+-])(?<secret>[a-z0-9._%+-]+)@[a-z0-9.-]+\.[a-z]{2,}\b",
        true,
        &["@"],
        None,
    ),
    // NzbGet
    (
        r#""Name"\s*:\s*"[^"]*(username|password)"\s*,\s*"Value"\s*:\s*"(?<secret>[^"]+?)""#,
        true,
        &["\"name\""],
        None,
    ),
    // Sabnzbd
    (
        r#""[^"]*(username|password|api_?key|nzb_key)"\s*:\s*"(?<secret>[^"]+?)""#,
        true,
        &["username\"", "password\"", "key\""],
        None,
    ),
    (
        r#""email_(account|to|from|pwd)"\s*:\s*"(?<secret>[^"]+?)""#,
        true,
        &["\"email_"],
        None,
    ),
    // uTorrent
    (
        r#"\["[a-z._]*(username|password)",\d,"(?<secret>[^"]+?)""#,
        true,
        &["[\""],
        None,
    ),
    (
        r#"\["(boss_key|boss_key_salt|proxy\.proxy)",\d,"(?<secret>[^"]+?)""#,
        true,
        &["[\""],
        None,
    ),
    // Deluge
    (
        r#"auth.login\("(?<secret>[^"]+?)""#,
        true,
        &["login(\""],
        None,
    ),
    // BroadcastheNet
    (
        r#""?method"?\s*:\s*"(getTorrents)",\s*"?params"?\s*:\s*\[\s*"(?<secret>[^"]+?)""#,
        true,
        &["gettorrents"],
        None,
    ),
    (
        r#"getTorrents\("(?<secret>[^"]+?)""#,
        true,
        &["gettorrents(\""],
        None,
    ),
    (
        r#"(?<=\?|&)(authkey|torrent_pass)=(?<secret>[^&=]+?)(?="|&|$)"#,
        true,
        &["="],
        None,
    ),
    // Plex
    (
        r"(?<=\?|&)(X-Plex-Client-Identifier|X-Plex-Token)=(?<secret>[^&=]+?)(?= |&|$)",
        true,
        &["x-plex-"],
        None,
    ),
    // Webhooks
    // Notifiarr
    (
        r"api/v[0-9]/notification/sonarr/(?<secret>[\w-]+)",
        true,
        &["/notification/sonarr/"],
        None,
    ),
    // Discord
    (
        r"discord.com/api/webhooks/((?<secret>[\w-]+)/)?(?<secret2>[\w-]+)",
        true,
        &["/api/webhooks/"],
        None,
    ),
    // Telegram
    (
        r"api.telegram.org/bot(?<id>[\d]+):(?<secret>[\w-]+)/",
        true,
        &["telegram.org/bot"],
        None,
    ),
];

const REMOTE_IP: &str =
    r"(?:Auth-\w+(?<!Failure|Unauthorized) ip|from) (\d{1,3}\.\d{1,3}\.\d{1,3}\.\d{1,3})";

struct Rules {
    rules: Vec<Rule>,
    remote_ip: Option<Regex>,
}

fn build(pattern: &str, case_insensitive: bool) -> Option<Regex> {
    let pattern = if case_insensitive {
        format!("(?i){pattern}")
    } else {
        pattern.to_string()
    };
    match RegexBuilder::new(&pattern)
        .backtrack_limit(BACKTRACK_LIMIT)
        .build()
    {
        Ok(regex) => Some(regex),
        Err(e) => {
            // Cannot log through tracing here (we are the logger).
            eprintln!("log cleansing rule failed to compile: {e}");
            None
        }
    }
}

fn rules() -> &'static Rules {
    static RULES_CELL: OnceLock<Rules> = OnceLock::new();
    RULES_CELL.get_or_init(|| {
        let rules = RULES
            .iter()
            .filter_map(|(pattern, ci, needles, inner)| {
                let regex = build(pattern, *ci)?;
                let secret_groups = regex
                    .capture_names()
                    .enumerate()
                    .filter_map(|(i, name)| match name {
                        Some(n) if n.starts_with("secret") => Some(i),
                        _ => None,
                    })
                    .collect();
                let inner = match inner {
                    Some(p) => Some(build(p, false)?),
                    None => None,
                };
                Some(Rule {
                    regex,
                    secret_groups,
                    inner,
                    needles,
                })
            })
            .collect();
        Rules {
            rules,
            remote_ip: build(REMOTE_IP, false),
        }
    })
}

/// Upstream `CleanseLogMessage.Cleanse(string)`.
pub fn cleanse(message: &str) -> String {
    try_cleanse(message).unwrap_or_else(|| TIMED_OUT_MESSAGE.to_string())
}

/// Upstream `Cleanse(LogEventInfo, render)`: cleanses the rendered line; if
/// that times out, renders again with the message truncated and marked.
pub fn cleanse_rendered(message: &str, render: impl Fn(&str) -> String) -> String {
    if let Some(cleansed) = try_cleanse(&render(message)) {
        return cleansed;
    }
    let mut truncated = message;
    if truncated.len() > TRUNCATED_MESSAGE_LENGTH {
        let mut end = TRUNCATED_MESSAGE_LENGTH;
        while !truncated.is_char_boundary(end) {
            end -= 1;
        }
        truncated = &truncated[..end];
    }
    cleanse(&render(&format!("{truncated}... {TIMED_OUT_MESSAGE}")))
}

fn try_cleanse(message: &str) -> Option<String> {
    if message.trim().is_empty() {
        return Some(message.to_string());
    }
    let rules = rules();
    let mut cleansed = message.to_string();
    for rule in &rules.rules {
        let lower = cleansed.to_ascii_lowercase();
        if !rule.needles.iter().any(|n| lower.contains(n)) {
            continue;
        }
        cleansed = apply_rule(rule, &cleansed)?;
    }
    if let Some(remote_ip) = &rules.remote_ip {
        if cleansed.contains("from ") || cleansed.contains(" ip ") {
            cleansed = cleanse_remote_ip(remote_ip, &cleansed)?;
        }
    }
    Some(cleansed)
}

fn apply_rule(rule: &Rule, text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for caps in rule.regex.captures_iter(text) {
        let caps = caps.ok()?;
        let Some(whole) = caps.get(0) else { continue };

        let mut spans: Vec<(usize, usize)> = rule
            .secret_groups
            .iter()
            .filter_map(|&i| caps.get(i))
            .map(|m| (m.start(), m.end()))
            .collect();
        if let Some(inner) = &rule.inner {
            for inner_caps in inner.captures_iter(whole.as_str()) {
                if let Some(m) = inner_caps.ok()?.get(1) {
                    spans.push((whole.start() + m.start(), whole.start() + m.end()));
                }
            }
        }
        spans.sort_unstable();
        spans.dedup();

        out.push_str(&text[last..whole.start()]);
        let mut pos = whole.start();
        for (start, end) in spans {
            if start < pos {
                continue;
            }
            out.push_str(&text[pos..start]);
            out.push_str(REMOVED);
            pos = end;
        }
        out.push_str(&text[pos..whole.end()]);
        last = whole.end();
    }
    out.push_str(&text[last..]);
    Some(out)
}

fn cleanse_remote_ip(regex: &Regex, text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for caps in regex.captures_iter(text) {
        let caps = caps.ok()?;
        let (Some(whole), Some(ip)) = (caps.get(0), caps.get(1)) else {
            continue;
        };
        out.push_str(&text[last..whole.start()]);
        match ip.as_str().parse::<Ipv4Addr>() {
            Ok(addr) if !is_local_address(addr) => {
                let o = addr.octets();
                out.push_str(&text[whole.start()..ip.start()]);
                out.push_str(&format!("{}.*.*.{}", o[0], o[3]));
                out.push_str(&text[ip.end()..whole.end()]);
            }
            _ => out.push_str(whole.as_str()),
        }
        last = whole.end();
    }
    out.push_str(&text[last..]);
    Some(out)
}

/// Upstream `IPAddressExtensions.IsLocalAddress` for IPv4: loopback,
/// link-local and the private ranges.
fn is_local_address(ip: Ipv4Addr) -> bool {
    ip.is_loopback() || ip.is_link_local() || ip.is_private()
}

#[cfg(test)]
mod tests {
    use super::*;

    // CleanseLogMessageFixture.should_clean_message
    const SHOULD_CLEAN: &[&str] = &[
        // Indexer Urls
        r"https://iptorrents.com/torrents/rss?u=mySecret;tp=mySecret;l5;download",
        r"http://rss.torrentleech.org/mySecret",
        r"https://rss24h.torrentleech.org/mySecret",
        r"http://rss.torrentleech.org/rss/download/12345/01233210/file.name-RLSGRP.torrent",
        r"https://www.torrentleech.org/rss/download/12345/01233210/file.name-RLSGRP.torrent",
        r"https://rss.omgwtfnzbs.org/rss-search.php?catid=19,20&user=sonarr&api=mySecret&eng=1",
        r"https://dognzb.cr/fetch/2b51db35e1912ffc138825a12b9933d2/2b51db35e1910123321025a12b9933d2",
        r"https://baconbits.org/feeds.php?feed=torrents_tv&user=12345&auth=2b51db35e1910123321025a12b9933d2&passkey=mySecret&authkey=2b51db35e1910123321025a12b9933d2",
        r"http://127.0.0.1:9117/dl/indexername?jackett_apikey=flwjiefewklfjacketmySecretsdfldskjfsdlk&path=we0re9f0sdfbase64sfdkfjsdlfjk&file=The+Torrent+File+Name.torrent",
        r"http://nzb.su/getnzb/2b51db35e1912ffc138825a12b9933d2.nzb&i=37292&r=2b51db35e1910123321025a12b9933d2",
        r"http://nzb.su/rss?t=-2&dl=1&i=37292&r=2b51db35e1910123321025a12b9933d2",
        r"https://b-hd.me/torrent/download/auto.343756.is1t1pl127p1sfwur8h4kgyhg1wcsn05",
        r"https://b-hd.me/torrent/download/a-slug-in-the-url.343756.is1t1pl127p1sfwur8h4kgyhg1wcsn05",
        // JSON-escaped query string
        r#"{"value":"http://127.0.0.1:9696/1/api?t=caps\u0026apikey=mySecret\u0026extended=1"}"#,
        // NzbGet
        r#"{ "Name" : "ControlUsername", "Value" : "mySecret" }, { "Name" : "ControlPassword", "Value" : "mySecret" }, "#,
        r#"{ "Name" : "Server1.Username", "Value" : "mySecret" }, { "Name" : "Server1.Password", "Value" : "mySecret" }, "#,
        // Sabnzbd
        r"http://127.0.0.1:1234/api/call?vv=1&apikey=mySecret",
        r"http://127.0.0.1:1234/api/call?vv=1&ma_username=mySecret&ma_password=mySecret",
        r#""config":{"newzbin":{"username":"mySecret","password":"mySecret"}"#,
        r#""nzbxxx":{"username":"mySecret","apikey":"mySecret"}"#,
        r#""growl":{"growl_password":"mySecret","growl_server":""}"#,
        r#""nzbmatrix":{"username":"mySecret","apikey":"mySecret"}"#,
        r#""misc":{"username":"mySecret","api_key":"mySecret","password":"mySecret","nzb_key":"mySecret"}"#,
        r#""servers":[{"username":"mySecret","password":"mySecret"}]"#,
        r#""misc":{"email_account":"mySecret","email_to":[],"email_from":"","email_pwd":"mySecret"}"#,
        // uTorrent
        r"http://localhost:9091/gui/?token=wThmph5l0ZXfH-a6WOA4lqiLvyjCP0FpMrMeXmySecret_VXBO11HoKL751MAAAAA&list=1",
        r#",["boss_key",0,"mySecret",{"access":"Y"}],["boss_key_salt",0,"mySecret",{"access":"W"}]"#,
        r#",["webui.username",2,"mySecret",{"access":"Y"}],["webui.password",2,"mySecret",{"access":"Y"}]"#,
        r#",["webui.uconnect_username",2,"mySecret",{"access":"Y"}],["webui.uconnect_password",2,"mySecret",{"access":"Y"}]"#,
        r#",["proxy.proxy",2,"mySecret",{"access":"Y"}]"#,
        r#",["proxy.username",2,"mySecret",{"access":"Y"}],["proxy.password",2,"mySecret",{"access":"Y"}]"#,
        // Deluge
        r#",{"download_location": "C:\Users\\mySecret mySecret\\Downloads"}"#,
        r#",{"download_location": "/home/mySecret/Downloads"}"#,
        r#",{"download_location": "/Users/mySecret/Downloads"}"#,
        r#"auth.login("mySecret")"#,
        // Download Station
        r"webapi/entry.cgi?api=(removed)&version=2&method=login&account=01233210&passwd=mySecret&format=sid&session=DownloadStation",
        // BroadcastheNet
        r#"method: "getTorrents", "params": [ "mySecret","#,
        r#"getTorrents("mySecret", [asdfasdf], 100, 0)"#,
        r#""DownloadURL":"https:\/\/broadcasthe.net\/torrents.php?action=download&id=123&authkey=mySecret&torrent_pass=mySecret""#,
        // Plex
        r" http://localhost:32400/library/metadata/12345/refresh?X-Plex-Client-Identifier=1234530f-422f-4aac-b6b3-01233210aaaa&X-Plex-Product=Sonarr&X-Plex-Platform=Windows&X-Plex-Platform-Version=7&X-Plex-Device-Name=Sonarr&X-Plex-Version=3.0.3.833&X-Plex-Token=mySecret",
        // Internal
        r"OutputPath=/home/mySecret/Downloads",
        r"OutputPath=/Users/mySecret/Downloads",
        "Hardlinking episode file: /home/mySecret/Downloads to /media/abc.mkv",
        "Hardlinking episode file: /Users/mySecret/Downloads to /media/abc.mkv",
        "Hardlink '/home/mySecret/Downloads/abs.mkv' to '/media/abc.mkv' failed.",
        "Hardlink '/Users/mySecret/Downloads/abs.mkv' to '/media/abc.mkv' failed.",
        "/sonarr/signalr/messages/negotiate?access_token=1234530f422f4aacb6b301233210aaaa&negotiateVersion=1",
        r"[Info] MigrationController: *** Migrating Database=sonarr-main;Host=postgres14;Username=mySecret;Password=mySecret;Port=5432;Enlist=False ***",
        KEEP_MESSAGE,
        // Announce URLs (passkeys) Magnet & Tracker
        r#"magnet_uri":"magnet:?xt=urn:btih:9pr04sgkillroyimaveql2tyu8xyui&dn=&tr=https%3a%2f%2fxxx.yyy%2f9pr04sg601233210IMAveQL2tyu8xyui%2fannounce"}"#,
        r#"magnet_uri":"magnet:?xt=urn:btih:9pr04sgkillroyimaveql2tyu8xyui&dn=&tr=https%3a%2f%2fxxx.yyy%2ftracker.php%2f9pr04sg601233210IMAveQL2tyu8xyui%2fannounce"}"#,
        r#"magnet_uri":"magnet:?xt=urn:btih:9pr04sgkillroyimaveql2tyu8xyui&dn=&tr=https%3a%2f%2fxxx.yyy%2fannounce%2f9pr04sg601233210IMAveQL2tyu8xyui"}"#,
        r#"magnet_uri":"magnet:?xt=urn:btih:9pr04sgkillroyimaveql2tyu8xyui&dn=&tr=https%3a%2f%2fxxx.yyy%2fannounce.php%3fpasskey%3d9pr04sg601233210IMAveQL2tyu8xyui"}"#,
        r#"tracker":"https://xxx.yyy/9pr04sg601233210IMAveQL2tyu8xyui/announce"}"#,
        r#"tracker":"https://xxx.yyy/tracker.php/9pr04sg601233210IMAveQL2tyu8xyui/announce"}"#,
        r#"tracker":"https://xxx.yyy/announce/9pr04sg601233210IMAveQL2tyu8xyui"}"#,
        r#"tracker":"https://xxx.yyy/announce.php?passkey=9pr04sg601233210IMAveQL2tyu8xyui"}"#,
        r#"tracker":"http://xxx.yyy/announce.php?passkey=9pr04sg601233210IMAveQL2tyu8xyui","info":"http://xxx.yyy/info?a=b""#,
        // Webhooks - Notifiarr
        r"https://xxx.yyy/api/v1/notification/sonarr/9pr04sg6-0123-3210-imav-eql2tyu8xyui",
        // Discord
        r"https://discord.com/api/webhooks/mySecret",
        r"https://discord.com/api/webhooks/mySecret/01233210",
        // Telegram
        r"https://api.telegram.org/bot1234567890:mySecret/sendmessage: chat_id=123456&parse_mode=HTML&text=<text>",
        r"https://api.telegram.org/bot1234567890:mySecret/",
    ];

    const KEEP_MESSAGE: &str = r"[Info] MigrationController: *** Migrating Database=sonarr-main;Host=postgres14;Username=mySecret;Password=mySecret;Port=5432;token=mySecret;Enlist=False&username=mySecret;mypassword=mySecret;mypass=shouldkeep1;test_token=mySecret;password=123%@%_@!#^#@;use_password=mySecret;get_token=shouldkeep2;usetoken=shouldkeep3;passwrd=mySecret;";

    fn assert_clean(message: &str) {
        let cleansed = cleanse(message);
        for secret in ["mySecret", "123%@%_@!#^#@", "01233210"] {
            assert!(
                !cleansed.contains(secret),
                "{secret} left in {cleansed:?} (from {message:?})"
            );
        }
    }

    #[test]
    fn should_clean_message() {
        for message in SHOULD_CLEAN {
            assert_clean(message);
        }
    }

    #[test]
    fn should_keep_message() {
        assert_clean(KEEP_MESSAGE);
        let cleansed = cleanse(KEEP_MESSAGE);
        for keep in ["shouldkeep1", "shouldkeep2", "shouldkeep3"] {
            assert!(cleansed.contains(keep), "{keep} missing in {cleansed}");
        }
    }

    #[test]
    fn should_clean_ipaddress() {
        for message in [
            "Some message (from 32.2.3.5 user agent)",
            "Auth-Invalidated ip 32.2.3.5",
            "Auth-Success ip 32.2.3.5",
            "Auth-Logout ip 32.2.3.5",
        ] {
            let cleansed = cleanse(message);
            assert!(!cleansed.contains(".2.3."), "{cleansed}");
            assert!(cleansed.contains("32.*.*.5"), "{cleansed}");
        }
    }

    #[test]
    fn should_clean_email() {
        for message in [
            "User 'mySecret@example.com' is not authorized to access this application",
            "Auth-Logout ip 127.0.0.1 username 'mySecret@example.com'",
            "Sending email to mySecret@sub.example.co.uk failed",
        ] {
            let cleansed = cleanse(message);
            assert!(!cleansed.contains("mySecret"), "{cleansed}");
            assert!(cleansed.contains("(removed)@"), "{cleansed}");
        }
    }

    #[test]
    fn should_not_clean_ipaddress() {
        for message in [
            "Some message (from 10.2.3.2 user agent)",
            "Auth-Unauthorized ip 32.2.3.5",
            "Auth-Failure ip 32.2.3.5",
        ] {
            assert_eq!(cleanse(message), message);
        }
    }

    #[test]
    fn should_cleanse_rendered_log_event() {
        let cleansed =
            cleanse_rendered("http://127.0.0.1:1234/api/call?vv=1&apikey=mySecret", |m| {
                format!("Info|Test|{m}")
            });
        assert_eq!(
            cleansed,
            "Info|Test|http://127.0.0.1:1234/api/call?vv=1&apikey=(removed)"
        );
    }

    #[test]
    fn should_cleanse_pathological_message_without_timing_out() {
        for (repeated, count) in [
            ("a", 256_000),
            ("a.", 128_000),
            ("/rss", 16_000),
            ("&", 64_000),
            ("?", 64_000),
        ] {
            let message = format!("Unable to parse '{}'", repeated.repeat(count));
            let cleansed = cleanse(&message);
            assert!(!cleansed.contains("timed out"), "{repeated} x {count}");
        }
    }

    #[test]
    fn keeps_plain_messages_unchanged() {
        let message = "Starting Sonarr - /app/sonarr/bin/sonarr - Version 4.0.0.0";
        assert_eq!(cleanse(message), message);
        assert_eq!(cleanse(""), "");
    }

    #[test]
    fn all_rules_compile() {
        let rules = rules();
        assert_eq!(rules.rules.len(), RULES.len());
        assert!(rules.remote_ip.is_some());
        for rule in &rules.rules {
            assert!(!rule.secret_groups.is_empty());
        }
    }
}
