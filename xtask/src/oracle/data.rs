//! Game data for the oracle: upstream reads `data/{weapons,chips,summons,components}.json` from
//! its working directory. They have the same shape as the site's `data/get-all` tables, so the
//! oracle is fed our snapshot by default (upstream's own copy lags behind the site).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::ValueEnum;
use leekwars_data::snapshot::SnapshotDir;
use serde_json::Value;

use super::Paths;
use super::build::{BuildState, copy_tree, fresh_dir};

/// The upstream data files we can replace, with the `data/get-all` table each one mirrors.
pub const TABLES: [(&str, &str); 4] = [
    ("weapons.json", "weapons"),
    ("chips.json", "chips"),
    ("summons.json", "summon_templates"),
    ("components.json", "components"),
];

/// Which game data the oracle plays with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub enum DataSource {
    /// Our snapshot of the site data (the data our engine uses).
    #[default]
    Snapshot,
    /// Upstream's own `data/` directory.
    Upstream,
}

/// The snapshot directory: `--snapshot` (a snapshot, or a directory of snapshots), else the
/// latest one under `$LEEKWARS_PRIVATE/data/game`, else under `../leekwars-private/data/game`.
pub fn snapshot(paths: &Paths, given: Option<&Path>) -> Result<SnapshotDir> {
    let root = match given {
        Some(dir) => dir.to_path_buf(),
        None => match std::env::var_os("LEEKWARS_PRIVATE") {
            Some(private) => PathBuf::from(private).join("data/game"),
            None => paths.root.join("../leekwars-private/data/game"),
        },
    };
    if root.join("snapshot.toml").is_file() {
        return Ok(SnapshotDir::open(&root)?);
    }
    SnapshotDir::latest(&root)?.with_context(|| {
        format!(
            "no game data snapshot under {} (pass --snapshot or set LEEKWARS_PRIVATE)",
            root.display()
        )
    })
}

/// The tables of a snapshot's `data/get-all` response.
pub fn snapshot_tables(snapshot: &SnapshotDir) -> Result<BTreeMap<String, Value>> {
    let raw: Value = serde_json::from_slice(&snapshot.read("data-get-all.json.zst")?)?;
    match raw.get("data") {
        Some(Value::Object(tables)) => Ok(tables.clone().into_iter().collect()),
        _ => bail!("snapshot data-get-all has no `data` object"),
    }
}

/// Prepares (once) the data directory the workers copy into their `./data`.
pub fn prepare(
    paths: &Paths,
    state: &BuildState,
    source: DataSource,
    snapshot_dir: Option<&Path>,
) -> Result<PathBuf> {
    let upstream = state.upstream_dir.join("data");
    let (label, tables) = match source {
        DataSource::Upstream => (format!("upstream-{}", state.key), None),
        DataSource::Snapshot => {
            let snapshot = snapshot(paths, snapshot_dir)?;
            let label = format!(
                "snapshot-{}-{}",
                snapshot.manifest().master_version,
                state.key
            );
            (label, Some(snapshot_tables(&snapshot)?))
        }
    };
    let parent = paths.build.join("data");
    let dir = parent.join(&label);
    if dir.is_dir() {
        return Ok(dir);
    }
    let tmp = fresh_dir(&parent, &label)?;
    copy_tree(&upstream, &tmp)?;
    if let Some(tables) = tables {
        for (file, table) in TABLES {
            let value = tables
                .get(table)
                .with_context(|| format!("snapshot has no `{table}` table"))?;
            fs::write(tmp.join(file), serde_json::to_string(value)?)?;
        }
    }
    super::build::rename(&tmp, &dir)?;
    Ok(dir)
}

fn name_of(entry: &Value) -> &str {
    entry.get("name").and_then(Value::as_str).unwrap_or("?")
}

/// A value that only says "nothing": null, empty list or object, 0, false, "".
fn is_empty(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => true,
        Some(Value::Array(a)) => a.is_empty(),
        Some(Value::Object(o)) => o.is_empty(),
        Some(Value::Number(n)) => n.as_f64() == Some(0.0),
        Some(Value::Bool(b)) => !b,
        Some(Value::String(s)) => s.is_empty(),
    }
}

fn short(value: Option<&Value>) -> String {
    let text = value.map_or_else(|| "absent".to_owned(), Value::to_string);
    if text.len() > 160 {
        format!("{}…", &text[..text.floor_char_boundary(160)])
    } else {
        text
    }
}

/// Compares upstream's data files with the snapshot tables, field by field.
pub fn diff(upstream_data: &Path, tables: &BTreeMap<String, Value>) -> Result<String> {
    let mut out = String::new();
    let mut total = 0;
    for (file, table) in TABLES {
        let path = upstream_data.join(file);
        let upstream: BTreeMap<String, Value> = serde_json::from_str(
            &fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?,
        )?;
        let empty = serde_json::Map::new();
        let snapshot = tables
            .get(table)
            .and_then(Value::as_object)
            .unwrap_or(&empty);
        let ids: BTreeSet<&String> = upstream.keys().chain(snapshot.keys()).collect();
        let mut ids: Vec<&String> = ids.into_iter().collect();
        ids.sort_by_key(|id| id.parse::<i64>().unwrap_or(i64::MAX));
        let mut lines = Vec::new();
        // Fields only one side has (upstream ignores fields it does not know)
        let mut absent: BTreeMap<String, usize> = BTreeMap::new();
        for id in ids {
            match (upstream.get(id.as_str()), snapshot.get(id.as_str())) {
                (Some(u), None) => lines.push(format!("  {id} {}: only upstream", name_of(u))),
                (None, Some(s)) => lines.push(format!("  {id} {}: only snapshot", name_of(s))),
                (Some(u), Some(s)) => {
                    let keys: BTreeSet<&String> = u
                        .as_object()
                        .into_iter()
                        .chain(s.as_object())
                        .flat_map(|o| o.keys())
                        .collect();
                    for key in keys {
                        let (a, b) = (u.get(key), s.get(key));
                        if a == b {
                            continue;
                        }
                        if a.is_none() || b.is_none() {
                            let side = if a.is_none() { "snapshot" } else { "upstream" };
                            let empty = if is_empty(a.or(b)) { ", empty" } else { "" };
                            *absent
                                .entry(format!("{key} (only {side}{empty})"))
                                .or_default() += 1;
                            continue;
                        }
                        lines.push(format!(
                            "  {id} {} `{key}`: upstream {} / snapshot {}",
                            name_of(s),
                            short(a),
                            short(b)
                        ));
                    }
                }
                (None, None) => {}
            }
        }
        total += lines.len();
        let _ = writeln!(
            out,
            "{file} (snapshot `{table}`): {} upstream, {} snapshot, {} differences",
            upstream.len(),
            snapshot.len(),
            lines.len()
        );
        for line in &lines {
            let _ = writeln!(out, "{line}");
        }
        if !absent.is_empty() {
            let fields: Vec<String> = absent.iter().map(|(k, n)| format!("{k} ×{n}")).collect();
            let _ = writeln!(out, "  fields on one side only: {}", fields.join(", "));
        }
    }
    let _ = writeln!(out, "{total} differences in all");
    Ok(out)
}
