//! Fight scenarios (unofficial): the JSON format of `oracle/README.md` — teams of leeks with
//! their builds and LeekScript AIs — played by `leekwars-engine` with the `leekwars-ls`
//! controller, answered with the fight record in the site's `fight/get` format.
//!
//! This is the layer the language bindings (`leekwars-capi`, `leekwars-py`, `leekwars-wasm`)
//! wrap: JSON in, JSON out, so every binding produces exactly what [`run`] produces.
//!
//! - [`Scenario`]: the scenario, with the oracle's defaults; [`Scenario::prepare`] turns it
//!   into a [`leekwars_ls::FightSetup`].
//! - [`run`] / [`run_json`]: one fight, returning a [`FightResult`]: the record
//!   ([`leekwars_fightlog::FightRecord`], as the Java oracle builds it around the official
//!   generator's fight JSON), the AI logs, the operations of every AI run, the registers, the
//!   winner.
//! - [`replay_check`] / [`replay_check_json`]: replays a record through the engine
//!   ([`leekwars_replay::replay`]).
//! - [`chest`]: the chest kinds and the AI chests play (an entity `"type": "chest"`).
//! - [`catalog_from_json`] (and, with the `fs` feature, [`catalog_from_snapshot`]): the
//!   engine's catalog from game data.
//!
//! WASM-clean without the `fs` feature.
//!
//! ```
//! # fn main() -> Result<(), leekwars_scenario::Error> {
//! # let game_data = std::fs::read("../leekwars-replay/tests/fixtures/game-data.json").unwrap();
//! let catalog = leekwars_scenario::catalog_from_json(&game_data)?;
//! let scenario = r#"{"type": "solo", "seed": 7, "teams": [
//!     {"entities": [{"name": "A", "weapons": [37], "ai": {"code": "useWeapon(getNearestEnemy())"}}]},
//!     {"entities": [{"name": "B"}]}]}"#;
//! let result = leekwars_scenario::run_json(scenario, &catalog, &Default::default())?;
//! let check = leekwars_scenario::replay_check(&result.record, &catalog);
//! assert!(check.ok);
//! # Ok(())
//! # }
//! ```

pub mod chest;
pub mod position;
mod record;
mod scenario;
pub mod shadow;

use std::collections::BTreeMap;

use leekwars_engine::catalog::Catalog;
use leekwars_fightlog::FightRecord;
use leekwars_ls::LogLine;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use scenario::{Ai, Code, Entity, EntityKind, Farmer, Prepared, Scenario, Team};

/// Why a request failed.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The input is not a valid scenario, record or game data.
    #[error("bad request: {0}")]
    BadRequest(String),
    /// Reading game data from disk failed.
    #[error("game data: {0}")]
    Data(String),
}

/// How to run a scenario.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RunOptions {
    /// Run the AIs with the JIT (`leekscript-jit`): same results, operations and logs. On
    /// wasm32 the interpreter runs.
    pub jit: bool,
}

/// Parses [`RunOptions`] from JSON (`{"jit": true}`).
pub fn run_options_from_json(text: &str) -> Result<RunOptions, Error> {
    serde_json::from_str(text).map_err(|e| Error::BadRequest(format!("options: {e}")))
}

/// What a scenario fight produced (the Java oracle's response, minus its timing and its
/// by-farmer copy of the logs).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FightResult {
    /// The scenario's `id`.
    pub id: Value,
    /// Engine team of the winner (the first team is 0), −1 for a draw, −2 for a chest hunt
    /// won by every survivor.
    pub winner: i32,
    /// Last turn played.
    pub duration: i32,
    /// The fight record, `fight/get` format.
    pub record: FightRecord,
    /// Leek id → fight id (what the log uses).
    pub fight_ids: BTreeMap<String, usize>,
    /// AI logs by writer fight id: `[action index, type, …]` (types: 1 debug, 2 warning,
    /// 3 error, 4 mark, 5 pause, 6/7/8 system message/warning/error, 9 mark text, 10 clear
    /// marks, 11 too much debug).
    pub ai_logs: BTreeMap<String, Vec<LogLine>>,
    /// Every AI run in order: `[turn, fight id, operations]`.
    pub turn_ops: Vec<[i64; 3]>,
    /// Registers saved at the end, by leek id.
    pub registers: BTreeMap<String, BTreeMap<String, String>>,
}

