# Stability and the 1.0 plan

This page says what users of `reso-client` and `reso-ingest` can rely on now, what 1.0 will promise, and what has to
happen first. Releasing and publishing stay the owner's call.

## Now (0.x)

- `reso-client` follows Cargo's semver rules for 0.x: a **minor** bump (0.3 → 0.4) may break the API, a **patch** bump
  may not. Every breaking change is marked "breaking" in [`CHANGELOG.md`](../CHANGELOG.md).
- `reso-ingest` is first published at 0.4.0, with the same version as `reso-client` (#178); the two share version
  numbers from then on. It ships marked as not yet run against a vendor server; the #76 pass may change it in 0.5.0. Patch releases
  (0.4.1, 0.4.2) carry fixes from demo and reference-dataset passes without breaking `reso-client`.
  Before 1.0 its command-line options, configuration file, output layout and metrics may change in a minor release;
  changes are recorded in the changelog, and renamed options and settings follow the deprecation policy below.
- `reso-ingest`'s **library API** is not covered by `cargo semver-checks` before 1.0 and may change in any minor
  release without a deprecation; it exists for the binary. Its command line and configuration file are what users
  rely on, and they follow the deprecation policy.
- `Cargo.lock` is committed, so `cargo install --locked reso-ingest` builds with the dependency versions CI tested.
- CI runs `cargo semver-checks` on `reso-client` against the last release on crates.io. While the version in
  `Cargo.toml` is still the released one, the job reports breaking changes without failing (they are expected before
  the next minor release); once `Cargo.toml` is bumped for a release, it fails on any change that version does not allow.

## What 1.0 will promise

**`reso-client`** (the published library):

- The public API in rustdoc: `ResoClient`, `ClientConfig`, `Auth`, `QueryBuilder`/`Query`, `StandardReplication` and
  `Checkpoint`, `Metadata`, `Downloader`, `RetryPolicy`/`RateLimit`, `NetworkOptions`, `ResoError`. No breaking change
  without a 2.0.
- `ResoError` and other enums stay `#[non_exhaustive]`: new variants are not breaking.
- Records stay raw `serde_json::Value` (see the rules in [`AGENTS.md`](../AGENTS.md)).
- `Checkpoint`'s serialized form: a checkpoint written by any 1.x reads in every later 1.x.
- Not covered: log message text, `Debug` output, and the exact URLs built (servers see the same query; spacing and
  parameter order may change).

**`reso-ingest`** (published from 0.4.0; whether it reaches 1.0 together with `reso-client` is decided then):

- The configuration file: a 1.x configuration loads in every later 1.x; a setting is deprecated with a warning for at
  least one minor release before it is removed in 2.0.
- The output: NDJSON line fields and Parquet columns (added columns are not breaking), file names, manifests, the state
  layout (checkpoints, key sets, media index) and the access log. A later 1.x reads the state of an earlier one.
- Exit codes, metric names and labels, the `serve` endpoints and the webhook summary fields (new fields are not
  breaking).
- Not covered: log text, progress lines, the library API of `reso-ingest` (it is for the binary; it may stay 0.x).

## The 1.0 surface of `reso-client`

Reviewed in [#157](https://github.com/jeremeybingham/reso-rs/issues/157). Every type below is reachable from the
crate root and from its module (`reso_client::Page` and `reso_client::paging::Page` are the same item).

| Module | Public items | Can grow without a break |
|---|---|---|
| `client` | `ResoClient`, `ClientConfig` | `ClientConfig` is `#[non_exhaustive]` (build with `new`, `with_auth`, `from_env`, `with_*`) |
| `auth` | `Auth`, `ClientCredentials`, `CredentialTransport` | all three `#[non_exhaustive]` |
| `queries` | `QueryBuilder`, `Query`, `ReplicationQueryBuilder`, `ReplicationQuery` | private fields; built by the builders |
| `paging` | `Page`, `RawRecords`, `record_fields`, `parse_link_header` | `Page` `#[non_exhaustive]`; `RawRecords` has private fields (`from_texts`, `iter`, `values`, `field`); `record_fields` returns `serde_json::value::RawValue`s, so serde_json's `raw_value` feature is part of the API |
| `replication` | `ReplicationResponse` (Bridge vendor mode) | `#[non_exhaustive]`; `ReplicationResponse::new` |
| `standard_replication` | `StandardReplication`, `ReplicationRun`, `Checkpoint` | `StandardReplication` and `ReplicationRun` have private fields; `Checkpoint` `#[non_exhaustive]` (`new`, `at`) |
| `metadata` | `Metadata`, `EntitySet`, `EntityType`, `Property`, `NavigationProperty`, `EnumType`, `EnumMember` | all `#[non_exhaustive]`; built by `Metadata::parse` |
| `download` | `Downloader`, `DownloadConfig`, `DownloadTarget` (trait), `SendToken`, `Validators`, `SavedFile`, `DownloadOutcome` | all but `DownloadOutcome` `#[non_exhaustive]`; `DownloadOutcome` stays exhaustive so callers can match both cases |
| `network` | `NetworkOptions`, `DEFAULT_USER_AGENT`, `redact_proxy` | `NetworkOptions` `#[non_exhaustive]` (`default`, `with_*`) |
| `retry` | `RetryPolicy`, `RateLimit`, `RateUsage`, `WindowUsage`, `ClientStats`, `count_requests` | all structs `#[non_exhaustive]` |
| `error` | `ResoError`, `Result` | `ResoError` `#[non_exhaustive]` (new variants); the fields of its struct variants (`message`, `status_code`) are fixed for 1.x |
| root | `JsonValue` (= `serde_json::Value`) | kept: records are `serde_json::Value`, so serde_json 1.x is part of the API either way |

Rules for adding to it: a new public struct with public fields that may grow is `#[non_exhaustive]` and comes with a
constructor or builder; a new public enum is `#[non_exhaustive]` unless callers must match every case; anything else
stays `pub(crate)`. `DownloadTarget` gets no new required methods in 1.x (a new method needs a default body).

## MSRV policy

- `reso-client`: Rust **1.87**, the `rust-version` in `Cargo.toml`. CI checks it with that toolchain, resolving
  dependencies with `CARGO_RESOLVER_INCOMPATIBLE_RUST_VERSIONS=fallback` (the newest versions that still support it).
  Raising the MSRV is allowed in a minor release, is listed in the changelog, and keeps at least the last six months of
  stable Rust (about four releases) supported.
- `reso-ingest`: the `rust-version` in its `Cargo.toml` (1.89, set by its dependencies: `crc-fast` under
  `object_store`; arrow and parquet need 1.88). As a binary built from source or used as the container image, it follows its
  dependencies; CI checks the same number.
- The container image is built with the toolchain named in the `Dockerfile`; from 0.4.1 it is published to GHCR
  ([Release artifacts](#release-artifacts)).

## Deprecation policy

- Deprecate before removing: mark the item `#[deprecated(since = "x.y.z", note = "use … instead")]`, keep it working,
  and say so in the changelog's "Deprecated" section. Remove it in the next breaking release at the earliest (before
  1.0: the next minor; after: 2.0).
- For `reso-ingest` options and settings: keep the old name working with a `warn` log line naming the new one.

## Before 1.0 (to do)

The release plan is the tracker [#179](https://github.com/jeremeybingham/reso-rs/issues/179) (owner, 2026-11-26):

1. ~~API review ([#157](https://github.com/jeremeybingham/reso-rs/issues/157))~~: done; the result is
   [the 1.0 surface](#the-10-surface-of-reso-client) above. It ships in 0.4.0.
2. ~~**0.4.0**~~: released 2026-11-26, before any vendor server was available and marked as not yet checked against
   one: `reso-client` 0.4.0 and the first `reso-ingest` publish. Unsigned tag; no container image on a registry.
3. **0.4.1** (milestone `0.4.1`, #210): what was merged since 0.4.0: the Spark Platform demo fixes (#197), the
   read-only commands (#188), realistic load fixtures (#163), and the first release with release artifacts: SBOM,
   signed tag and a signed container image ([#158](https://github.com/jeremeybingham/reso-rs/issues/158), see
   [Release artifacts](#release-artifacts)).
4. **0.4.2** (milestone `0.4.2`): a pass against Bridge Interactive's `actris_ref` dataset (#211) and its fixes. A
   patch release, so a fix that breaks `reso-client` waits for 0.5.0.
5. **0.5.0** (milestone `0.5.0`): the rest of the #76 pass against a licensed vendor feed (#32), its fixes, and a
   "verified" row in the compatibility table ([`COMPATIBILITY.md`](COMPATIBILITY.md)). The largest likely API change
   is a replication mode without the two-field `$orderby` (#76, section 3).
6. After 0.5.0, at least one more minor release used in production with no breaking change needed, before tagging
   1.0.

## Release checklist

1. `git fetch origin`; on an up-to-date `main`.
2. Bump `version` in `Cargo.toml` and in `reso-ingest/Cargo.toml`, together with its `reso-client` dependency's
   `version` (the crates share version numbers), and move the changelog's "Unreleased" section under the new version
   (`## [X.Y.Z] - date`, with its compare link at the bottom). Check that the README's install line and status table
   name the new version.
3. `cargo fmt --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`,
   `cargo test --workspace --all-features`, `cargo doc --no-deps --all-features`.
4. `cargo semver-checks -p reso-client` passes for the new version; `cargo deny --workspace --all-features check`
   passes; the MSRV job is green.
5. `cargo package --workspace` builds both packages from their `.crate` files (it resolves `reso-client` from the
   workspace, so it works before the client is on crates.io); check `cargo package -p reso-ingest --list` ships no
   test data, `local-data/` or secrets.
6. Tag with a signed tag, `git tag -s vX.Y.Z -m "reso-client and reso-ingest X.Y.Z"` (an SSH key registered on
   GitHub as a signing key; `git tag -v vX.Y.Z` checks it locally), and push the tag. The tag starts
   `.github/workflows/release.yml`, which refuses an unsigned or lightweight tag and a tag that does not match the
   crate version, then writes the SBOMs, publishes and signs the image and drafts the GitHub release (see
   [Release artifacts](#release-artifacts)). A trial of the workflow is a run by hand (Actions, "Release", "Run
   workflow"): image tag `test-<commit>`, no release.
7. Check the workflow passed and the draft release holds the three SBOMs; run the checks in
   [Checking a release](#checking-a-release); publish the draft.
8. Publish in order: `cargo publish -p reso-client` first; once that version shows on crates.io,
   `cargo publish --dry-run -p reso-ingest`, then `cargo publish -p reso-ingest`.
9. Check that docs.rs built both crates (`reso-ingest` with its `parquet` and `s3` features, set in its
   `[package.metadata.docs.rs]`).

## Release artifacts

From 0.4.1 (#158), a `vX.Y.Z` tag produces:

- **SBOMs** (CycloneDX 1.6 JSON, written by `scripts/sbom.sh` with `cargo-cyclonedx`), attached to the GitHub release:
  `reso-client-X.Y.Z.cdx.json` and `reso-ingest-X.Y.Z.cdx.json` (all features, every target: what a crates.io user
  may build) and `reso-ingest-image-X.Y.Z.cdx.json` (what the image holds: `parquet`, `s3` and the default features,
  musl, no build dependencies). Each file has build provenance from GitHub.
- **The image** `ghcr.io/jeremeybingham/reso-ingest:X.Y.Z` (also `X.Y` and `latest`; a pre-release such as
  `0.5.0-rc.1` gets only its own tag), signed with cosign keyless (the release workflow's GitHub identity, recorded in
  Sigstore's public log), with its SBOM as a signed CycloneDX attestation and GitHub build provenance.
- **A signed tag**: SSH-signed, shown as "Verified" on GitHub.

The crates on crates.io are published by hand (step 8 above); crates.io does not hold signatures.

### Checking a release

```sh
# The tag
git fetch --tags && git tag -v vX.Y.Z      # needs gpg.ssh.allowedSignersFile listing the signing key
gh api repos/jeremeybingham/reso-rs/git/ref/tags/vX.Y.Z --jq .object.sha \
  | xargs -I{} gh api repos/jeremeybingham/reso-rs/git/tags/{} --jq .verification.verified   # true

# The image: signature, SBOM attestation, provenance
IMAGE=ghcr.io/jeremeybingham/reso-ingest:X.Y.Z
ID=https://github.com/jeremeybingham/reso-rs/.github/workflows/release.yml@refs/tags/vX.Y.Z
cosign verify --certificate-identity "$ID" --certificate-oidc-issuer https://token.actions.githubusercontent.com "$IMAGE"
cosign verify-attestation --type cyclonedx --certificate-identity "$ID" \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com "$IMAGE" > /dev/null
gh attestation verify "oci://$IMAGE" -R jeremeybingham/reso-rs

# An SBOM file from the release
gh release download vX.Y.Z -R jeremeybingham/reso-rs -p '*.cdx.json'
gh attestation verify reso-client-X.Y.Z.cdx.json -R jeremeybingham/reso-rs
```
