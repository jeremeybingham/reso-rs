//! Read-only commands for scripts and agents (#188): `query`, `count`, `get`
//!
//! Each uses one configured server's client (its `[server.auth]`, rate limits and network
//! options). None writes data files, checkpoints or manifests, and none takes a lease. `query` and
//! `get` add a line to the access log in `--out` unless `--no-audit`; `count` fetches no records and
//! adds none.

use std::io::Write;
use std::path::{Path, PathBuf};

use reso_client::{count_requests, key_literal, QueryBuilder, ResoClient, ResoError};
use serde_json::Value;

use super::{client_for, join_filters, DEFAULT_OUT};
use crate::audit::{credential_id, AccessEntry, AccessLog};
use crate::config::{Config, ServerConfig};
use crate::output::{new_run_id, now_rfc3339};

/// Default `--max-rows` of `query`
pub(super) const DEFAULT_MAX_ROWS: u32 = 100;

/// Where `query` and `get` log what they read
#[derive(Debug, Clone, clap::Args)]
pub(super) struct AuditArgs {
    /// Output directory whose access log (audit/access.ndjson) gets a line for this read
    #[arg(long, default_value = DEFAULT_OUT)]
    out: PathBuf,
    /// Do not add a line to the access log
    #[arg(long)]
    no_audit: bool,
}

/// The server and resource a read command works on
#[derive(Debug)]
pub(super) struct Target {
    pub config: PathBuf,
    pub server: String,
    pub resource: String,
}

/// The OData options of `query` (and the `--select` / `--expand` of `get`)
#[derive(Debug, Clone, Default)]
pub(super) struct QueryOptions {
    pub filter: Option<String>,
    pub select: Option<String>,
    pub orderby: Option<String>,
    pub expand: Option<String>,
    pub top: Option<u32>,
}

/// `query`: one OData query, records as NDJSON on `out`, at most `max_rows`
pub(super) async fn query(
    target: Target,
    options: QueryOptions,
    max_rows: u32,
    audit: AuditArgs,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let resource = target.resource.as_str();
    let server = match load_server(&target.config, &target.server, resource, err) {
        Ok(s) => s,
        Err(code) => return code,
    };
    // Without a smaller --top, ask for one row past the cap to know whether more match
    let capped = options.top.is_none_or(|t| t > max_rows);
    let top = if capped {
        max_rows.saturating_add(1)
    } else {
        options.top.unwrap_or(max_rows)
    };
    let mut builder = QueryBuilder::new(resource).top(top);
    if let Some(f) = join_filters(server.filter_for(resource), options.filter) {
        builder = builder.filter(f);
    }
    if let Some(s) = &options.select {
        builder = builder.select(&[s.as_str()]);
    }
    if let Some(e) = &options.expand {
        builder = builder.expand(&[e.as_str()]);
    }
    if let Some(o) = &options.orderby {
        let o = o.trim();
        // "A", "A desc" or "A desc,B asc": the last word is the direction when it is one
        builder = match o.rsplit_once(' ') {
            Some((field, dir))
                if dir.eq_ignore_ascii_case("asc") || dir.eq_ignore_ascii_case("desc") =>
            {
                builder.order_by(field.trim(), dir)
            }
            _ => builder.order_by(o, "asc"),
        };
    }
    let q = match builder.build() {
        Ok(q) => q,
        Err(e) => {
            let _ = writeln!(err, "error: {e}");
            return 2;
        }
    };
    let request = q.to_odata_string();
    let client = match client_for(&server) {
        Ok(c) => c,
        Err(e) => {
            let _ = writeln!(err, "error: [{}] {e}", server.name);
            return 2;
        }
    };
    let limit = top as usize;
    let (result, stats) = count_requests(fetch_rows(&client, &q, limit)).await;
    let (mut rows, error) = match result {
        Ok(rows) => (rows, None),
        Err(e) => (Vec::new(), Some(e.to_string())),
    };
    let more = capped && rows.len() > max_rows as usize;
    rows.truncate(max_rows as usize);
    let entry = access_entry(
        "query",
        &server,
        resource,
        &request,
        rows.len() as u64,
        stats.bytes,
        error.clone(),
    );
    if let Err(code) = log_access(&audit, &entry, err) {
        return code;
    }
    if let Some(e) = error {
        let _ = writeln!(err, "error: [{}] {e}", server.name);
        return 1;
    }
    for row in &rows {
        let _ = writeln!(out, "{}", serde_json::to_string(row).unwrap_or_default());
    }
    if more {
        let _ = writeln!(
            err,
            "stopped at --max-rows {max_rows}: more records match (raise --max-rows or narrow --filter)"
        );
    }
    0
}