/// The engine's catalog from game data in the site's `data/get-all` format.
pub fn catalog_from_json(game_data: &[u8]) -> Result<Catalog, Error> {
    let data = leekwars_data::GameData::from_json(game_data)
        .map_err(|e| Error::BadRequest(format!("game data: {e}")))?;
    Ok(Catalog::new(&data))
}

/// The engine's catalog from a game data snapshot directory (one holding `snapshot.toml`),
/// or from the latest snapshot of a directory of snapshots.
#[cfg(feature = "fs")]
pub fn catalog_from_snapshot(path: &std::path::Path) -> Result<Catalog, Error> {
    use leekwars_data::snapshot::SnapshotDir;
    let err = |e: leekwars_data::snapshot::SnapshotError| Error::Data(e.to_string());
    let dir = if path.join("snapshot.toml").is_file() {
        SnapshotDir::open(path).map_err(err)?
    } else {
        SnapshotDir::latest(path)
            .map_err(err)?
            .ok_or_else(|| Error::Data(format!("no snapshot under {}", path.display())))?
    };
    Ok(Catalog::new(&dir.game_data().map_err(err)?))
}

/// Plays a scenario.
pub fn run(
    scenario: &Scenario,
    catalog: &Catalog,
    options: &RunOptions,
) -> Result<FightResult, Error> {
    run_with_plugins(scenario, catalog, options, None)
}

/// [`run`], the AIs found in `plugins` running their native code compiled ahead of time
/// (`leekscript-aot`) instead of being compiled for this fight: same results, operations and
/// logs.
pub fn run_with_plugins(
    scenario: &Scenario,
    catalog: &Catalog,
    options: &RunOptions,
    plugins: Option<&leekwars_ls::AiPlugins>,
) -> Result<FightResult, Error> {
    let prepared = scenario.prepare(catalog, options.jit)?;
    let out = prepared.play(plugins);
    let record = record::build(&prepared, &out);
    Ok(FightResult {
        id: scenario.id.clone(),
        winner: out.winner,
        duration: out.duration,
        record,
        fight_ids: prepared.fight_ids,
        ai_logs: out
            .ai_logs
            .into_iter()
            .map(|(fid, lines)| (fid.to_string(), lines))
            .collect(),
        turn_ops: out.turn_ops,
        registers: out
            .registers
            .into_iter()
            .map(|(id, pairs)| (id.to_string(), pairs.into_iter().collect()))
            .collect(),
    })
}

/// Plays a scenario given as JSON ([`run`]).
pub fn run_json(
    scenario: &str,
    catalog: &Catalog,
    options: &RunOptions,
) -> Result<FightResult, Error> {
    run(&Scenario::from_json(scenario)?, catalog, options)
}

/// Serialises a value of this API as JSON.
pub fn to_json<T: Serialize>(value: &T) -> String {
    // The API's types serialise infallibly (string keys, no foreign Serialize impls).
    serde_json::to_string(value).unwrap_or_default()
}

/// The outcome of a [`replay_check`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplayResult {
    /// The engine reproduced the whole log.
    pub ok: bool,
    /// Actions in the record.
    pub actions: usize,
    /// Where and how the engine diverged.
    pub divergence: Option<String>,
}

/// Replays a record through the engine, feeding it the log's decisions, and reports the first
/// divergence ([`leekwars_replay::replay`]). Records do not hold the turn limit: the replay
/// plays the site's, 64 turns (a scenario fight with another `max_turns` that reaches it
/// diverges at its end).
pub fn replay_check(record: &FightRecord, catalog: &Catalog) -> ReplayResult {
    let actions = record.data.actions.len();
    match leekwars_replay::replay(record, catalog) {
        Ok(_) => ReplayResult {
            ok: true,
            actions,
            divergence: None,
        },
        Err(d) => ReplayResult {
            ok: false,
            actions,
            divergence: Some(d.to_string()),
        },
    }
}

/// [`replay_check`] of a record given as JSON (`fight/get` format).
pub fn replay_check_json(record: &str, catalog: &Catalog) -> Result<ReplayResult, Error> {
    let record = FightRecord::from_json(record.as_bytes())
        .map_err(|e| Error::BadRequest(format!("record: {e}")))?;
    Ok(replay_check(&record, catalog))
}
