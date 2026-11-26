//! A mocked Synology DiskStation for the Download Station tests.
#![allow(dead_code)]

use serde_json::{json, Value};
use sonarr_download::download_station::DownloadStationSettings;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

pub const SERIAL: &str = "SERIALNUMBER";
pub const DEFAULT_DESTINATION: &str = "somepath";
pub const PHYSICAL_PATH: &str = "/mnt/sdb1/mydata";
pub const SID: &str = "SID123";

pub fn ok(data: Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({ "success": true, "data": data }))
}

pub fn fail(code: i64) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({ "success": false, "error": { "code": code } }))
}

pub struct Ds {
    pub server: MockServer,
    pub v2: bool,
}

impl Ds {
    pub fn settings(&self) -> DownloadStationSettings {
        let url = url::Url::parse(&self.server.uri()).unwrap();
        DownloadStationSettings {
            host: url.host_str().unwrap().to_string(),
            port: url.port().unwrap(),
            username: "admin".into(),
            password: "pass".into(),
            ..Default::default()
        }
    }

    pub fn task_api(&self) -> &'static str {
        if self.v2 {
            "SYNO.DownloadStation2.Task"
        } else {
            "SYNO.DownloadStation.Task"
        }
    }

    pub fn task_path(&self) -> &'static str {
        if self.v2 {
            "/webapi/entry.cgi"
        } else {
            "/webapi/DownloadStation/task.cgi"
        }
    }

    pub async fn requests_to(&self, api: &str, method_name: &str) -> Vec<Request> {
        self.server
            .received_requests()
            .await
            .unwrap()
            .into_iter()
            .filter(|r| {
                let q: Vec<(String, String)> = r.url.query_pairs().into_owned().collect();
                let has = |k: &str, v: &str| q.iter().any(|(a, b)| a == k && b == v);
                let body = String::from_utf8_lossy(&r.body);
                (has("api", api) || body.contains(api))
                    && (has("method", method_name)
                        || body.contains(&format!("\r\n\r\n{method_name}\r\n")))
            })
            .collect()
    }
}

/// FileStation `getinfo`: the shared folder `/shared` maps to
/// [`PHYSICAL_PATH`]; `/somepath` and `/video/Series` exist; anything else
/// does not.
struct FileStation;

impl Respond for FileStation {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let path = request
            .url
            .query_pairs()
            .find(|(k, _)| k == "path")
            .map(|(_, v)| v.into_owned())
            .unwrap_or_default();
        let path: Vec<String> = serde_json::from_str(&path).unwrap_or_default();
        let path = path.first().cloned().unwrap_or_default();
        let real = match path.as_str() {
            "/shared" => Some(PHYSICAL_PATH.to_string()),
            "/somepath" | "/video" | "/somepath/sonarr" | "/video/Series" => {
                Some(format!("/volume1{path}"))
            }
            "/notadir" => {
                return ok(
                    json!({ "files": [{ "isdir": false, "name": "notadir", "path": path, "additional": { "real_path": "/volume1/notadir" } }] }),
                )
            }
            "/nosuchshare" => {
                return ok(
                    json!({ "files": [{ "isdir": false, "name": "nosuchshare", "path": path }] }),
                )
            }
            _ => None,
        };
        match real {
            Some(real) => ok(json!({ "files": [{
                "isdir": true, "name": path.trim_start_matches('/'), "path": path,
                "additional": { "real_path": real }
            }] })),
            None => fail(408),
        }
    }
}

