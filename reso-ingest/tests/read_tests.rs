//! Read-only commands for scripts and agents (#188): `query`, `count`, `get`, `discover --fields`,
//! `status --json`, `history --json` (offline, wiremock)

use std::path::PathBuf;

use reso_ingest::cli::run;
use serde_json::{json, Value};
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const METADATA: &str = r#"<?xml version="1.0"?>
<edmx:Edmx xmlns:edmx="http://docs.oasis-open.org/odata/ns/edmx" Version="4.0"><edmx:DataServices>
<Schema xmlns="http://docs.oasis-open.org/odata/ns/edm" Namespace="org.reso.metadata.enums">
<EnumType Name="StandardStatus"><Member Name="Active" Value="0"/><Member Name="Closed" Value="1"/></EnumType>
<EnumType Name="MemberStatus"><Member Name="Active" Value="0"/></EnumType>
</Schema>
<Schema xmlns="http://docs.oasis-open.org/odata/ns/edm" Namespace="org.reso.metadata">
<EntityType Name="Property"><Key><PropertyRef Name="ListingKey"/></Key>
<Property Name="ListingKey" Type="Edm.String" Nullable="false"/>
<Property Name="StandardStatus" Type="org.reso.metadata.enums.StandardStatus"/>
<Property Name="ModificationTimestamp" Type="Edm.DateTimeOffset"/></EntityType>
<EntityType Name="Member"><Key><PropertyRef Name="MemberKey"/></Key>
<Property Name="MemberKey" Type="Edm.String" Nullable="false"/>
<Property Name="MemberStatus" Type="org.reso.metadata.enums.MemberStatus"/>
<Property Name="ModificationTimestamp" Type="Edm.DateTimeOffset"/></EntityType>
<EntityType Name="Numbered"><Key><PropertyRef Name="NumberedKey"/></Key>
<Property Name="NumberedKey" Type="Edm.Int64" Nullable="false"/></EntityType>
<EntityContainer Name="C"><EntitySet Name="Numbered" EntityType="org.reso.metadata.Numbered"/><EntitySet Name="Property" EntityType="org.reso.metadata.Property"/>
<EntitySet Name="Member" EntityType="org.reso.metadata.Member"/></EntityContainer>
</Schema></edmx:DataServices></edmx:Edmx>"#;