/// Pages of `q`, following next links until `limit` rows or the last page
async fn fetch_rows(
    client: &ResoClient,
    q: &reso_client::Query,
    limit: usize,
) -> Result<Vec<Value>, ResoError> {
    let mut page = client.execute_page(q).await?;
    let mut rows = std::mem::take(&mut page.records);
    while rows.len() < limit {
        match client.next_page(&page).await? {
            Some(mut next) => {
                rows.append(&mut next.records);
                page = next;
            }
            None => break,
        }
    }
    Ok(rows)
}

/// `count`: the server's count of `resource`'s records that match the configured filters and
/// `filter`
pub(super) async fn count(
    target: Target,
    filter: Option<String>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let resource = target.resource.as_str();
    let server = match load_server(&target.config, &target.server, resource, err) {
        Ok(s) => s,
        Err(code) => return code,
    };
    let client = match client_for(&server) {
        Ok(c) => c,
        Err(e) => {
            let _ = writeln!(err, "error: [{}] {e}", server.name);
            return 2;
        }
    };
    let filter = join_filters(server.filter_for(resource), filter);
    // A resource with a field list selects its key, like the counts of sync: a server may
    // refuse a request that leaves the list out (#197)
    let has_field_list = server
        .resources
        .get(resource)
        .is_some_and(|r| !r.select.is_empty() || !r.exclude.is_empty());
    let mut key = None;
    if has_field_list {
        let metadata = match client.fetch_metadata_model().await {
            Ok(m) => m,
            Err(e) => {
                let _ = writeln!(err, "error: [{}] {e}", server.name);
                return 1;
            }
        };
        if let Err(e) = server.select_for(resource, &metadata) {
            let _ = writeln!(err, "error: [{}] {e}", server.name);
            return 2;
        }
        key = metadata
            .resource(resource)
            .and_then(|ty| ty.key.first().cloned());
    }
    let result =
        crate::checks::server_count(&client, resource, filter.as_deref(), key.as_deref()).await;
    match result {
        Ok(n) => {
            let _ = writeln!(out, "{n}");
            0
        }
        Err(e) => {
            let _ = writeln!(err, "error: [{}] {e}", server.name);
            1
        }
    }
}

/// `get`: one record by key, as JSON on `out`; exit code 1 when the server has none
pub(super) async fn get(
    target: Target,
    key: &str,
    options: QueryOptions,
    audit: AuditArgs,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let resource = target.resource.as_str();
    let server = match load_server(&target.config, &target.server, resource, err) {
        Ok(s) => s,
        Err(code) => return code,
    };
    let client = match client_for(&server) {
        Ok(c) => c,
        Err(e) => {
            let _ = writeln!(err, "error: [{}] {e}", server.name);
            return 2;
        }
    };
    let literal = match key_for(&client, resource, key, err).await {
        Ok(l) => l,
        Err(e) => {
            let _ = writeln!(err, "error: [{}] {resource}: {e}", server.name);
            return 2;
        }
    };
    let mut builder = QueryBuilder::by_key_literal(resource, literal);
    if let Some(s) = &options.select {
        builder = builder.select(&[s.as_str()]);
    }
    if let Some(e) = &options.expand {
        builder = builder.expand(&[e.as_str()]);
    }
    let q = match builder.build() {
        Ok(q) => q,
        Err(e) => {
            let _ = writeln!(err, "error: {e}");
            return 2;
        }
    };
    let (result, stats) = count_requests(client.execute_by_key(&q)).await;
    let (record, error) = match result {
        Ok(v) => (Some(v), None),
        Err(ResoError::NotFound { .. }) => (None, None),
        Err(e) => (None, Some(e.to_string())),
    };
    let entry = access_entry(
        "get",
        &server,
        resource,
        &q.to_odata_string(),
        u64::from(record.is_some()),
        stats.bytes,
        error.clone(),
    );
    if let Err(code) = log_access(&audit, &entry, err) {
        return code;
    }
    match (record, error) {
        (Some(record), _) => {
            let _ = writeln!(
                out,
                "{}",
                serde_json::to_string(&record).unwrap_or_default()
            );
            0
        }
        (None, None) => {
            let _ = writeln!(err, "[{}] {resource} {key:?}: not found", server.name);
            1
        }
        (None, Some(e)) => {
            let _ = writeln!(err, "error: [{}] {e}", server.name);
            1
        }
    }
}

