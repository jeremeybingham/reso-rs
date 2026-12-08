# Development guide

Reference for working on the code: the full module map, how to run the test servers, and test pitfalls met so far.
`AGENTS.md` holds the rules and everyday commands and points here; read the section a task needs.

## Module map


```
src/lib.rs          public API, re-exports, crate docs
src/client.rs       ResoClient, ClientConfig, HTTP operations
src/download.rs     Downloader, DownloadConfig, SendToken, DownloadTarget: file downloads with their own limits (Media files), to a path or streamed to a target
src/auth.rs         Auth, ClientCredentials, token fetch, cache and renewal (OAuth2 client credentials)
src/queries.rs      QueryBuilder, Query, ReplicationQueryBuilder
src/metadata.rs     Metadata model parsed from $metadata (roxmltree): entity sets, types, keys, properties, enums
src/paging.rs       Page, RawRecords (each record's JSON text, #162), record_fields (a few members without a parse), next-link reading (body, `next` and `Link` headers), relative resolution
src/replication.rs  ReplicationResponse, ReplicationQuery (Bridge `/replication`, vendor mode)
src/standard_replication.rs  StandardReplication, ReplicationRun (next_batch, next_batch_raw: text only), Checkpoint (RESO-standard, keyset on timestamp+key)
src/network.rs      NetworkOptions: proxy, extra CA certificates, User-Agent, connection pool (#91); used by the client and Downloader
src/retry.rs        RetryPolicy (backoff, Retry-After), RateLimit and its limiter (RateUsage), ClientStats counters, count_requests scopes
src/error.rs        ResoError and the Result alias
reso-ingest/        second workspace crate (published from 0.4.0; tests/ and LOADTEST.md stay out of the package); README.md documents the command
  src/config.rs     Config: multi-server TOML, secrets read from the variables (`*_env`) or files (`*_file`) named; server filter,
                    [server.resources.<Name>] (ResourceConfig), flag-field deletes (DeletesConfig), limits, media, network (NetworkConfig)
  src/secrets.rs    ClientHandle: a server's client, rebuilt when its secrets change; retry once after a 401 (#92)
  src/runner.rs     run_servers: one independent task per server, concurrency cap
  src/output.rs     RecordWriter (write_raw_batch: record text as sent, what sync uses), NdjsonWriter: tagged lines, size rotation, never overwrite; reserve_run_id (.run.<id>)
  src/parquet_out.rs  ParquetWriter typed from $metadata (`parquet` feature); `partitioned` = Hive folders source=/resource=/date= (#86)
  src/manifest.rs   RunManifest, pull_resource, sync_resource, sync_resource_media
  src/state.rs      StateStore: async key-value trait with conditional writes (state backends, #85; versioned writes and one-level list_dir, #162); FileStateStore
  src/sink.rs       FileSink (put_file, exists; list, get_file, delete for purge, #139), LocalDirSink: where finished data files go; list includes the source=… partition tree; writers take one with `with_sink` (#85, S3 in #107)
  src/s3.rs         S3Options, Provider, S3StateStore, S3FileSink, S3MediaStore: state, data and media files in an S3-compatible or GCS bucket via `object_store` (feature `s3`; `--s3-*` and `--gcs-bucket` options, #107, #130)
  src/audit.rs      AccessLog, AccessEntry: append-only `audit/access.ndjson`, one line per resource pull (#93); per-run copy to the sink
  src/purge.rs      plan_purge, execute_purge, PurgeRecord: `purge` of one server's files, media and state; record + SHA-256 in audit/ (#93); in a bucket too (#139)
  src/runs.rs       run id reservation in the state store (stale ones swept after 7 days), manifest delivery to the sink, `runs/last.json` for `status` (with a sink only)
  src/checkpoint.rs CheckpointStore: checkpoints, key sets (sorted lines, `.keys.ndjson`), event sequences, schema snapshots in a StateStore
  src/keyset.rs     ExternalSorter, diff: key sets at millions of keys, sorted in spilled chunks and diffed by merge (#87); stale scratch sweep (#134)
  src/serve.rs      Daemon, ServeOptions: `reso-ingest serve`, one task per feed (interval, jitter, backoff), axum endpoints
                    (/healthz, /readyz, /metrics, /status); each sync is `cli::sync_server_with` for one resource;
                    Daemon::reload applies a new Config (ReloadSummary: feeds added, removed, restarted, paused, resumed)
  src/serve/ui.rs   `serve --ui` status pages (/, /feed/{server}/{resource}, /runs; feature `ui`, #161): hand-written escaped HTML, last 20 runs per feed in memory
  src/shutdown.rs   Shutdown: a flag `sync` checks between pages; the binary sets it on SIGTERM/Ctrl-C (cli::watch_signals), exit code 3
  src/backfill.rs   BackfillWindow, BackfillEntry, ProgressWriter: `sync --backfill` (#88): progress lines, rate share, windows
  src/lease.rs      Lease: lock key per (server, resource) in the StateStore, expiry and renewal by conditional write;
                    `sync` skips a feed another process holds
  src/deletes.rs    reconcile_deletes, EventFeed, FlagDeleteWriter: delete events by key diff, EntityEvent or flag field;
                    DeleteLimits holds a mass delete back (`--allow-mass-deletes` releases it)
  src/media.rs      sync_media, page_pipeline, MediaIndex, MediaManifest, PageMedia, MediaWorkers: Media files from sync output (`media`) or per page (`sync --media`) with a worker pool; files named by SHA-256 (#89); index = snapshot + deltas (#149)
  src/media_store.rs  MediaStore, MediaUpload, LocalMediaStore, MediaRoot: where media files go (a directory; S3MediaStore in s3.rs)
  src/cli.rs, main.rs  the `reso-ingest` binary (sync, serve, media, discover [--starter|--fields], status, reset, replay, history, purge); run() takes writers so tests run in-process,
                    run_main() also installs the log subscriber
  src/cli/read.rs   read-only `query`, `count`, `get` (#188): one server's client, access-log line unless --no-audit
  src/logging.rs    LogFormat, log_subscriber: text or JSON log lines, RUST_LOG filter; run/server/resource spans
  src/metrics.rs    render_prometheus: freshness lag and per-run metrics as Prometheus text; render_media_prometheus (media counts); write_metrics_file; parse_rfc3339
  src/checks.rs     SchemaSnapshot ($metadata diff), CheckingWriter (repeated keys), count_warning; findings are warnings
  src/webhook.rs    run_summary, post_summary: the run-summary webhook (URL from `webhook_url_env`)
  src/error.rs      IngestError
  examples/loadtest.rs  load-test harness (#90): fake server with 1M records, faults, kill and resume; results in LOADTEST.md; LOADTEST_WRAP runs the sync child under a profiler; --sync-args for Parquet or a bucket, `incremental` times quiet runs (#162); --seed-records replays the reference seed's wide Property records (#163)
  monitoring/       example Grafana dashboard and Prometheus alert rules (a test checks they use only exported metrics)
  servers.example.toml, tests/ (s3_tests.rs for the S3 state store, a `sync`/`status` run, a `purge` in the bucket, a killed sync resumed by a fresh worker and two `serve` workers sharing a bucket and `sync --media` into a bucket with its purge, against an in-process fake; s3_live.rs against a real server when RESO_S3_TEST_* or RESO_GCS_TEST_BUCKET is set (with `--features s3,parquet` also a partitioned `sync` and `purge`); wiremock servers, CLI run in-process; sync_media_tests.rs for sync --media; media_scale_tests.rs for many media records, dedupe and a slow file host (#89);
                    log_json.rs for JSON log lines, own binary; run_main.rs for the log format and global subscriber of run_main, own binary; metrics_tests.rs for metrics files; checks_tests.rs for run checks and the webhook; audit_tests.rs for the access log; purge_tests.rs for purge; lease_tests.rs for held feeds; backfill_tests.rs for sync --backfill; select_tests.rs for per-resource select/exclude (#198); manifest_times_tests.rs for the manifest start and finish times; state_tests.rs for state on a non-file backend; shutdown_tests.rs for a stop in the middle of a run; serve_tests.rs for the daemon and its reload; ops_tests.rs for config directories, paused feeds, reset/replay/history and onboarding (#94); read_tests.rs for query/count/get, discover --fields and status/history --json (#188);
                    secret_rotation.rs for rotated secret files and no secrets in logs, own binary)
tests/              queries_tests.rs (URL building), client_http_tests.rs (wiremock servers),
                    paging_tests.rs (wiremock multi-page walks),
                    standard_replication_tests.rs (fake RESO server: ties, caps, ignored $orderby), auth_tests.rs (token endpoint, 401 retry),
                    download_tests.rs (conditional GET, .part files, retries, token scope),
                    retry_tests.rs (retries, Retry-After, counters; limiter timing is in src/retry.rs with a paused clock),
                    network_tests.rs (User-Agent, a small forward proxy, HTTPS with the test CA in fixtures/tls, pool; #[serial]),
                    auth_logs.rs (no secrets in tracing output; own binary),
                    live_reference_server.rs (`#[ignore]`, needs RESO_LIVE_URL)
