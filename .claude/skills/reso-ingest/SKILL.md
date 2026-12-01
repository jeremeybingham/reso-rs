---
name: reso-ingest
description: Operate the reso-ingest command line - pull RESO Web API data (sync, backfill, media), look at a server's metadata, check feed status and run history, move or reset checkpoints, run the serve daemon, purge a server. Use when asked to pull, sync or backfill MLS/RESO data, onboard a RESO server, check how feeds are doing, or answer questions about a RESO server's resources and fields.
---

# Operating reso-ingest

`reso-ingest` pulls records from RESO Web API (OData) servers into NDJSON or Parquet files, keeps a checkpoint per
feed (one server + one resource) and writes a manifest per run. Every command reads the server list from
`--config` (a TOML file or a directory of them; example: `reso-ingest/servers.example.toml`). Run
`reso-ingest <command> --help` for every option; this file covers when to use what, and the rules.

Install: `cargo install reso-ingest` (add `--features parquet,s3` for Parquet or a bucket), or the container image
(`Dockerfile`). In this repository: `cargo run -q -p reso-ingest -- <command> ...`.

## Rules

1. **Never print, log or pass secrets.** The configuration names environment variables (`*_env`) or files (`*_file`);
   set those outside the transcript. Do not `cat` secret files or `env` dumps.
2. **MLS data is licensed and personal.** Do not print records to the transcript beyond what the question needs:
   prefer counts, field names and shapes; select few fields; show a handful of rows at most. Do not send records to
   other services.
3. **One writer per feed.** `sync`, `serve`, `reset`, `replay` and `purge` take a lease on each feed; a second one
   refuses. Before starting a write, run `status` (and check for a running `serve`); do not work around a lease.
4. **Ask the owner first** before: `purge --execute`; `sync --allow-mass-deletes`; `sync --start-over`, `reset` or
   `replay` (they cause a full or partial reload); a first full load or a `--backfill` (hours, and vendor rate limits);
   any `--media` download over a few hundred files; anything against a bucket that other workers use.
5. **Long runs** (a sync over a minute, any backfill) go to the background, with their output in a log file.
   `--backfill` prints `##progress` lines with time left.

## Commands

| Goal | Command |
|---|---|
| What does a server offer (resources, keys, fields, lookups) | `discover --config C --server S [--resource R]` (JSON) |
| Can these credentials read it; draft config block | `discover --config draft.toml --starter` |
| Pull new and changed records | `sync --config C [--server S] [--resource R] [--out DIR]` |
| Also detect deletes | `sync ... --deletes` (held when over `[server.deletes]` limits) |
| First load, or a large load with progress | `sync ... --backfill [--from T --to T]` |
| Download media files | `sync ... --media` (during the pull) or `media --config C` (afterwards) |
| Parquet output | `sync ... --format parquet [--partition]` (feature `parquet`) |
| Run on a schedule with health/metrics | `serve --config C [--listen 127.0.0.1:8080] [--ui]` |
| Checkpoints and the last run | `status [--out DIR]` |
| Past runs, newest first | `history [--server S] [--resource R] [--limit N]` |
| Pull again everything modified after a time | `replay --server S --resource R --after RFC3339` |
| Full reload of one feed | `reset --server S --resource R` |
| Licence ended: delete a server's data | `purge --server S` (dry run), then `--execute --by NAME` |

Defaults: output in `reso-out/`, state in `reso-out/state/`, media in `reso-out/media/`, access log in
`reso-out/audit/access.ndjson`. With `--s3-bucket` / `--gcs-bucket` (feature `s3`) state, data files and
manifests go to the bucket under `--s3-prefix`; bucket credentials come from the standard `AWS_*` / `GOOGLE_*`
variables.

Exit codes: `0` success; `1` a server or resource failed (named in the summary; `reset`: no checkpoint); `2` bad
usage or configuration; `3` interrupted (the next run continues from the checkpoint).

## Answering questions about a server

- Field names, types and lookup values: `discover` and read the JSON (it is large for vendor servers: filter it with
  `jq` to the resource and fields asked about rather than printing it).
- Counts, single records and ad-hoc queries have no command yet (issue #188). Until then do not write throwaway
  programs that hold credentials; tell the owner the question needs #188, or answer from data files already
  pulled (`duckdb` reads NDJSON and Parquet: `read_json_auto('reso-out/*.ndjson')`, and Hive-partitioned Parquet
  with `hive_partitioning = true`), following rule 2.

## Onboarding a server

1. Draft `name`, `base_url` and `[server.auth]` with secrets in `*_env` / `*_file`.
2. `discover --config draft.toml --starter`: checks each resource and prints an `include` list.
3. Set `[server.limits]` from the vendor's published limits (servers do not announce them), and `filter`,
   `deletes`, `media` as the vendor needs; known vendors are in `docs/COMPATIBILITY.md`.
4. First load with `sync --backfill --server NAME` (ask first, rule 4).
5. Add the server to the scheduled `sync` or to `serve`'s configuration directory (`serve` reloads on SIGHUP or
   `--reload-every`).

## When something is wrong

- A feed failed: `status`, then `history --server S --resource R`; the manifest named in `status` has the error.
- Alerts and their runbooks (stale feed, held deletes, schema change, throttling): `docs/OPERATIONS.md`.
- Deletes held over the limit: check the numbers with the owner, then one `sync --deletes --allow-mass-deletes`.
- Schema changed: the run's checks name the fields; compare with `discover` before changing the configuration.