/// `key` as an OData literal for `resource`
///
/// `$metadata` is read only when the key could be a number or a GUID, the types written without
/// quotes. When it cannot be read the key is sent as a string, with a warning.
async fn key_for(
    client: &ResoClient,
    resource: &str,
    key: &str,
    err: &mut dyn Write,
) -> Result<String, ResoError> {
    let could_be_bare = ["Edm.Decimal", "Edm.Guid"]
        .iter()
        .any(|t| key_literal(key, Some(t)).is_ok());
    if !could_be_bare {
        return key_literal(key, None);
    }
    let metadata = match client.fetch_metadata_model().await {
        Ok(m) => m,
        Err(e) => {
            let _ = writeln!(
                err,
                "warning: cannot read $metadata for the key's type, sending a string key: {e}"
            );
            return key_literal(key, None);
        }
    };
    let edm_type = metadata
        .resource(resource)
        .and_then(|ty| match ty.key.as_slice() {
            [field] => ty.property(field).map(|p| p.type_name.as_str()),
            _ => None,
        });
    key_literal(key, edm_type)
}

/// The named server from the configuration; exit code 2 when it is missing or excludes
/// `resource`
fn load_server(
    config: &Path,
    name: &str,
    resource: &str,
    err: &mut dyn Write,
) -> Result<ServerConfig, i32> {
    let config = Config::from_path(config).map_err(|e| {
        let _ = writeln!(err, "error: {e}");
        2
    })?;
    let Some(server) = config.servers.into_iter().find(|s| s.name == name) else {
        let _ = writeln!(err, "error: no server named `{name}` in the configuration");
        return Err(2);
    };
    if !server.includes(resource) {
        let _ = writeln!(
            err,
            "error: resource `{resource}` is left out of server `{name}` by its include/exclude"
        );
        return Err(2);
    }
    Ok(server)
}

fn access_entry(
    command: &str,
    server: &ServerConfig,
    resource: &str,
    request: &str,
    records: u64,
    bytes_received: u64,
    error: Option<String>,
) -> AccessEntry {
    AccessEntry {
        at: now_rfc3339(),
        run_id: format!("{command}-{}", new_run_id()),
        server: server.name.clone(),
        resource: resource.to_owned(),
        credential: credential_id(&server.auth),
        window_start: None,
        window_end: None,
        records,
        deletes: 0,
        bytes_received,
        bytes_written: 0,
        status: if error.is_some() { "failed" } else { "ok" }.to_owned(),
        error,
        purge: None,
        query: Some(request.to_owned()),
    }
}

/// Append `entry` to the access log unless `--no-audit`; exit code 1 when it cannot be written
/// (the records are then not printed)
fn log_access(audit: &AuditArgs, entry: &AccessEntry, err: &mut dyn Write) -> Result<(), i32> {
    if audit.no_audit {
        return Ok(());
    }
    AccessLog::new(&audit.out).append(entry).map_err(|e| {
        let _ = writeln!(err, "error: access log: {e}");
        1
    })
}
