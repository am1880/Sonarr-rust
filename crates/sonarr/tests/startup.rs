//! End-to-end tests: start the real `sonarr` binary against a temporary
//! data folder and talk to it over HTTP.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;

const STARTUP_TIMEOUT: Duration = Duration::from_secs(60);

struct Sonarr {
    child: Child,
    output: Arc<Mutex<Vec<String>>>,
    port: u16,
}

fn command(data: &Path, envs: &[(&str, &str)], extra_args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sonarr"));
    cmd.arg("-nobrowser")
        .arg(format!("-data={}", data.display()))
        .arg("-exitimmediately")
        .args(extra_args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (key, _) in std::env::vars() {
        if key.starts_with("SONARR__") {
            cmd.env_remove(key);
        }
    }
    cmd.env("SONARR__SERVER__BINDADDRESS", "127.0.0.1");
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd
}

fn collect_output(child: &mut Child) -> Arc<Mutex<Vec<String>>> {
    let output = Arc::new(Mutex::new(Vec::new()));
    let stdout = child
        .stdout
        .take()
        .map(|s| Box::new(s) as Box<dyn std::io::Read + Send>);
    let stderr = child
        .stderr
        .take()
        .map(|s| Box::new(s) as Box<dyn std::io::Read + Send>);
    for stream in [stdout, stderr].into_iter().flatten() {
        let output = output.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stream).lines().map_while(Result::ok) {
                output.lock().unwrap().push(line);
            }
        });
    }
    output
}

impl Sonarr {
    /// Starts sonarr on an ephemeral port (unless `envs` sets one).
    fn start(data: &Path, envs: &[(&str, &str)], extra_args: &[&str]) -> Sonarr {
        let mut all: Vec<(&str, &str)> = vec![("SONARR__SERVER__PORT", "0")];
        all.extend_from_slice(envs);
        Self::start_raw(command(data, &all, extra_args))
    }

