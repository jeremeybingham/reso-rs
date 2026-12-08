# Server compatibility

What has been run against which RESO Web API server, and what is known only from the vendor's public documentation.
A row moves to **verified** only after the checks in [#76](https://github.com/jeremeybingham/reso-rs/issues/76)
pass against that server; access is tracked in [#32](https://github.com/jeremeybingham/reso-rs/issues/32).

Status values:

- **verified**: the #76 checks were run against the server and passed (date and version given).
- **partly checked**: some of the #76 checks were run against the hosted server; the notes say what was not.
- **local only**: run against a copy of the server on this machine, not a hosted service.
- **docs only**: configuration taken from the vendor's public documentation; never run.
- **unknown**: nothing checked yet.

| Server | Status | Evidence | How to configure | Notes |
|---|---|---|---|---|
| RESO reference server (tools.reso.org, Data Dictionary 2.0 and 2.1) | local only | [#35](https://github.com/jeremeybingham/reso-rs/issues/35), 2026-11: full `sync`, repeat run, interrupted run resumed, changed and deleted records, `Media`; `live_reference_server` tests | Defaults; `type = "bearer"` with any token | No `/replication`, no `/Resource/$count`; `$top` cap 2000 |
| Bridge Interactive | unknown | Examples are written against its public `actris_ref` dataset, but none has been run (no credentials) | `dataset_id`; vendor mode `/replication` (`ReplicationQuery`) | `actris_ref` has no `$count`, `$apply`, `$expand` or replication |
| MLS Grid (API 2.0) | docs only | Public docs read 2026-11-24 ([link](https://docs.mlsgrid.com/api-documentation/api-version-2.0)) | `type = "bearer"`; `filter = "OriginatingSystemName eq '…'"`; `deletes = { flag_field = "MlgCanView" }`; `[server.limits]` 2/s, 7200/h, 40000/day, 4 GB/h; `sync --media` (single-use URLs, 1 h) | Media only by `$expand`; 5000 per page, 1000 with `$expand` |
| Trestle (CoreLogic) | docs only | Public docs read 2026-11-24 ([link](https://trestle-documentation.corelogic.com/web-api/)) | OAuth2 client credentials; deletes by key comparison (`--deletes`); `per_second = 3` keeps 180/min; `media` command | `$top` max 1000 (300000 key-only) |
| Spark (FBS) | partly checked | [#197](https://github.com/jeremeybingham/reso-rs/issues/197), 2026-12-08, demo access token (example data, no replication role), `main` after 0.4.0: `$metadata`, full `Property` and `Member` walks to NDJSON and Parquet matching `$count`, incremental and interrupted-and-resumed runs, `sync --media` of `Member` files. See [Spark](#spark-platform-demo-key) | `base_url = "https://sparkapi.com/Version/3/Reso/OData"`; `type = "bearer"`; `page_size = 25`; `Property`: `exclude = ["ExpirationDate"]`; `Member`, `Office`: `timestamp = "ModificationTimestamp"`; media by `expand = ["Media"]` and `sync --media` | `$top` max 25 on this key; no `Media` resource. Needs the fixes after 0.4.0 |
| Others (Paragon, Rapattoni, CoreLogic Matrix, ...) | unknown | | | |

## Spark Platform (demo key)

Checked 2026-12-08 with FBS's demo access token. A licensed key may behave differently.

- `Property` answers `503` to any request that includes `ExpirationDate`, and to every request for its media
  (`$expand=Media`, `Property('K')/Media`). `OpenHouse` answers `403`.
- `Member` and `Office` declare only their key in `$metadata` but send about 50 fields.
- `$count=true` and an absolute `@odata.nextLink` work. `$orderby=ModificationTimestamp,<Key>` is accepted; the
  tie-break filter by key is refused (`400`), so the client asks again by timestamp only. Timestamps are printed to the
  second, and a resumed or repeated run sends that second's records again.
- An expanded name in `$select` is refused (`400`).
- Media: only inside `Property`, `Member` and `Office` records. The `Member` records have no
  `MediaModificationTimestamp` or `ModificationTimestamp`, so a file counts as changed when its URL does. The file host
  (`cdn.photos.sparkplatform.com`) serves unsigned HTTPS URLs without the API token, sends `Content-Type`, `ETag` and
  `Last-Modified`, and answers `304`. Of the 5 files in the demo `Member` set, 2 downloaded and 3 gave `404`; those stay
  pending.
- The repository's `test_*` examples mostly fail here: they ask for `Property` without `$select` (`503`), or name
  fields and expansions this server does not have. `test_metadata` passes.

Not checked: OAuth2, the replication role, a `429`, deletes, signed or expiring media URLs, `serve` over hours, the
container image, a bucket sink, real volume.

When a server is checked, add the date, the `reso-client`/`reso-ingest` version or commit, the #76 sections run and
anything that differed from the standard, and link the issue comment with the full results. Do not commit a vendor's
`$metadata` or data without its permission.