/// Starts a DiskStation exposing Task API v1 or v2.
pub async fn start(v2: bool) -> Ds {
    let server = MockServer::start().await;
    let mut apis = json!({
        "SYNO.API.Auth": { "path": "auth.cgi", "minVersion": 1, "maxVersion": 7 },
        "SYNO.DownloadStation.Task": { "path": "DownloadStation/task.cgi", "minVersion": 1, "maxVersion": 3 },
        "SYNO.DownloadStation.Info": { "path": "DownloadStation/info.cgi", "minVersion": 1, "maxVersion": 2 },
        "SYNO.FileStation.List": { "path": "entry.cgi", "minVersion": 1, "maxVersion": 2 },
        "SYNO.DSM.Info": { "path": "entry.cgi", "minVersion": 1, "maxVersion": 2 }
    });
    if v2 {
        apis["SYNO.DownloadStation2.Task"] =
            json!({ "path": "/entry.cgi", "minVersion": 1, "maxVersion": 2 });
    }
    Mock::given(method("GET"))
        .and(path("/webapi/query.cgi"))
        .and(query_param("api", "SYNO.API.Info"))
        .and(query_param("method", "query"))
        .respond_with(ok(apis))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/webapi/auth.cgi"))
        .and(query_param("api", "SYNO.API.Auth"))
        .and(query_param("method", "login"))
        .and(query_param("version", "6"))
        .and(query_param("account", "admin"))
        .and(query_param("passwd", "pass"))
        .and(query_param("format", "sid"))
        .and(query_param("session", "DownloadStation"))
        .respond_with(ok(json!({ "sid": SID })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/webapi/DownloadStation/info.cgi"))
        .and(query_param("api", "SYNO.DownloadStation.Info"))
        .and(query_param("method", "getConfig"))
        .and(query_param("_sid", SID))
        .respond_with(ok(json!({ "default_destination": DEFAULT_DESTINATION })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/webapi/entry.cgi"))
        .and(query_param("api", "SYNO.FileStation.List"))
        .and(query_param("method", "getinfo"))
        .respond_with(FileStation)
        .mount(&server)
        .await;
    Ds { server, v2 }
}

impl Ds {
    pub async fn given_serial_number(&self) {
        Mock::given(method("GET"))
            .and(path("/webapi/entry.cgi"))
            .and(query_param("api", "SYNO.DSM.Info"))
            .and(query_param("method", "getinfo"))
            .respond_with(ok(json!({ "serial": SERIAL })))
            .mount(&self.server)
            .await;
    }

    pub async fn given_serial_number_unavailable(&self) {
        Mock::given(method("GET"))
            .and(path("/webapi/entry.cgi"))
            .and(query_param("api", "SYNO.DSM.Info"))
            .respond_with(fail(102))
            .mount(&self.server)
            .await;
    }

    /// Serves `tasks` from the task list (v1, or v2 detail + transfer).
    pub async fn given_tasks(&self, tasks: Vec<Value>) {
        if self.v2 {
            let detail: Vec<Value> = tasks
                .iter()
                .map(|t| {
                    let mut t = t.clone();
                    t["status"] = json!(v2_status(t["status"].as_str().unwrap_or("")));
                    t["additional"].as_object_mut().unwrap().remove("transfer");
                    t
                })
                .collect();
            let transfer: Vec<Value> = tasks
                .iter()
                .map(|t| json!({ "id": t["id"], "additional": { "transfer": t["additional"]["transfer"] } }))
                .collect();
            Mock::given(method("GET"))
                .and(path("/webapi/entry.cgi"))
                .and(query_param("api", "SYNO.DownloadStation2.Task"))
                .and(query_param("method", "list"))
                .and(query_param("additional", "transfer"))
                .respond_with(ok(
                    json!({ "offset": 0, "total": transfer.len(), "task": transfer }),
                ))
                .with_priority(1)
                .mount(&self.server)
                .await;
            Mock::given(method("GET"))
                .and(path("/webapi/entry.cgi"))
                .and(query_param("api", "SYNO.DownloadStation2.Task"))
                .and(query_param("method", "list"))
                .and(query_param("additional", "detail"))
                .respond_with(ok(
                    json!({ "offset": 0, "total": detail.len(), "task": detail }),
                ))
                .with_priority(2)
                .mount(&self.server)
                .await;
        } else {
            Mock::given(method("GET"))
                .and(path("/webapi/DownloadStation/task.cgi"))
                .and(query_param("api", "SYNO.DownloadStation.Task"))
                .and(query_param("method", "list"))
                .and(query_param("additional", "detail,transfer"))
                .and(query_param("_sid", SID))
                .respond_with(ok(
                    json!({ "offset": 0, "total": tasks.len(), "tasks": tasks }),
                ))
                .mount(&self.server)
                .await;
        }
    }

    /// Accepts task creation (GET for urls, POST for uploads) and deletion.
    pub async fn given_successful_task_calls(&self) {
        for verb in ["GET", "POST"] {
            Mock::given(method(verb))
                .and(path(self.task_path()))
                .and(TaskMethod(self.task_api(), "create"))
                .respond_with(ok(Value::Null))
                .mount(&self.server)
                .await;
        }
        Mock::given(method("GET"))
            .and(path(self.task_path()))
            .and(query_param("api", self.task_api()))
            .and(query_param("method", "delete"))
            .respond_with(ok(Value::Null))
            .mount(&self.server)
            .await;
    }
}

/// Matches a Task API call by api + method in the query or multipart body.
struct TaskMethod(&'static str, &'static str);

impl wiremock::Match for TaskMethod {
    fn matches(&self, request: &Request) -> bool {
        let q: Vec<(String, String)> = request.url.query_pairs().into_owned().collect();
        let has = |k: &str, v: &str| q.iter().any(|(a, b)| a == k && b == v);
        if has("api", self.0) && has("method", self.1) {
            return true;
        }
        let body = String::from_utf8_lossy(&request.body);
        body.contains(&format!("name=\"api\"\r\n\r\n{}\r\n", self.0))
            && body.contains(&format!("name=\"method\"\r\n\r\n{}\r\n", self.1))
    }
}

/// Builds a task (upstream fixture shape).
#[allow(clippy::too_many_arguments)]
pub fn task(
    id: &str,
    task_type: &str,
    status: &str,
    title: &str,
    uri: &str,
    downloaded: &str,
    uploaded: Option<&str>,
    speed: &str,
) -> Value {
    let mut transfer = json!({ "size_downloaded": downloaded, "speed_download": speed });
    if let Some(up) = uploaded {
        transfer["size_uploaded"] = json!(up);
    }
    json!({
        "id": id,
        "size": 1000,
        "status": status,
        "type": task_type,
        "username": "admin",
        "title": title,
        "additional": {
            "detail": { "destination": "shared/folder", "uri": uri },
            "transfer": transfer
        }
    })
}

/// Converts a v1 status name to the v2 integer code.
pub fn v2_status(status: &str) -> i64 {
    match status {
        "waiting" => 1,
        "downloading" => 2,
        "paused" => 3,
        "finishing" => 4,
        "finished" => 5,
        "hash_checking" => 6,
        "seeding" => 7,
        "filehosting_waiting" => 8,
        "extracting" => 9,
        "error" => 10,
        "captcha_needed" => 11,
        _ => 0,
    }
}

pub fn hashed_serial() -> String {
    sonarr_download::download_station::hash_serial_number(SERIAL)
}
