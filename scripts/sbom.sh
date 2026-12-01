#!/usr/bin/env bash
# CycloneDX SBOMs for a release (#158), written to OUT_DIR:
#
#   reso-client-VERSION.cdx.json        the library, all features, every target (what a crates.io user may build)
#   reso-ingest-VERSION.cdx.json        the ingest crate, all features, every target
#   reso-ingest-image-VERSION.cdx.json  what the container image holds: `parquet,s3` + defaults, musl, no build deps
#
# Usage: scripts/sbom.sh VERSION OUT_DIR    (needs cargo-cyclonedx: `cargo binstall -y cargo-cyclonedx`)
set -euo pipefail

version=${1:?usage: scripts/sbom.sh VERSION OUT_DIR}
out=${2:?usage: scripts/sbom.sh VERSION OUT_DIR}
root=$(cd "$(dirname "$0")/.." && pwd)
mkdir -p "$out"
out=$(cd "$out" && pwd)

# cargo-cyclonedx writes one file per workspace member, next to its Cargo.toml, whatever --manifest-path says:
# run it once per configuration and keep the member the configuration is for.
bom() { # NAME CRATE_DIR ARGS...
  local name=$1 dir=$2
  shift 2
  cargo cyclonedx -q --manifest-path "$root/Cargo.toml" --spec-version 1.6 -f json \
    --override-filename sbom-tmp "$@"
  mv "$root/$dir/sbom-tmp.json" "$out/$name-$version.cdx.json"
  find "$root" -name sbom-tmp.json -not -path '*/target/*' -delete
  echo "$out/$name-$version.cdx.json: $(jq '.components | length' "$out/$name-$version.cdx.json") components"
}

bom reso-client . --all-features --target all
bom reso-ingest reso-ingest --all-features --target all
bom reso-ingest-image reso-ingest --features parquet,s3 --target x86_64-unknown-linux-musl --no-build-deps