    fn start_raw(mut cmd: Command) -> Sonarr {
        let mut child = cmd.spawn().expect("spawn sonarr");
        let output = collect_output(&mut child);
        let deadline = Instant::now() + STARTUP_TIMEOUT;
        loop {
            let found = output.lock().unwrap().iter().find_map(|l| {
                l.split("Now listening on: http://")
                    .nth(1)
                    .and_then(|rest| rest.trim().rsplit(':').next())
                    .and_then(|p| p.parse().ok())
            });
            if let Some(port) = found {
                return Sonarr {
                    child,
                    output,
                    port,
                };
            }
            if let Ok(Some(status)) = child.try_wait() {
                panic!(
                    "sonarr exited early ({status}):\n{}",
                    output.lock().unwrap().join("\n")
                );
            }
            assert!(
                Instant::now() < deadline,
                "sonarr did not start:\n{}",
                output.lock().unwrap().join("\n")
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    fn output(&self) -> String {
        self.output.lock().unwrap().join("\n")
    }

    /// Sends SIGTERM and waits for the exit.
    fn stop(mut self) -> (ExitStatus, String) {
        let pid = rustix::process::Pid::from_child(&self.child);
        rustix::process::kill_process(pid, rustix::process::Signal::TERM).unwrap();
        let status = wait(&mut self.child, Duration::from_secs(15));
        // Let the reader threads catch the last lines.
        std::thread::sleep(Duration::from_millis(100));
        (status, self.output())
    }
}

impl Drop for Sonarr {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn wait(child: &mut Child, timeout: Duration) -> ExitStatus {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("process did not exit in time");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Runs sonarr expecting a startup failure; returns (exit code, output).
fn run_failing(data: &Path, envs: &[(&str, &str)]) -> (Option<i32>, String) {
    let mut cmd = command(data, envs, &[]);
    let mut child = cmd.spawn().unwrap();
    let output = collect_output(&mut child);
    let status = wait(&mut child, STARTUP_TIMEOUT);
    std::thread::sleep(Duration::from_millis(100));
    let text = output.lock().unwrap().join("\n");
    (status.code(), text)
}

fn config_value(data: &Path, key: &str) -> Option<String> {
    let xml = std::fs::read_to_string(data.join("config.xml")).ok()?;
    let start = xml.find(&format!("<{key}>"))? + key.len() + 2;
    let end = xml[start..].find(&format!("</{key}>"))? + start;
    Some(xml[start..end].to_string())
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .unwrap()
}

fn read_logs(data: &Path) -> String {
    let mut all = String::new();
    for entry in std::fs::read_dir(data.join("logs")).unwrap() {
        let path: PathBuf = entry.unwrap().path();
        all.push_str(&std::fs::read_to_string(path).unwrap());
    }
    all
}

#[tokio::test]
async fn fresh_start_serves_and_shuts_down_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    let sonarr = Sonarr::start(data, &[], &[]);

    assert!(data.join("config.xml").is_file());
    assert!(data.join("sonarr.db").is_file());
    assert!(data.join("logs.db").is_file());
    assert!(data.join("logs").join("sonarr.txt").is_file());
    let api_key = config_value(data, "ApiKey").unwrap();
    assert_eq!(api_key.len(), 32);
    assert!(api_key.bytes().all(|b| b.is_ascii_hexdigit()));

    let http = client();
    let ping = http.get(sonarr.url("/ping")).send().await.unwrap();
    assert_eq!(ping.status(), 200);
    assert_eq!(
        ping.json::<Value>().await.unwrap(),
        serde_json::json!({"status": "OK"})
    );

    let unauthorized = http
        .get(sonarr.url("/api/v3/system/status"))
        .send()
        .await
        .unwrap();
    assert_eq!(unauthorized.status(), 401);

    let status = http
        .get(sonarr.url("/api/v3/system/status"))
        .header("X-Api-Key", &api_key)
        .send()
        .await
        .unwrap();
    assert_eq!(status.status(), 200);
    let body: Value = status.json().await.unwrap();
    assert_eq!(body["appName"], "Sonarr");
    assert_eq!(body["instanceName"], "Sonarr");
    assert_eq!(body["appData"], data.display().to_string());
    assert_eq!(body["migrationVersion"], 241);
    assert_eq!(body["databaseType"], "sqLite");
    assert_eq!(body["urlBase"], "");
    assert_eq!(body["branch"], "main");
    // A fresh v4 install starts with authentication None (first-run modal).
    assert_eq!(body["authentication"], "none");
    assert_eq!(body["isLinux"], cfg!(target_os = "linux"));
    assert!(body["databaseVersion"].as_str().unwrap().starts_with('3'));
    assert!(body["version"].as_str().unwrap().split('.').count() >= 2);
    assert!(!body["runtimeVersion"].as_str().unwrap().is_empty());
    let started: chrono::DateTime<chrono::Utc> =
        body["startTime"].as_str().unwrap().parse().unwrap();
    assert!((chrono::Utc::now() - started).num_seconds() < 120);

    // API key as a query parameter, and the health endpoint.
    let health = http
        .get(sonarr.url(&format!("/api/v3/health?apikey={api_key}")))
        .send()
        .await
        .unwrap();
    assert_eq!(health.status(), 200);
    assert!(health.json::<Value>().await.unwrap().is_array());

    let (status, output) = sonarr.stop();
    assert!(status.success(), "exit {status}:\n{output}");
    assert!(
        output.contains("Application is shutting down..."),
        "{output}"
    );
    assert!(
        output.contains("Sonarr has shut down completely"),
        "{output}"
    );
    // Everything is checkpointed into the database file on close: the WAL
    // is gone, or (when a connection was still closing at exit) empty.
    let wal_len = std::fs::metadata(data.join("sonarr.db-wal"))
        .map(|m| m.len())
        .unwrap_or(0);
    assert_eq!(wal_len, 0, "WAL not checkpointed:\n{output}");

    // Second start: same API key, still valid.
    let again = Sonarr::start(data, &[], &[]);
    assert_eq!(config_value(data, "ApiKey").unwrap(), api_key);
    let status = http
        .get(again.url("/api/v3/system/status"))
        .header("X-Api-Key", &api_key)
        .send()
        .await
        .unwrap();
    assert_eq!(status.status(), 200);
    let (status, _) = again.stop();
    assert!(status.success());
}

#[tokio::test]
async fn url_base_from_environment() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    let sonarr = Sonarr::start(data, &[("SONARR__SERVER__URLBASE", "/tv/")], &[]);
    let api_key = config_value(data, "ApiKey").unwrap();
    let http = client();

    let ping = http.get(sonarr.url("/tv/ping")).send().await.unwrap();
    assert_eq!(ping.status(), 200);

    let outside = http.get(sonarr.url("/ping")).send().await.unwrap();
    assert_eq!(outside.status(), 307);
    assert_eq!(outside.headers()["location"], "/tv/ping");

    let status: Value = http
        .get(sonarr.url("/tv/api/v3/system/status"))
        .header("X-Api-Key", &api_key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(status["urlBase"], "/tv");

    // Environment overrides are not written back to config.xml.
    assert_ne!(config_value(data, "UrlBase").as_deref(), Some("/tv"));
    let (status, _) = sonarr.stop();
    assert!(status.success());
}

#[tokio::test]
async fn existing_upstream_config_keeps_api_key_and_port() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let api_key = "0123456789abcdef0123456789abcdef";
    let xml = format!(
        "\u{feff}<Config>\r\n  <BindAddress>*</BindAddress>\r\n  <Port>{port}</Port>\r\n  \
         <SslPort>9898</SslPort>\r\n  <EnableSsl>False</EnableSsl>\r\n  \
         <LaunchBrowser>True</LaunchBrowser>\r\n  <ApiKey>{api_key}</ApiKey>\r\n  \
         <AuthenticationMethod>External</AuthenticationMethod>\r\n  \
         <AuthenticationRequired>Enabled</AuthenticationRequired>\r\n  \
         <Branch>main</Branch>\r\n  <LogLevel>info</LogLevel>\r\n  \
         <SslCertPath></SslCertPath>\r\n  <SslCertPassword></SslCertPassword>\r\n  \
         <UrlBase></UrlBase>\r\n  <InstanceName>Sonarr</InstanceName>\r\n  \
         <UpdateMechanism>Docker</UpdateMechanism>\r\n</Config>"
    );
    std::fs::write(data.join("config.xml"), xml).unwrap();

    // No port override: the file's port is used.
    let sonarr = Sonarr::start_raw(command(data, &[], &[]));
    assert_eq!(sonarr.port, port);
    assert_eq!(config_value(data, "ApiKey").as_deref(), Some(api_key));
    assert_eq!(config_value(data, "Port"), Some(port.to_string()));

    let http = client();
    let status = http
        .get(sonarr.url("/api/v3/system/status"))
        .header("X-Api-Key", api_key)
        .send()
        .await
        .unwrap();
    assert_eq!(status.status(), 200);
    let body: Value = status.json().await.unwrap();
    assert_eq!(body["authentication"], "external");
    // LogLevel info: no debug file.
    assert!(!data.join("logs").join("sonarr.debug.txt").exists());
    let (status, _) = sonarr.stop();
    assert!(status.success());
}

#[tokio::test]
async fn secrets_never_reach_the_logs() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    // An unknown argument is logged (Debug) as ignored: a secret in it must be scrubbed.
    let sonarr = Sonarr::start(
        data,
        &[("SONARR__LOG__LEVEL", "trace")],
        &["http://indexer.example/api?t=caps&apikey=SuperSecretValue123"],
    );
    let api_key = config_value(data, "ApiKey").unwrap();
    let http = client();
    for path in [
        format!("/api/v3/system/status?apikey={api_key}"),
        format!("/api/v3/health?apikey={api_key}"),
        "/api/v3/system/status".to_string(),
    ] {
        http.get(sonarr.url(&path))
            .header("X-Api-Key", &api_key)
            .send()
            .await
            .unwrap();
    }
    let (status, output) = sonarr.stop();
    assert!(status.success());

    let logs = read_logs(data);
    assert!(data.join("logs").join("sonarr.trace.txt").exists());
    assert!(
        logs.contains("apikey=(removed)"),
        "ignored argument not logged:\n{logs}"
    );
    for secret in ["SuperSecretValue123", api_key.as_str()] {
        assert!(!logs.contains(secret), "{secret} in log files:\n{logs}");
        assert!(!output.contains(secret), "{secret} on console:\n{output}");
    }
}

#[test]
fn old_upstream_database_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().to_path_buf();
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let db = sonarr_db::Database::open_main(&data).await.unwrap();
        sqlx::query(r#"DELETE FROM "VersionInfo" WHERE "Version" > 200"#)
            .execute(db.pool())
            .await
            .unwrap();
        db.close().await;
    });
    let (code, output) = run_failing(&data, &[("SONARR__SERVER__PORT", "0")]);
    assert_eq!(code, Some(3), "{output}");
    assert!(
        output.contains("upstream Sonarr schema version 200"),
        "{output}"
    );
    assert!(
        output.contains("start it once with this /config so it upgrades the database"),
        "{output}"
    );
}

