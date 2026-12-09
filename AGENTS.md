# AGENTS.md

Guidance for AI coding agents and people working in this repository (tool-neutral).

This repository is an **ingest layer** for RESO Web API servers (OData 4.0), in two Rust crates:

- `reso-client` (crates.io, pre-1.0; 0.4.0 published): a client for one server: queries, standard paging and replication,
  bearer token or OAuth2 client credentials, retries and rate limits, a parsed `$metadata` model, file downloads
  (`Downloader`) with their own limits.
- `reso-ingest` (`reso-ingest/`, first published at 0.4.0; it shares `reso-client`'s version numbers): pulls every resource from many servers into tagged NDJSON or Parquet
  files, incrementally and resumably, with delete detection, and downloads the files of `Media` records; library plus
  the `reso-ingest` command.

Records are handed over **raw**, tagged with their source. The crates do **not** de-duplicate across MLSs, map local
fields, enforce data-licence or display rules, or choose a database; `reso-ingest` does keep an append-only access log
and can purge one source's files, media and state when its licence ends (#93). The plan to 1.0 is the release tracker
#179 (patch releases `0.4.1` and `0.4.2`, then milestone `0.5.0`: checked against a licensed feed, #32/#76); open work is under "What's next" in `README.md`.

## Finding things

| You want | Go to |
|---|---|
| What the crates do, limits, quick start, configuration, what's next | `README.md` |
| The ingest command: configuration, output format, deletes, media files, Parquet | `reso-ingest/README.md` |
| The plan and open owner decisions | Release tracker #179, milestones `0.4.1`, `0.4.2` and `0.5.0` |
| What to check on a real server, and what may change | GitHub issue #76 (access: #32) |
| API reference (every method, type and example) | rustdoc: `cargo doc --open`, or docs.rs/reso-client and docs.rs/reso-ingest |
| Runnable examples (written against Bridge's `actris_ref`) | `examples/` |
| Version history | `CHANGELOG.md` |
| Which vendor servers are checked | `docs/COMPATIBILITY.md` |
| 1.0 plan, MSRV and deprecation policy, release checklist, release artifacts and how to check them | `docs/STABILITY.md` |
| Profiling: how to run it, baseline results and leads (#162) | `docs/PERFORMANCE.md`, `scripts/profile.sh` |
| Full module map, reference server, S3/GCS test setups, test pitfalls, coverage and MSRV checks | `docs/DEVELOPMENT.md` |
| Deployment guide, alert runbooks, support statement | `docs/OPERATIONS.md` (each alert's `runbook_url` points at its section; a test checks they match) |
| Vulnerability reports, supply-chain checks | `SECURITY.md`, `deny.toml` (cargo-deny), `.cargo/audit.toml` |
| Agent skill for operating the `reso-ingest` command (keep in step with the commands) | `.claude/skills/reso-ingest/SKILL.md` |
| How the project was built with Claude (background only) | `dev_summary.md` |
| Current state and next step (local, git-ignored) | `SESSION.md` |

## Build and test

```sh
cargo fmt && cargo clippy -- -D warnings   # required before every commit
cargo test                                 # unit, integration (wiremock) and doc tests; no network or credentials needed
cargo doc --no-deps                        # public items must have doc comments
RUSTDOCFLAGS=-Dwarnings cargo doc --no-deps -p reso-ingest --features parquet,s3   # what docs.rs builds
cargo deny --workspace --all-features check   # licences, sources, advisories (CI job "Supply chain")
cargo semver-checks -p reso-client         # API changes against the last release (CI job "Semver checks")
cargo run --example test_connectivity      # examples need a .env (see example.env); none exists on this machine
```

## Rules that must hold

- **Resource-agnostic.** Resource and field names are strings and records are raw `serde_json::Value`; do not add typed
  Property/Member structs. This keeps the crate working with any server schema, including Data Dictionary 2.1 (see the
  README section of that name).
- **Raw in, raw out.** The crate never transforms, maps or drops record fields; it may only add source tags (server,
  resource, fetch time, run id) around a record.
- **Standard first, vendor second.** RESO-standard behaviour (`ModificationTimestamp` replication, `@odata.nextLink` in
  the body) is the default; vendor behaviour (Bridge `/replication`, `dataset_id` path segment) is a clearly named mode.
- **Tests are offline.** Mock servers (wiremock) only; CI never touches a network. No real server credentials are
  available, so behaviour against real servers is unconfirmed until #32 is resolved: say so in PRs.
- **Secrets.** Bearer tokens and client secrets are never logged, printed or committed (`.env` is git-ignored); debug
  output redacts them.
- **Library code** returns `Result<T, ResoError>` (all errors in `src/error.rs`), never `unwrap()`/`expect()`, logs
  through `tracing` rather than `println!`, and avoids glob imports. Examples may unwrap.
- **Public API.** Every public item has a `///` doc comment, with an example where useful. Breaking changes are allowed
  before 1.0 but are recorded in `CHANGELOG.md` with a version bump.
- **No new dependencies without discussion.** Keep `reso-client` lean (its XML parser is `roxmltree`; OAuth2 and rate
  limiting are hand-written; its only test-only TLS crate is `rustls`, already in the tree via reqwest); heavier ones belong in `reso-ingest` (`clap`, `toml`, `tracing-subscriber`, `reqwest` for the webhook, `axum` for `serve`, `sha2` for purge records, `object_store` (`aws` and `gcp`) behind the `s3` feature, and
  `arrow`/`parquet` behind the `parquet` feature, `mimalloc` behind the default `mimalloc` feature; the default `ui` feature adds no crate).
- Every bug fixed gets a regression test. Docs change in the same commit as the behaviour they describe.

## Where things are

One line per area; the full module map (every file, every test binary) is in `docs/DEVELOPMENT.md`.

```
src/                reso-client: client.rs (ResoClient), queries.rs, metadata.rs, paging.rs, standard_replication.rs,
                    replication.rs (Bridge mode), auth.rs, download.rs, network.rs, retry.rs, error.rs (ResoError)
reso-ingest/src/    the ingest crate and `reso-ingest` binary: config, secrets, runner, manifest, output, parquet_out, state,
                    sink, s3, checkpoint, keyset, deletes, backfill, lease, runs, media, media_store, serve (+ serve/ui.rs),
                    shutdown, audit, purge, logging, metrics, checks, webhook, cli.rs (+ cli/read.rs), error
reso-ingest/tests/  integration tests (wiremock, in-process CLI, fake S3); log-capture tests are separate binaries
reso-ingest/examples/loadtest.rs  load-test harness; results in reso-ingest/LOADTEST.md
tests/              reso-client integration tests (wiremock; live_reference_server.rs is #[ignore])
deploy/, Dockerfile kubernetes, systemd, observability kit; static musl image on scratch
scripts/            profile.sh (docs/PERFORMANCE.md), sbom.sh (release.yml)
examples/           test_*.rs feature demos, analyze_*.rs real-data analysis
```

Conventions: builders return `Self` for chaining; types PascalCase, functions snake_case; imports grouped std, external,
internal; unit tests in the same file (`#[cfg(test)]`), integration tests in `tests/`.

## Common changes

- **New query option:** method on `QueryBuilder` and a field on `Query` (`src/queries.rs`); emit it in
  `to_odata_string()`; unit tests there, integration tests in `tests/queries_tests.rs`; doc example; an example file if
  it is a major feature.
- **New error variant:** add to `ResoError` (`src/error.rs`), handle it in `src/client.rs` where needed, test it.
- **Release:** follow the checklist in `docs/STABILITY.md` (bump, changelog, checks, semver and deny, tag, `cargo
  publish`). Releasing and publishing are the owner's call.
- **New alert rule:** add a `runbook_url` and a `### AlertName` section in `docs/OPERATIONS.md`.
- **Raising the MSRV:** `rust-version` in the crate's `Cargo.toml`, the MSRV matrix in `.github/workflows/ci.yml` and
  `docs/STABILITY.md` together.

## Server notes

The RESO reference dataset `actris_ref` does not support `$count`, `$apply`, `$expand` or replication (authorization).
Mark such features as server-dependent in docs. OData 4.0 is the source of truth for query syntax; the RESO Web API
builds on it (https://www.reso.org/reso-web-api/, https://www.odata.org/documentation/). RESO's reference server runs
locally for live tests: what it supports, how to run it and vendor limits are in `docs/DEVELOPMENT.md`. Never commit its
`$metadata`, seed data or responses (RESO licence); tests use invented data.
