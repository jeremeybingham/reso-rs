//! `select` and `exclude` of `[server.resources.<Name>]` (#198; offline, wiremock, invented data)

use std::path::{Path, PathBuf};

use reso_ingest::cli::run;
use reso_ingest::Config;
use serde_json::json;
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let p =
            std::env::temp_dir().join(format!("reso-ingest-select-{tag}-{}", std::process::id()));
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
<EntityType Name="Property"><Key><PropertyRef Name="ListingKey"/></Key>
<Property Name="ListingKey" Type="Edm.String" Nullable="false"/>
<Property Name="City" Type="Edm.String"/>
<Property Name="Secret" Type="Edm.String"/>
<Property Name="CanView" Type="Edm.Boolean"/>
<Property Name="ModificationTimestamp" Type="Edm.DateTimeOffset"/>
<NavigationProperty Name="Media" Type="Collection(org.reso.metadata.Media)"/></EntityType>
<EntityContainer Name="C">
<EntitySet Name="Property" EntityType="org.reso.metadata.Property"/>
</EntityContainer></Schema></edmx:DataServices></edmx:Edmx>"#;

/// A server that, like the one behind #198, answers 503 to any `Property` request that has no
/// `$select` or selects `Secret`
async fn fake() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(|req: &wiremock::Request| {
            if req.url.path().ends_with("$metadata") {
                return ResponseTemplate::new(200).set_body_string(METADATA);
            }
            match param(req, "$select") {
                Some(s) if !s.split(',').any(|f| f == "Secret") => {
                    assert_ne!(param(req, "$top").as_deref(), Some("0"));
                    // Nothing is newer than the one record
                    let value = if param(req, "$filter").is_some() {
                        json!([])
                    } else {
                        json!([{"ListingKey": "K1", "ModificationTimestamp": "2026-01-01T00:00:00Z"}])
                    };
                    ResponseTemplate::new(200)
                        .set_body_json(json!({"@odata.count": 1, "value": value}))
                }
                _ => ResponseTemplate::new(503),
            }
        })
        .mount(&server)
        .await;
    server
}

fn param(req: &wiremock::Request, name: &str) -> Option<String> {
    req.url
        .query_pairs()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.into_owned())
}

/// The `$select` of every `Property` request, in order
async fn selects(server: &MockServer) -> Vec<Option<String>> {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path().ends_with("/Property"))
        .map(|r| param(r, "$select"))
        .collect()
}