#[test]
fn postgres_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (code, output) = run_failing(
        dir.path(),
        &[
            ("SONARR__SERVER__PORT", "0"),
            ("SONARR__POSTGRES__HOST", "postgres"),
            ("SONARR__POSTGRES__PASSWORD", "PgSecret42"),
        ],
    );
    assert_eq!(code, Some(3), "{output}");
    assert!(output.contains("supports SQLite only"), "{output}");
    assert!(!output.contains("PgSecret42"));
    assert!(!dir.path().join("sonarr.db").exists());
}

#[test]
fn port_in_use_is_a_clear_error() {
    let dir = tempfile::tempdir().unwrap();
    let blocker = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = blocker.local_addr().unwrap().port().to_string();
    let (code, output) = run_failing(dir.path(), &[("SONARR__SERVER__PORT", &port)]);
    assert_eq!(code, Some(2), "{output}");
    assert!(output.contains("address already in use"), "{output}");
    assert!(output.contains(&format!("127.0.0.1:{port}")), "{output}");
}

#[test]
fn help_and_version_exit() {
    let out = Command::new(env!("CARGO_BIN_EXE_sonarr"))
        .arg("--version")
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("sonarr "));
    let out = Command::new(env!("CARGO_BIN_EXE_sonarr"))
        .arg("-?")
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("-data"));
}