/// Records on the fake server, and its page size
const TOTAL: usize = 250;
const PAGE: usize = 50;

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!("reso-ingest-read-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
    fn s(&self, name: &str) -> String {
        self.path(name).to_str().unwrap().to_string()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn param(req: &Request, name: &str) -> Option<String> {
    req.url
        .query_pairs()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.to_string())
}

/// `Property` has K1..K250 in pages of 50 ($top and $skip), `$count=true`, key access by
/// `Property('K..')` (404 for an unknown key) and a `Broken` resource that answers 500
async fn server() -> MockServer {
    let server = MockServer::start().await;
    let base = server.uri();
    Mock::given(method("GET"))
        .respond_with(move |req: &Request| {
            let path = req.url.path().to_string();
            if path.ends_with("$metadata") {
                return ResponseTemplate::new(200).set_body_string(METADATA);
            }
            // As OData asks: a numeric key has no quotes
            if path.contains("/Numbered(") {
                return if path.ends_with("/Numbered(42)") {
                    ResponseTemplate::new(200).set_body_json(json!({"NumberedKey": 42}))
                } else {
                    ResponseTemplate::new(400).set_body_json(json!({"error": {"message": "key"}}))
                };
            }
            if path.ends_with("/Broken") {
                return ResponseTemplate::new(500).set_body_string("boom");
            }
            if let Some(rest) = path.split("/Property(").nth(1) {
                let key = rest.trim_end_matches(')').trim_matches('\'').to_string();
                let n: usize = key.trim_start_matches('K').parse().unwrap_or(0);
                if (1..=TOTAL).contains(&n) && key.starts_with('K') {
                    return ResponseTemplate::new(200)
                        .set_body_json(json!({"ListingKey": key, "StandardStatus": "Active"}));
                }
                return ResponseTemplate::new(404).set_body_json(json!({"error": {"message": "no"}}));
            }
            if param(req, "$count").as_deref() == Some("true") {
                return ResponseTemplate::new(200)
                    .set_body_json(json!({"@odata.count": TOTAL, "value": []}));
            }
            // A sync's "anything newer" request after the last page: nothing is
            if param(req, "$filter").is_some_and(|f| f.contains("ModificationTimestamp")) {
                return ResponseTemplate::new(200).set_body_json(json!({"value": []}));
            }
            let top: usize = param(req, "$top").map_or(TOTAL, |t| t.parse().unwrap());
            let skip: usize = param(req, "$skip").map_or(0, |s| s.parse().unwrap());
            let end = top.min(TOTAL);
            let last = (skip + PAGE).min(end);
            let rows: Vec<Value> = (skip + 1..=last)
                .map(|i| {
                    json!({"ListingKey": format!("K{i}"), "ModificationTimestamp": format!("2026-01-01T{:02}:{:02}:00Z", i / 60, i % 60)})
                })
                .collect();
            let mut body = json!({"value": rows});
            if last < end {
                body["@odata.nextLink"] =
                    json!(format!("{base}/Property?$top={top}&$skip={last}"));
            }
            ResponseTemplate::new(200).set_body_json(body)
        })
        .mount(&server)
        .await;
    server
}

fn config(dir: &TempDir, url: &str, extra: &str) -> String {
    let text = format!(
        "[[server]]\nname = \"one\"\nbase_url = \"{url}\"\nexclude = [\"Member\"]\n{extra}\n[server.limits]\nmax_retries = 0\n[server.auth]\ntype = \"bearer\"\ntoken_env = \"READ_TEST_TOKEN\"\n"
    );
    std::fs::write(dir.path("servers.toml"), text).unwrap();
    dir.s("servers.toml")
}

struct Outcome {
    code: i32,
    out: String,
    err: String,
}

async fn cli(args: &[&str]) -> Outcome {
    let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run(&args, &mut out, &mut err).await;
    Outcome {
        code,
        out: String::from_utf8(out).unwrap(),
        err: String::from_utf8(err).unwrap(),
    }
}

fn access_lines(dir: &TempDir) -> Vec<Value> {
    std::fs::read_to_string(dir.path("out/audit/access.ndjson"))
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn keys(out: &str) -> Vec<String> {
    out.lines()
        .map(|l| {
            let v: Value = serde_json::from_str(l).unwrap();
            v["ListingKey"].as_str().unwrap().to_string()
        })
        .collect()
}

#[tokio::test]
async fn query_follows_next_links_up_to_the_cap_and_logs_the_read() {
    std::env::set_var("READ_TEST_TOKEN", "t");
    let s = server().await;
    let dir = TempDir::new("cap");
    let conf = config(&dir, &s.uri(), "");
    let out = dir.s("out");
    let base = [
        "query",
        "--config",
        &conf,
        "--server",
        "one",
        "--resource",
        "Property",
        "--out",
        &out,
    ];

    let mut args = base.to_vec();
    args.extend(["--max-rows", "120"]);
    let r = cli(&args).await;
    assert_eq!(r.code, 0, "{}", r.err);
    let got = keys(&r.out);
    assert_eq!(got.len(), 120);
    assert_eq!((got[0].as_str(), got[119].as_str()), ("K1", "K120"));
    assert!(r.err.contains("stopped at --max-rows 120"), "{}", r.err);
    // One row past the cap is asked for, in three pages; no page past it
    let reqs = s.received_requests().await.unwrap();
    assert_eq!(reqs.len(), 3);
    assert_eq!(param(&reqs[0], "$top").as_deref(), Some("121"));

    let log = access_lines(&dir);
    assert_eq!(log.len(), 1);
    let line = &log[0];
    assert_eq!(line["server"], "one");
    assert_eq!(line["resource"], "Property");
    assert_eq!(line["records"], 120);
    assert_eq!(line["status"], "ok");
    assert_eq!(line["credential"], "env:READ_TEST_TOKEN");
    assert!(line["run_id"].as_str().unwrap().starts_with("query-"));
    assert!(
        line["query"].as_str().unwrap().starts_with("Property?"),
        "{line}"
    );
    assert!(line["bytes_received"].as_u64().unwrap() > 0);

    // A smaller --top: exactly that many, no note; everything that matches: no note either
    let mut args = base.to_vec();
    args.extend(["--top", "7"]);
    let r = cli(&args).await;
    assert_eq!((r.code, keys(&r.out).len()), (0, 7), "{}", r.err);
    assert!(r.err.is_empty(), "{}", r.err);
    let mut args = base.to_vec();
    args.extend(["--max-rows", "300"]);
    let r = cli(&args).await;
    assert_eq!((r.code, keys(&r.out).len()), (0, TOTAL), "{}", r.err);
    assert!(r.err.is_empty(), "{}", r.err);

    // --no-audit adds no line
    let mut args = base.to_vec();
    args.extend(["--top", "1", "--no-audit"]);
    assert_eq!(cli(&args).await.code, 0);
    assert_eq!(access_lines(&dir).len(), 3);
    // Read only: nothing but the access log in --out
    let entries: Vec<_> = std::fs::read_dir(dir.path("out"))
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(entries, ["audit"]);
}

#[tokio::test]
async fn query_joins_the_configured_filter_and_passes_the_options() {
    std::env::set_var("READ_TEST_TOKEN", "t");
    let s = server().await;
    let dir = TempDir::new("options");
    let conf = config(&dir, &s.uri(), "filter = \"OriginatingSystemName eq 'x'\"");
    let r = cli(&[
        "query",
        "--config",
        &conf,
        "--server",
        "one",
        "--resource",
        "Property",
        "--no-audit",
        "--filter",
        "ListPrice gt 5",
        "--select",
        "ListingKey,ListPrice",
        "--orderby",
        "ListPrice desc",
        "--expand",
        "Media($select=MediaURL,Order)",
        "--top",
        "2",
    ])
    .await;
    assert_eq!(r.code, 0, "{}", r.err);
    let req = &s.received_requests().await.unwrap()[0];
    assert_eq!(
        param(req, "$filter").as_deref(),
        Some("(OriginatingSystemName eq 'x') and (ListPrice gt 5)")
    );
    assert_eq!(
        param(req, "$select").as_deref(),
        Some("ListingKey,ListPrice")
    );
    assert_eq!(param(req, "$orderby").as_deref(), Some("ListPrice desc"));
    assert_eq!(
        param(req, "$expand").as_deref(),
        Some("Media($select=MediaURL,Order)")
    );
    assert_eq!(param(req, "$top").as_deref(), Some("2"));
}

#[tokio::test]
async fn query_failures_and_bad_targets() {
    std::env::set_var("READ_TEST_TOKEN", "t");
    let s = server().await;
    let dir = TempDir::new("fail");
    let conf = config(&dir, &s.uri(), "");
    let out = dir.s("out");
    let q = |resource: &'static str, server: &'static str| {
        let (conf, out) = (conf.clone(), out.clone());
        async move {
            cli(&[
                "query",
                "--config",
                &conf,
                "--server",
                server,
                "--resource",
                resource,
                "--out",
                &out,
            ])
            .await
        }
    };

    let r = q("Broken", "one").await;
    assert_eq!(r.code, 1, "{}", r.err);
    assert!(r.out.is_empty());
    let log = access_lines(&dir);
    assert_eq!(
        (log[0]["status"].as_str(), log[0]["records"].as_u64()),
        (Some("failed"), Some(0))
    );
    assert!(log[0]["error"].is_string());

    // Excluded resource and unknown server: bad usage, nothing sent
    let before = s.received_requests().await.unwrap().len();
    let r = q("Member", "one").await;
    assert_eq!(r.code, 2);
    assert!(r.err.contains("left out"), "{}", r.err);
    let r = q("Property", "nope").await;
    assert_eq!(r.code, 2);
    assert!(r.err.contains("no server named `nope`"), "{}", r.err);
    assert_eq!(s.received_requests().await.unwrap().len(), before);
    // --max-rows 0 is refused by the parser
    let r = cli(&[
        "query",
        "--config",
        &conf,
        "--server",
        "one",
        "--resource",
        "Property",
        "--max-rows",
        "0",
    ])
    .await;
    assert_eq!(r.code, 2);
}

#[tokio::test]
async fn count_prints_the_number_with_the_filters() {
    std::env::set_var("READ_TEST_TOKEN", "t");
    let s = server().await;
    let dir = TempDir::new("count");
    let conf = config(&dir, &s.uri(), "filter = \"A eq 1\"");
    let r = cli(&[
        "count",
        "--config",
        &conf,
        "--server",
        "one",
        "--resource",
        "Property",
        "--filter",
        "B eq 2",
    ])
    .await;
    assert_eq!((r.code, r.out.trim()), (0, "250"), "{}", r.err);
    let req = &s.received_requests().await.unwrap()[0];
    assert_eq!(
        param(req, "$filter").as_deref(),
        Some("(A eq 1) and (B eq 2)")
    );
    assert_eq!(
        param(req, "$top").as_deref(),
        Some("1"),
        "one record, not $top=0 (#200)"
    );
    assert!(!dir.path("reso-out").exists());
}

#[tokio::test]
async fn get_prints_one_record_or_exits_1_when_not_found() {
    std::env::set_var("READ_TEST_TOKEN", "t");
    let s = server().await;
    let dir = TempDir::new("get");
    let conf = config(&dir, &s.uri(), "");
    let out = dir.s("out");
    let get = |key: &'static str| {
        let (conf, out) = (conf.clone(), out.clone());
        async move {
            cli(&[
                "get",
                "--config",
                &conf,
                "--server",
                "one",
                "--resource",
                "Property",
                "--key",
                key,
                "--select",
                "ListingKey,StandardStatus",
                "--out",
                &out,
            ])
            .await
        }
    };
    let r = get("K7").await;
    assert_eq!(r.code, 0, "{}", r.err);
    let record: Value = serde_json::from_str(r.out.trim()).unwrap();
    assert_eq!(record["ListingKey"], "K7");
    let req = &s.received_requests().await.unwrap()[0];
    assert!(req.url.path().ends_with("/Property('K7')"), "{}", req.url);
    assert_eq!(
        param(req, "$select").as_deref(),
        Some("ListingKey,StandardStatus")
    );

    let r = get("NOPE").await;
    assert_eq!(r.code, 1);
    assert!(r.out.is_empty());
    assert!(r.err.contains("not found"), "{}", r.err);

    let log = access_lines(&dir);
    assert_eq!(log.len(), 2);
    assert!(log[0]["run_id"].as_str().unwrap().starts_with("get-"));
    assert_eq!(
        (log[0]["records"].as_u64(), log[1]["records"].as_u64()),
        (Some(1), Some(0))
    );
    assert_eq!(
        log[1]["status"], "ok",
        "not found is an answer, not a failure"
    );
}

/// The key's form follows its `$metadata` type, which is read only when it matters (#213)
#[tokio::test]
async fn get_writes_the_key_by_its_metadata_type() {
    std::env::set_var("READ_TEST_TOKEN", "t");
    let s = server().await;
    let dir = TempDir::new("get-key-type");
    let conf = config(&dir, &s.uri(), "");
    let get = |resource: &'static str, key: &'static str| {
        let conf = conf.clone();
        async move {
            cli(&[
                "get",
                "--config",
                &conf,
                "--server",
                "one",
                "--resource",
                resource,
                "--key",
                key,
                "--no-audit",
            ])
            .await
        }
    };
    let r = get("Numbered", "42").await;
    assert_eq!(r.code, 0, "{}", r.err);
    assert_eq!(r.out.trim(), r#"{"NumberedKey":42}"#);

    // A string key made of digits stays quoted
    assert_eq!(get("Property", "7").await.code, 1);
    // A key that cannot be a number is sent without reading $metadata
    assert_eq!(get("Property", "K7").await.code, 0);
    let paths: Vec<String> = s
        .received_requests()
        .await
        .unwrap()
        .iter()
        .map(|r| r.url.path().to_string())
        .collect();
    assert_eq!(
        paths,
        [
            "/$metadata",
            "/Numbered(42)",
            "/$metadata",
            "/Property('7')",
            "/Property('K7')"
        ]
    );
}

#[tokio::test]
async fn get_sends_a_string_key_when_metadata_cannot_be_read() {
    std::env::set_var("READ_TEST_TOKEN", "t");
    let s = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(|req: &Request| {
            if req.url.path() == "/Property('7')" {
                ResponseTemplate::new(200).set_body_json(json!({"ListingKey": "7"}))
            } else {
                ResponseTemplate::new(403)
            }
        })
        .mount(&s)
        .await;
    let dir = TempDir::new("get-no-metadata");
    let conf = config(&dir, &s.uri(), "");
    let r = cli(&[
        "get",
        "--config",
        &conf,
        "--server",
        "one",
        "--resource",
        "Property",
        "--key",
        "7",
        "--no-audit",
    ])
    .await;
    assert_eq!(r.code, 0, "{}", r.err);
    assert!(r.err.contains("warning"), "{}", r.err);
}

#[tokio::test]
async fn discover_fields_prints_one_resource_and_only_its_enums() {
    std::env::set_var("READ_TEST_TOKEN", "t");
    let s = server().await;
    let dir = TempDir::new("fields");
    let conf = config(&dir, &s.uri(), "");
    let r = cli(&[
        "discover",
        "--config",
        &conf,
        "--resource",
        "Property",
        "--fields",
    ])
    .await;
    assert_eq!(r.code, 0, "{}", r.err);
    let doc: Value = serde_json::from_str(&r.out).unwrap();
    let model = &doc[0]["metadata"];
    assert_eq!(model["resources"].as_array().unwrap().len(), 1);
    let enums: Vec<&str> = model["enum_types"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    assert_eq!(enums, ["StandardStatus"]);

    // Without --fields every enum type; --fields needs --resource
    let r = cli(&["discover", "--config", &conf, "--resource", "Property"]).await;
    let doc: Value = serde_json::from_str(&r.out).unwrap();
    assert_eq!(
        doc[0]["metadata"]["enum_types"].as_array().unwrap().len(),
        2
    );
    let r = cli(&["discover", "--config", &conf, "--fields"]).await;
    assert_eq!(r.code, 2);
}

#[tokio::test]
async fn status_and_history_print_json() {
    std::env::set_var("READ_TEST_TOKEN", "t");
    let s = server().await;
    let dir = TempDir::new("json");
    let conf = config(&dir, &s.uri(), "");
    let out = dir.s("out");

    let r = cli(&["status", "--out", &out, "--json"]).await;
    assert_eq!(r.code, 0, "{}", r.err);
    let doc: Value = serde_json::from_str(&r.out).unwrap();
    assert_eq!(doc["checkpoints"], json!([]));
    assert!(doc["last_run"].is_null());
    let r = cli(&["history", "--out", &out, "--json"]).await;
    assert_eq!((r.code, r.out.as_str()), (0, ""));

    let r = cli(&["sync", "--config", &conf, "--out", &out]).await;
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);

    let r = cli(&["status", "--out", &out, "--json"]).await;
    assert_eq!(r.code, 0, "{}", r.err);
    let doc: Value = serde_json::from_str(&r.out).unwrap();
    let cp = &doc["checkpoints"][0];
    assert_eq!(
        (cp["server"].as_str(), cp["resource"].as_str()),
        (Some("one"), Some("Property"))
    );
    assert!(cp["timestamp"].is_string());
    let run = &doc["last_run"];
    assert_eq!(run["failures"], 0);
    assert!(run["run_id"].is_string() && run["manifest"].is_string());
    assert_eq!(run["feeds"][0]["records"], TOTAL);
    assert_eq!(run["feeds"][0]["status"], "ok");

    let r = cli(&["history", "--out", &out, "--json"]).await;
    assert_eq!(r.code, 0, "{}", r.err);
    let lines: Vec<Value> = r
        .out
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["run_id"], run["run_id"]);
    assert_eq!(lines[0]["feeds"][0]["resource"], "Property");
    assert_eq!(lines[0]["feeds"][0]["records"], TOTAL);

    // The text forms still read the same facts
    let r = cli(&["history", "--out", &out]).await;
    assert!(
        r.out
            .contains(&format!("one/Property: {TOTAL} records, 0 deletes, ok")),
        "{}",
        r.out
    );
}
