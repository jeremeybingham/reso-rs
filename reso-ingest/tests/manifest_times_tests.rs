//! `started_at` of a run manifest is when the run started (offline, wiremock, invented data)

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use reso_ingest::cli::run;
use reso_ingest::{Config, Daemon, ServeOptions, Shutdown};
use serde_json::{json, Value};
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

const METADATA: &str = r#"<?xml version="1.0"?>
<edmx:Edmx xmlns:edmx="http://docs.oasis-open.org/odata/ns/edmx" Version="4.0"><edmx:DataServices>
<Schema xmlns="http://docs.oasis-open.org/odata/ns/edm" Namespace="org.reso.metadata">
<EntityType Name="Property"><Key><PropertyRef Name="ListingKey"/></Key>
<Property Name="ListingKey" Type="Edm.String" Nullable="false"/>
<Property Name="ModificationTimestamp" Type="Edm.DateTimeOffset"/></EntityType>
<EntityContainer Name="C"><EntitySet Name="Property" EntityType="org.reso.metadata.Property"/>
</EntityContainer></Schema></edmx:DataServices></edmx:Edmx>"#;

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let p =
            std::env::temp_dir().join(format!("reso-ingest-times-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Manifest times are whole seconds, so a data page that takes longer than one second must put
/// `started_at` and `finished_at` in different seconds
async fn slow_server() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(|req: &wiremock::Request| {
            if req.url.path().ends_with("$metadata") {
                return ResponseTemplate::new(200).set_body_string(METADATA);
            }
            let value = if req.url.query_pairs().any(|(k, _)| k == "$filter") {
                json!([])
            } else {
                json!([{"ListingKey": "K1", "ModificationTimestamp": "2026-01-01T00:00:01Z"}])
            };
            ResponseTemplate::new(200)
                .set_delay(Duration::from_millis(1100))
                .set_body_json(json!({ "value": value }))
        })
        .mount(&server)
        .await;
    server
}

fn config(url: &str) -> String {
    format!(
        r#"
[[server]]
name = "mls"
base_url = "{url}"
[server.limits]
max_retries = 0
[server.auth]
type = "bearer"
token_env = "TIMES_TEST_TOKEN"
[server.resources.Property]
interval = "1h"
"#
    )
}

fn manifest(out: &Path, prefix: &str) -> Option<Value> {
    let path = std::fs::read_dir(out)
        .ok()?
        .map(|e| e.unwrap().path())
        .find(|p| {
            let name = p.file_name().unwrap().to_string_lossy();
            name.starts_with(prefix) && name.ends_with(".json")
        })?;
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

fn assert_started_before_finished(m: &Value) {
    let (start, end) = (&m["started_at"], &m["finished_at"]);
    assert!(
        start.as_str().unwrap() < end.as_str().unwrap(),
        "started_at {start} is not before finished_at {end}"
    );
}

#[tokio::test]
async fn sync_records_when_the_run_started() {
    std::env::set_var("TIMES_TEST_TOKEN", "t");
    let srv = slow_server().await;
    let dir = TempDir::new("sync");
    let conf = dir.0.join("servers.toml");
    std::fs::write(&conf, config(&srv.uri())).unwrap();
    let out = dir.0.join("out");

    let args: Vec<String> = [
        "sync",
        "--config",
        conf.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
    ]
    .map(String::from)
    .to_vec();
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let code = run(&args, &mut stdout, &mut stderr).await;
    assert_eq!(code, 0, "{}", String::from_utf8_lossy(&stderr));

    assert_started_before_finished(&manifest(&out, "manifest.").unwrap());
}

#[tokio::test]
async fn sync_media_records_when_the_run_started() {
    std::env::set_var("TIMES_TEST_TOKEN", "t");
    let srv = slow_server().await;
    let dir = TempDir::new("media");
    let conf = dir.0.join("servers.toml");
    std::fs::write(&conf, config(&srv.uri())).unwrap();
    let out = dir.0.join("out");

    let args: Vec<String> = [
        "sync",
        "--media",
        "--config",
        conf.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
    ]
    .map(String::from)
    .to_vec();
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let code = run(&args, &mut stdout, &mut stderr).await;
    assert_eq!(code, 0, "{}", String::from_utf8_lossy(&stderr));

    assert_started_before_finished(&manifest(&out, "media.").unwrap());
}

#[tokio::test]
async fn serve_records_when_the_run_started() {
    std::env::set_var("TIMES_TEST_TOKEN", "t");
    let srv = slow_server().await;
    let dir = TempDir::new("serve");
    let out = dir.0.join("out");
    let mut options = ServeOptions::new(out.clone());
    options.listen = "127.0.0.1:0".parse().unwrap();
    let shutdown = Shutdown::new();
    let daemon = Daemon::start(
        Config::parse(&config(&srv.uri())).unwrap(),
        options,
        shutdown.clone(),
    )
    .await
    .unwrap();

    let start = Instant::now();
    let found = loop {
        if let Some(m) = manifest(&out, "manifest.") {
            break m;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "no manifest");
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    shutdown.trigger();
    daemon.wait().await;

    assert_started_before_finished(&found);
}