/// The port of the `https://` listener from the start-up output. The line
/// can come after the `http://` one `start` waits for, and the output is
/// read by other threads, so wait for it.
fn https_port(sonarr: &Sonarr) -> u16 {
    let deadline = Instant::now() + STARTUP_TIMEOUT;
    loop {
        let found = sonarr.output().lines().find_map(|l| {
            l.split("Now listening on: https://")
                .nth(1)
                .and_then(|rest| rest.trim().rsplit(':').next())
                .and_then(|p| p.parse().ok())
        });
        if let Some(port) = found {
            return port;
        }
        assert!(
            Instant::now() < deadline,
            "no https listener in the output:\n{}",
            sonarr.output()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A self-signed certificate for `localhost` / `127.0.0.1`.
fn test_certificate() -> rcgen::CertifiedKey<rcgen::KeyPair> {
    rcgen::generate_simple_self_signed(vec!["localhost".to_string(), "127.0.0.1".to_string()])
        .unwrap()
}

fn write_pfx(path: &Path, ck: &rcgen::CertifiedKey<rcgen::KeyPair>, password: &str) {
    let cert = p12_keystore::Certificate::from_der(ck.cert.der()).unwrap();
    let chain =
        p12_keystore::PrivateKeyChain::new(ck.signing_key.serialize_der(), [7u8; 20], [cert]);
    let mut store = p12_keystore::KeyStore::new();
    store.add_entry(
        "sonarr",
        p12_keystore::KeyStoreEntry::PrivateKeyChain(chain),
    );
    std::fs::write(path, store.writer(password).write().unwrap()).unwrap();
}

/// A client that trusts only `ck` and resolves `localhost` to 127.0.0.1.
fn https_client(ck: &rcgen::CertifiedKey<rcgen::KeyPair>, port: u16) -> reqwest::Client {
    reqwest::Client::builder()
        .tls_built_in_root_certs(false)
        .add_root_certificate(reqwest::Certificate::from_der(ck.cert.der()).unwrap())
        .resolve("localhost", ([127, 0, 0, 1], port).into())
        .no_proxy()
        .build()
        .unwrap()
}

async fn assert_https_ping(ck: &rcgen::CertifiedKey<rcgen::KeyPair>, port: u16) -> String {
    let response = https_client(ck, port)
        .get(format!("https://localhost:{port}/ping"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body = response.text().await.unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap(),
        serde_json::json!({"status": "OK"})
    );
    body
}

#[tokio::test]
async fn https_with_a_pfx_certificate_and_password() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    let ck = test_certificate();
    let pfx = data.join("sonarr.pfx");
    write_pfx(&pfx, &ck, "Pfx Secret 42");
    let pfx = pfx.display().to_string();
    let sonarr = Sonarr::start(
        data,
        &[
            ("SONARR__SERVER__ENABLESSL", "true"),
            ("SONARR__SERVER__SSLPORT", "0"),
            ("SONARR__SERVER__SSLCERTPATH", &pfx),
            ("SONARR__SERVER__SSLCERTPASSWORD", "Pfx Secret 42"),
        ],
        &[],
    );
    let port = https_port(&sonarr);
    let body = assert_https_ping(&ck, port).await;
    println!("GET https://localhost:{port}/ping -> {body}");

    // HTTP keeps working next to HTTPS, as upstream.
    let http = client().get(sonarr.url("/ping")).send().await.unwrap();
    assert_eq!(http.status(), 200);

    // The API works over HTTPS too.
    let api_key = config_value(data, "ApiKey").unwrap();
    let status = https_client(&ck, port)
        .get(format!("https://localhost:{port}/api/v3/system/status"))
        .header("X-Api-Key", &api_key)
        .send()
        .await
        .unwrap();
    assert_eq!(status.status(), 200);

    let (status, output) = sonarr.stop();
    assert!(status.success(), "exit {status}:\n{output}");
    assert!(!output.contains("Pfx Secret 42"), "{output}");
    assert!(!read_logs(data).contains("Pfx Secret 42"));
    assert!(
        output.contains("Sonarr has shut down completely"),
        "{output}"
    );
}

#[tokio::test]
async fn https_with_a_pem_certificate() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    let ck = test_certificate();
    let pem = data.join("sonarr.pem");
    std::fs::write(
        &pem,
        format!("{}{}", ck.cert.pem(), ck.signing_key.serialize_pem()),
    )
    .unwrap();
    let pem = pem.display().to_string();
    let sonarr = Sonarr::start(
        data,
        &[
            ("SONARR__SERVER__ENABLESSL", "true"),
            ("SONARR__SERVER__SSLPORT", "0"),
            ("SONARR__SERVER__SSLCERTPATH", &pem),
        ],
        &[],
    );
    let port = https_port(&sonarr);
    assert_https_ping(&ck, port).await;
    let (status, output) = sonarr.stop();
    assert!(status.success(), "exit {status}:\n{output}");
}

#[test]
fn missing_certificate_is_fatal() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing.pfx").display().to_string();
    let (code, output) = run_failing(
        dir.path(),
        &[
            ("SONARR__SERVER__PORT", "0"),
            ("SONARR__SERVER__ENABLESSL", "true"),
            ("SONARR__SERVER__SSLCERTPATH", &missing),
            ("SONARR__SERVER__SSLCERTPASSWORD", "NotLogged99"),
        ],
    );
    assert_eq!(code, Some(3), "{output}");
    assert!(
        output.contains(&format!(
            "Sonarr failed to start: The SSL certificate file {missing} does not exist"
        )),
        "{output}"
    );
    assert!(!output.contains("NotLogged99"));
}

#[test]
fn wrong_certificate_password_is_fatal() {
    let dir = tempfile::tempdir().unwrap();
    let pfx = dir.path().join("sonarr.pfx");
    write_pfx(&pfx, &test_certificate(), "right");
    let pfx = pfx.display().to_string();
    let (code, output) = run_failing(
        dir.path(),
        &[
            ("SONARR__SERVER__PORT", "0"),
            ("SONARR__SERVER__ENABLESSL", "true"),
            ("SONARR__SERVER__SSLCERTPATH", &pfx),
            ("SONARR__SERVER__SSLCERTPASSWORD", "wrong-password"),
        ],
    );
    assert_eq!(code, Some(3), "{output}");
    assert!(output.contains("could not be opened"), "{output}");
    assert!(!output.contains("wrong-password"));
}

#[tokio::test]
async fn second_instance_on_the_same_data_folder_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    let first = Sonarr::start(data, &[], &[]);
    let pid = std::fs::read_to_string(data.join("sonarr.pid")).unwrap();
    assert_eq!(pid, first.child.id().to_string());

    let (code, output) = run_failing(data, &[("SONARR__SERVER__PORT", "0")]);
    assert_eq!(code, Some(0), "{output}");
    assert!(
        output.contains("Another instance of Sonarr is already running."),
        "{output}"
    );
    assert!(!output.contains("Now listening"), "{output}");
    // The first instance's PID file is untouched.
    assert_eq!(
        std::fs::read_to_string(data.join("sonarr.pid")).unwrap(),
        pid
    );

    // -terminateexisting stops the first one and takes over.
    let second = Sonarr::start(data, &[], &["-terminateexisting"]);
    let mut first = first;
    let status = wait(&mut first.child, Duration::from_secs(20));
    assert!(status.success(), "{status}");
    assert_eq!(
        std::fs::read_to_string(data.join("sonarr.pid")).unwrap(),
        second.child.id().to_string()
    );
    let (status, _) = second.stop();
    assert!(status.success());
    assert!(!data.join("sonarr.pid").exists());
}