fn config(dir: &Path, base: &str, server_extra: &str, resource: &str) -> PathBuf {
    let path = dir.join("servers.toml");
    std::fs::write(
        &path,
        format!(
            r#"
[[server]]
name = "mls"
base_url = "{base}"
{server_extra}

[server.auth]
type = "bearer"
token_env = "RESO_SELECT_TEST_TOKEN"

[server.limits]
max_retries = 0

[server.resources.Property]
{resource}
"#
        ),
    )
    .unwrap();
    std::env::set_var("RESO_SELECT_TEST_TOKEN", "t");
    path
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

#[tokio::test]
async fn exclude_selects_every_other_declared_field() {
    let server = fake().await;
    let dir = TempDir::new("exclude");
    let conf = config(&dir.0, &server.uri(), "", r#"exclude = ["Secret"]"#);
    let (code, out, err) = cli(&["sync"], &conf, &dir.0.join("out")).await;
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("1 records"), "{out}");
    let all = "ListingKey,City,CanView,ModificationTimestamp".to_string();
    // The pull and its re-query from the checkpoint, then the count of the full load, which
    // selects the key only
    assert_eq!(
        selects(&server).await,
        [Some(all.clone()), Some(all), Some("ListingKey".to_string())]
    );
}

#[tokio::test]
async fn select_gets_key_timestamp_and_flag_field_but_not_expanded_names() {
    let server = fake().await;
    let dir = TempDir::new("select");
    let conf = config(
        &dir.0,
        &server.uri(),
        r#"deletes = { flag_field = "CanView" }"#,
        "select = [\"City\"]\nexpand = [\"Media($select=MediaURL)\"]",
    );
    let (code, out, err) = cli(&["sync"], &conf, &dir.0.join("out")).await;
    assert_eq!(code, 0, "{out}{err}");
    assert_eq!(
        selects(&server).await[0].as_deref(),
        Some("City,ListingKey,ModificationTimestamp,CanView")
    );
}

#[tokio::test]
async fn backfill_and_key_comparison_pass_the_refused_field_by() {
    let server = fake().await;
    let dir = TempDir::new("backfill");
    let conf = config(&dir.0, &server.uri(), "", r#"exclude = ["Secret"]"#);
    let (code, out, err) = cli(
        &["sync", "--backfill", "--deletes"],
        &conf,
        &dir.0.join("out"),
    )
    .await;
    assert_eq!(code, 0, "{out}{err}");
    assert!(err.contains("backfill: 1 records left"), "{err}");
    let selects = selects(&server).await;
    assert!(selects.iter().all(Option::is_some), "{selects:?}");
    // The key pull of --deletes asks for the key alone
    assert_eq!(selects.last().unwrap().as_deref(), Some("ListingKey"));
}

#[tokio::test]
async fn bad_field_lists_fail_the_resource_before_any_request() {
    for (resource, message) in [
        (r#"select = ["Cty"]"#, "does not declare: Cty"),
        (r#"exclude = ["Secrets"]"#, "does not declare: Secrets"),
        (r#"exclude = ["ListingKey"]"#, "which the sync needs"),
        (
            r#"exclude = ["ModificationTimestamp"]"#,
            "which the sync needs",
        ),
    ] {
        let server = fake().await;
        let dir = TempDir::new("bad");
        let conf = config(&dir.0, &server.uri(), "", resource);
        let (code, out, err) = cli(&["sync"], &conf, &dir.0.join("out")).await;
        assert_eq!(code, 1, "{resource}: {out}{err}");
        assert!(out.contains(message), "{resource}: {out}");
        assert!(selects(&server).await.is_empty(), "{resource}");
    }
}

#[tokio::test]
async fn count_selects_the_key_when_the_resource_has_a_field_list() {
    let server = fake().await;
    let dir = TempDir::new("count");
    let conf = config(&dir.0, &server.uri(), "", r#"exclude = ["Secret"]"#);
    let (code, out, err) = cli(
        &["count", "--server", "mls", "--resource", "Property"],
        &conf,
        &dir.0,
    )
    .await;
    assert_eq!(code, 0, "{out}{err}");
    assert_eq!(out.trim(), "1");
    assert_eq!(selects(&server).await, [Some("ListingKey".to_string())]);
}

#[tokio::test]
async fn count_with_a_bad_field_list_fails_before_counting() {
    let server = fake().await;
    let dir = TempDir::new("count-bad");
    let conf = config(&dir.0, &server.uri(), "", r#"exclude = ["Secrets"]"#);
    let (code, out, err) = cli(
        &["count", "--server", "mls", "--resource", "Property"],
        &conf,
        &dir.0,
    )
    .await;
    assert_eq!(code, 2, "{out}{err}");
    assert!(err.contains("does not declare: Secrets"), "{err}");
    assert!(selects(&server).await.is_empty());
}

#[tokio::test]
async fn starter_probes_with_the_field_list() {
    let server = fake().await;
    let dir = TempDir::new("starter");
    let conf = config(&dir.0, &server.uri(), "", r#"exclude = ["Secret"]"#);
    let (code, out, err) = cli(&["discover", "--starter"], &conf, &dir.0.join("out")).await;
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("include = [\"Property\"]"), "{out}");
}

#[test]
fn select_and_exclude_together_or_empty_names_are_refused() {
    for (resource, message) in [
        (
            "select = [\"City\"]\nexclude = [\"Secret\"]",
            "only one of select and exclude",
        ),
        (r#"select = [""]"#, "select has an empty name"),
        (r#"exclude = [" "]"#, "exclude has an empty name"),
    ] {
        let dir = TempDir::new("parse");
        let conf = config(&dir.0, "https://mls.example/odata", "", resource);
        let error = Config::parse(&std::fs::read_to_string(conf).unwrap())
            .unwrap_err()
            .to_string();
        assert!(error.contains(message), "{error}");
    }
}
