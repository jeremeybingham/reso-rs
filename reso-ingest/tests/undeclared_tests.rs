//! A resource whose `$metadata` declares only the key (#199; offline, wiremock, invented data)

use std::path::{Path, PathBuf};

use reso_ingest::cli::run;
use reso_ingest::Config;
use serde_json::json;
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!(
            "reso-ingest-undeclared-{tag}-{}",
            std::process::id()
        ));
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

const METADATA: &str = r#"<?xml version="1.0"?>
<edmx:Edmx xmlns:edmx="http://docs.oasis-open.org/odata/ns/edmx" Version="4.0"><edmx:DataServices>
<Schema xmlns="http://docs.oasis-open.org/odata/ns/edm" Namespace="org.reso.metadata">
<EntityType Name="Member"><Key><PropertyRef Name="MemberKey"/></Key>
<Property Name="MemberKey" Type="Edm.String" Nullable="false"/></EntityType>
<EntityContainer Name="C">
<EntitySet Name="Member" EntityType="org.reso.metadata.Member"/>
</EntityContainer></Schema></edmx:DataServices></edmx:Edmx>"#;

/// One `Member` whose record carries `field`, which `$metadata` does not declare
async fn fake(field: &'static str) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(move |req: &wiremock::Request| {
            if req.url.path().ends_with("$metadata") {
                return ResponseTemplate::new(200).set_body_string(METADATA);
            }
            // Nothing is newer than the one record
            let value = if req.url.query_pairs().any(|(k, _)| k == "$filter") {
                json!([])
            } else {
                json!([{"MemberKey": "M1", field: "2026-01-01T00:00:00Z", "City": "Springfield"}])
            };
            ResponseTemplate::new(200).set_body_json(json!({"@odata.count": 1, "value": value}))
        })
        .mount(&server)
        .await;
    server
}

fn config(dir: &Path, base: &str, resources: &str) -> PathBuf {
    let path = dir.join("servers.toml");
    std::fs::write(
        &path,
        format!(
            r#"
[[server]]
name = "mls"
base_url = "{base}"

[server.auth]
type = "bearer"
token_env = "RESO_UNDECLARED_TEST_TOKEN"

[server.limits]
max_retries = 0

{resources}
"#
        ),
    )
    .unwrap();
    std::env::set_var("RESO_UNDECLARED_TEST_TOKEN", "t");
    path
}

fn timestamp(field: &str) -> String {
    format!("[server.resources.Member]\ntimestamp = \"{field}\"")
}

async fn cli(command: &[&str], conf: &Path, out: &Path) -> (i32, String, String) {
    let mut args: Vec<String> = command.iter().map(|s| s.to_string()).collect();
    args.extend(["--config".into(), conf.display().to_string()]);
    if command[0] == "sync" {
        args.extend(["--out".into(), out.display().to_string()]);
    }
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let code = run(&args, &mut stdout, &mut stderr).await;
    (
        code,
        String::from_utf8(stdout).unwrap(),
        String::from_utf8(stderr).unwrap(),
    )
}

/// The `$orderby` of every `Member` request that has one
async fn orderbys(server: &MockServer) -> Vec<String> {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .flat_map(|r| r.url.query_pairs())
        .filter(|(k, _)| k == "$orderby")
        .map(|(_, v)| v.into_owned())
        .collect()
}

#[tokio::test]
async fn without_the_setting_the_resource_is_skipped() {
    let server = fake("ModificationTimestamp").await;
    let dir = TempDir::new("skip");
    let conf = config(&dir.0, &server.uri(), "");
    let (_, out, err) = cli(&["sync"], &conf, &dir.0.join("out")).await;
    assert!(
        err.contains("skipped: no single key or no ModificationTimestamp"),
        "{out}{err}"
    );
    assert!(orderbys(&server).await.is_empty());
}

#[tokio::test]
async fn the_setting_syncs_by_an_undeclared_field() {
    for field in ["ModificationTimestamp", "ChangedAt"] {
        let server = fake(field).await;
        let dir = TempDir::new(field);
        let conf = config(&dir.0, &server.uri(), &timestamp(field));
        let (code, out, err) = cli(&["sync"], &conf, &dir.0.join("out")).await;
        assert_eq!(code, 0, "{out}{err}");
        assert!(out.contains("1 records"), "{out}");
        assert_eq!(orderbys(&server).await[0], format!("{field},MemberKey"));
    }
}

#[tokio::test]
async fn a_record_without_the_named_field_fails_the_resource() {
    let server = fake("ModificationTimestamp").await;
    let dir = TempDir::new("absent");
    let conf = config(&dir.0, &server.uri(), &timestamp("ChangedAt"));
    let (code, out, err) = cli(&["sync"], &conf, &dir.0.join("out")).await;
    assert_ne!(code, 0, "{out}{err}");
    assert!(format!("{out}{err}").contains("ChangedAt"), "{out}{err}");
}

#[cfg(feature = "parquet")]
#[tokio::test]
async fn parquet_sync_writes_the_file() {
    let server = fake("ModificationTimestamp").await;
    let dir = TempDir::new("parquet");
    let conf = config(&dir.0, &server.uri(), &timestamp("ModificationTimestamp"));
    let (code, out, err) = cli(&["sync", "--format", "parquet"], &conf, &dir.0.join("out")).await;
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("1 records"), "{out}");
}

#[tokio::test]
async fn starter_prints_the_setting_when_only_the_record_has_the_field() {
    let server = fake("ModificationTimestamp").await;
    let dir = TempDir::new("starter");
    let conf = config(&dir.0, &server.uri(), "");
    let (code, out, err) = cli(&["discover", "--starter"], &conf, &dir.0).await;
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains(r#"include = ["Member"]"#), "{out}");
    assert!(
        out.contains("does not declare ModificationTimestamp for Member"),
        "{out}"
    );
    assert!(
        out.contains("[server.resources.Member]\ntimestamp = \"ModificationTimestamp\""),
        "{out}"
    );
    // The printed block is itself a valid configuration, once it has its auth table
    let auth = "[server.auth]\ntype = \"bearer\"\ntoken_env = \"T\"\n\n[server.limits]";
    let parsed =
        Config::parse(&out.replace("\n[server.limits]\n", &format!("\n{auth}\n"))).unwrap();
    assert_eq!(
        parsed.servers[0].timestamp_for("Member"),
        "ModificationTimestamp"
    );

    // A record without the field: left out, as before
    let server = fake("ChangedAt").await;
    let conf = config(&dir.0, &server.uri(), "");
    let (_, out, _) = cli(&["discover", "--starter"], &conf, &dir.0).await;
    assert!(out.contains("left out, no ModificationTimestamp"), "{out}");
    assert!(!out.contains("[server.resources."), "{out}");
}

#[test]
fn the_setting_must_be_a_field_name() {
    for bad in ["", "A B", "A eq 1"] {
        let toml = format!(
            "[[server]]\nname = \"mls\"\nbase_url = \"http://x\"\n[server.auth]\ntype = \"bearer\"\ntoken_env = \"T\"\n{}",
            timestamp(bad)
        );
        let error = Config::parse(&toml).unwrap_err().to_string();
        assert!(error.contains("must be a field name"), "{bad}: {error}");
    }
}