#[tokio::test]
async fn log_events_reach_the_log_database() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    let sonarr = Sonarr::start(data, &[], &[]);
    let api_key = config_value(data, "ApiKey").unwrap();
    let http = client();
    let deadline = Instant::now() + Duration::from_secs(20);
    let records = loop {
        let page: Value = http
            .get(sonarr.url("/api/v3/log?page=1&pageSize=50"))
            .header("X-Api-Key", &api_key)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let records = page["records"].as_array().cloned().unwrap_or_default();
        if records.iter().any(|r| {
            r["message"]
                .as_str()
                .is_some_and(|m| m.contains("Now listening on"))
        }) {
            break records;
        }
        assert!(
            Instant::now() < deadline,
            "no log events in logs.db: {page}"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    let listening = records
        .iter()
        .find(|r| r["message"].as_str().unwrap().contains("Now listening on"))
        .unwrap();
    assert_eq!(listening["level"], "info");
    assert_eq!(listening["logger"], "Microsoft.Hosting.Lifetime");
    assert!(records
        .iter()
        .all(|r| r["level"] != "debug" && r["level"] != "trace"));
    for record in &records {
        assert!(!record["message"].as_str().unwrap().contains(&api_key));
    }
    let (status, _) = sonarr.stop();
    assert!(status.success());
}