Dockerfile          reso-ingest image: static musl binary on scratch, `parquet` and `s3` features, CA bundle for S3 (CI: .github/workflows/container.yml)
.github/workflows/release.yml  on a signed `v*` tag: SBOMs, image to GHCR signed with cosign keyless + SBOM attestation + provenance, draft release (#158)
scripts/profile.sh  timed + callgrind run of one load-test scenario (#162), `profiling` Cargo profile; results in docs/PERFORMANCE.md
scripts/sbom.sh     CycloneDX SBOMs of both crates and the image (cargo-cyclonedx), used by release.yml
deploy/             kubernetes/ (ConfigMap+Secret+PVC, CronJob for sync, Deployment+Service for serve), systemd/ unit,
                    observability/ (Prometheus + Grafana kit for serve, #161: setup.sh native or compose.yaml; a test checks its metric names and runbooks)
examples/           test_*.rs feature demos, analyze_*.rs real-data analysis
```

## RESO reference server

RESO's reference server (tools.reso.org, run locally with Docker from `reso-tools/src/reso-reference-server`; findings in
issue #35): Data Dictionary 2.0 by default (2.1 via `METADATA_PATH`), 948 seed records, reads need no token. Supports
`$filter`, `$orderby`, `$select`, `$top` (cap 2000), `$skip`, `$count=true`, `$expand`, and an absolute
`@odata.nextLink` in the body (`$skip` paging, default page 100). No `/replication`, no `/Resource/$count`
(`execute_count` uses `$count=true&$top=1`), no `has` on multi-value fields. Unknown resources return an HTML 404;
unknown `$select`/`$orderby` fields are ignored. Its mock `POST /oauth/token` accepts any credentials. Version 0.9.0
sorts by key last, so its paging is stable. Never commit its `$metadata`, seed data or responses (RESO licence); tests
use invented data.

- Live tests: `RESO_LIVE_URL=http://localhost:8080 cargo test --test live_reference_server -- --ignored`.
- Examples against it: `RESO_BASE_URL=http://localhost:8080 RESO_TOKEN=dummy cargo run --example ...` (no `.env`).
- Stop it with `docker compose --profile sqlite down` in that folder.
- Enum-type mode, without touching :8080:
  `docker run -d --name reso-enumcheck -p 8081:8080 -e DB_BACKEND=sqlite -e ENUM_MODE=enum-type -e ENTITY_EVENT=true
  -e METADATA_PATH=./server-metadata.json -e PORT=8080 -e SQLITE_DB_PATH=/tmp/check.db reso-reference-server-server-sqlite:latest`,
  then `docker rm -f reso-enumcheck`. Seeding fails in that mode (`no such table: Lookup`); writes need
  `Authorization: Bearer admin-token`. It declares 14 entity sets (13 in enum-type mode).
- tools.reso.org guides (read 2026-11-24): the Data Dictionary certification run replicates by timestamp-desc `$top`,
  by nextLink and by a modified-since window; lookup entries carry the `LegacyODataValue` and `StandardName`
  annotations.
- Comparing `$metadata` parsers: copy `reso-tools/src/reso-metadata-utils` to a scratch folder,
  `npm install && npx tsc`, dump `parseCsdlXml` and `Metadata::parse` to JSON for the same document and diff.
  `dd-2.1.json` is in `reso-common/reference-metadata/`.

## Vendor notes (read 2026-11-24)

- MLS Grid (https://docs.mlsgrid.com/api-documentation/api-version-2.0): required `OriginatingSystemName` filter, Media
  only via `$expand`, 5000 per page or 1000 with expand, `MlgCanView` deletes, 2 requests/s, 7200/h, 40000/day, 4 GB/h;
  media URLs are single-use and expire in 1 h.
- Trestle (https://trestle-documentation.corelogic.com/web-api/): Media top-level, max `$top` 1000 or 300000 key-only,
  deletes by key reconciliation, 7200/h and 180/min.

## S3, GCS and Kubernetes test setups

**Local S3 (RustFS; MinIO no longer publishes binaries or images):**

```sh
docker run -d --name reso-s3test -p 9100:9000 -v reso-s3data:/data \
  -e RUSTFS_ACCESS_KEY=testkey -e RUSTFS_SECRET_KEY=testsecret123 rustfs/rustfs:latest /data
# create the bucket; repeat until 200 (503 while starting; with the kept volume it already exists)
curl -X PUT --aws-sigv4 "aws:amz:us-east-1:s3" --user testkey:testsecret123 http://localhost:9100/reso-test
RESO_S3_TEST_ENDPOINT=http://localhost:9100 RESO_S3_TEST_BUCKET=reso-test AWS_ACCESS_KEY_ID=testkey \
  AWS_SECRET_ACCESS_KEY=testsecret123 cargo test -p reso-ingest --features s3 --test s3_live
```

A bind-mounted data folder is root-owned (remove it with
`docker run --rm -u 0 -v /tmp:/t --entrypoint rm rustfs/rustfs:latest -rf /t/rustfs-data`); a stale one makes RustFS
exit with `File access denied`, hence the named volume.

**Real buckets:** `s3_live` against AWS takes about 12 s (`--features s3,parquet` adds a partitioned `sync` and `purge`);
GCS works the same with `GOOGLE_SERVICE_ACCOUNT=<key.json> RESO_GCS_TEST_BUCKET=<bucket>`. Variables are listed in
`reso-ingest/README.md`. Load the keys in a fresh subshell (`(set -a; . FILE; set +a; cargo test ...)`). Raw precondition
probes: `curl --aws-sigv4 "aws:amz:REGION:s3" --user KEY:SECRET -H 'If-None-Match: *' ...`. Key files made on Windows
can carry CRLF line endings (`grep -c $'\r'`, then `dos2unix`).

- The image runs as uid 65532: run it with `-u $(id -u):$(id -g)` and a mounted `--out` so a mode-600 key is readable;
  files it writes to bind mounts are owned by 65532 (remove with `docker run -u 0 ... rm`).
- Kill tests: kill the binary's pid (a script that `exec`s it), not a shell function's subshell. The lease wait is
  5 min (fixed `LEASE_TTL`). S3 checkpoints advance only when a file closes, so use `concurrency = 1` to kill between
  resources. `serve` writes no per-sync manifest to the staging folder; read sync intervals from `--log-format json`
  (`run_id` span plus "resource synced"/"feed skipped"). Never `pkill -f` a pattern that is in the same command line.
- Kubernetes (kind): `kind create cluster --name reso` (about 1 min), `kind load docker-image reso-ingest:dev --name reso`,
  set the manifests' image to `reso-ingest:dev`. Pods reach a reference server on the host at the kind network gateway
  (`docker network inspect kind`).

## Test pitfalls

- wiremock pools servers: a dropped `MockServer`'s port is reused by another test, so use `127.0.0.1:1` for a refused
  connection. `header()` matchers split values on commas (check `If-Modified-Since` via `received_requests`);
  `set_body_string` forces `text/plain`, use `set_body_raw(bytes, ctype)` for other types.
- Paused-clock tests (`start_paused`) are safe only for code with no real I/O (the limiter unit tests); with wiremock the
  idle runtime auto-advances time and fires reqwest timeouts, so retry and pacing tests use real time.
- Log capture: a scoped tracing subscriber races other test threads and does not reach `run_servers`' tasks, so
  log-capture tests have their own binary with a global subscriber installed once via a `OnceLock`
  (`tests/auth_logs.rs`, `reso-ingest/tests/log_json.rs`, `secret_rotation.rs`). reqwest error text includes the full
  URL; use `e.without_url()` where URLs may be signed.
- Raw-socket faults in client tests: `reso-client`'s tokio has no `net` feature; use a std `TcpListener` on a thread
  (`cut_body_server` in `tests/retry_tests.rs`).
- `network_tests.rs` tests are all `#[serial]`: one sets `HTTP_PROXY`, which reqwest reads when a client is built.
- S3 CLI tests in `s3_tests.rs` need `#[tokio::test(flavor = "multi_thread")]` (`S3FileSink` uses `block_in_place`).
  `bucket_lines` skips `p/data/access.*` (access-log copies, named `access.<sanitized id>.ndjson`, so a purge id's dots
  become `_`); filter new non-data objects there too. `fake_s3_counted` logs `METHOD /bkt/key?query` with URL-encoded
  keys (`@` is `%40`); its ListObjectsV2 honours `delimiter=%2F`.
- A fake a `sync` runs against must give increasing `ModificationTimestamp`s and answer the follow-up
  `$filter=ModificationTimestamp gt ...` request (empty is fine), or the sync fails with a replication order error.
- clap debug asserts fire only with `--features s3`: a subcommand that flattens `StorageArgs` needs a `state` arg (the
  bucket options `conflicts_with = "state"`), so test new commands with that feature on.
- rustfmt gives up on very long `async { }` blocks: indent them by hand.
- Rebasing over a PR that appended tests at the same spot can drop a shared closing `}`: check the merged region compiles.
- README Rust snippets are not doc-tested: paste them into a throwaway `examples/zz_*.rs`, `cargo check --example`, delete it.
- Parquet output can be read with DuckDB:
  `read_parquet('out/source=*/resource=R/date=*/*.parquet', hive_partitioning = true)`.

## Other checks

- **Flake hunting:** run a test binary four at a time for load, e.g.
  `run() { cargo test -q -p reso-ingest --features s3,parquet --test s3_tests 2>&1 | grep "panicked at"; }; for r in $(seq 1 10); do { run & run & run & run & wait; }; done`.
- **Coverage:** `cargo llvm-cov -p reso-ingest --features s3 --test X --text --output-path /tmp/cov.txt`; delete
  `target/llvm-cov-target` (about 1.6 GB) after. Codecov's public API gives per-file and per-line misses:
  `https://api.codecov.io/api/v2/github/jeremeybingham/repos/reso_client/file_report/<path>?ref=main`
  (Codecov still files it as `reso_client`; `.line_coverage[] | select(.[1]==1)` = missed lines). CI measures with `cargo llvm-cov`: doctests are not counted, and
  `tracing` macro arguments count only with a subscriber.
- **MSRV locally:** `CARGO_RESOLVER_INCOMPATIBLE_RUST_VERSIONS=fallback cargo +1.87.0 update && cargo +1.87.0 check -p reso-client --all-features`
  (then 1.89 for `reso-ingest` with `--all-targets`); restore `Cargo.lock` after (`git checkout Cargo.lock`). Tests need 1.88 (wiremock). If stable `cargo semver-checks` is too old, use `cargo +nightly semver-checks -p reso-client --baseline-version <last>`.
- **Audit:** `cargo audit` reads `.cargo/audit.toml`; run `cargo update` first, as a local `Cargo.lock` goes stale
  (CI resolves fresh).
- **Load tests:** `cargo run --release -p reso-ingest --example loadtest -- --records 1000000` (about 1 min, about 760 MB
  per scenario under `target/loadtest/`, `--keep` keeps it). `--scenario deletes` times the key comparison alone (10M keys:
  about 50 s, 0.5 GB scratch); `--scenario media-index` writes 1.3 GB, so give it `--workdir /dev/shm/...`. Add rows to
  `reso-ingest/LOADTEST.md`, never replace old ones. Profiling is in `docs/PERFORMANCE.md`.
- **Containers on GHCR:** verify with a throwaway `DOCKER_CONFIG` and `gh auth token | docker login ghcr.io`; commands in
  `docs/STABILITY.md`, "Checking a release". `workflow_dispatch` works only once a workflow is on `main`.
- If `gh pr create` or `gh issue create` hit GraphQL errors, retry through `gh api repos/jeremeybingham/reso-rs/pulls -f ...`.
  Issue bodies keep hard line breaks: unwrap paragraphs before `--body-file`.
- **Observability kit live run** (`deploy/observability`, #161): `setup.sh install` (about 2.3 GB), then
  `serve --listen 127.0.0.1:9090 --ui` with any bearer token and one missing resource to fire `ResoFeedFailing` (about
  7 min at a 1 min interval). Prometheus is on 9190 (9090 is `serve`), Grafana on 3000; panel queries through Grafana
  `POST /api/ds/query` with `-u admin:admin`. Reload `serve` with `kill -HUP $(pgrep -x reso-ingest)` (`pgrep -f` can
  match the calling shell). `serve` never sets `manifest.finished_at`; use the `feed_` last-success metric.
- **SBOMs:** `cargo-cyclonedx` writes one file per workspace member whatever `--manifest-path` says; workflows are
  linted with `actionlint`.
