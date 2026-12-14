//! Our side of the comparison: an oracle scenario played by `leekwars-engine` with the
//! `leekwars-ls` controller, answered in the oracle's response shape.

use std::collections::BTreeMap;

use std::path::Path;

use anyhow::{Context, Result, bail};
use leekwars_controller::api::{EntityInfo, FightInfo, TeamInfo};
use leekwars_data::{EntityType, FightContext, FightType};
use leekwars_engine::catalog::Catalog;
use leekwars_engine::grid::Grid;
use leekwars_engine::setup::{EntitySpec, FightSpec};
use leekwars_engine::stat::{FightStat, StatVec};
use leekwars_ls::{
    AiPlugins, AiSource, EntitySetup, FightSetup, run_fight, run_fight_with_plugins,
};
use serde_json::{Map, Value, json};

const FIGHT_TYPES: [&str; 8] = [
    "solo",
    "farmer",
    "team",
    "battle_royale",
    "boss",
    "war",
    "chest_hunt",
    "colossus",
];
const CONTEXTS: [&str; 6] = [
    "test",
    "challenge",
    "garden",
    "tournament",
    "ai_tournament",
    "battle_royale",
];

fn code(v: Option<&Value>, names: &[&str], default: i64) -> Result<i64> {
    match v {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Number(n)) => Ok(n.as_i64().unwrap_or(default)),
        Some(Value::String(s)) => match names.iter().position(|n| n == s) {
            Some(i) => Ok(i as i64),
            None => bail!("unknown code `{s}`"),
        },
        Some(other) => bail!("bad code {other}"),
    }
}

fn int(v: &Value, key: &str, default: i64) -> i64 {
    v.get(key).and_then(Value::as_i64).unwrap_or(default)
}

fn ints(v: &Value, key: &str) -> Vec<i32> {
    v.get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_i64)
                .map(|i| i as i32)
                .collect()
        })
        .unwrap_or_default()
}

/// The AI of a scenario entity, as the oracle's runner reads it.
fn ai_source(ai: &Value) -> Option<AiSource> {
    if !ai.is_object() {
        return None;
    }
    let mut files = BTreeMap::new();
    let entry_given = ai.get("entry").and_then(Value::as_str);
    if let Some(code) = ai.get("code").and_then(Value::as_str) {
        files.insert(
            entry_given.unwrap_or("main.leek").to_owned(),
            code.to_owned(),
        );
    }
    if let Some(map) = ai.get("files").and_then(Value::as_object) {
        for (k, v) in map {
            files.insert(k.clone(), v.as_str().unwrap_or_default().to_owned());
        }
    }
    let entry = match entry_given {
        Some(e) => e.to_owned(),
        None if files.len() == 1 => files.keys().next().cloned().unwrap_or_default(),
        None => "main.leek".to_owned(),
    };
    Some(AiSource {
        files,
        entry,
        version: int(ai, "version", 4) as u8,
        strict: ai.get("strict").and_then(Value::as_bool).unwrap_or(false),
    })
}

/// The id the oracle's in-memory file system gives an AI's entry file (`getAIID`): Java's
/// `String.hashCode` of `"<farmer>:<path>:<code>"`, masked to 28 bits.
fn oracle_file_id(farmer: i64, ai: &AiSource) -> i64 {
    let code = ai.files.get(&ai.entry).map_or("", String::as_str);
    let key = format!("{farmer}:{}:{code}", ai.entry);
    let hash = key
        .encode_utf16()
        .fold(0i32, |h, u| h.wrapping_mul(31).wrapping_add(i32::from(u)));
    i64::from(hash & 0xfff_ffff)
}

/// Compiles the distinct AIs of `scenarios` into plugins in `dir` (each once; an AI that does
/// not compile has none and runs from its source, which reports the error).
pub fn compile_plugins(scenarios: &[Value], dir: &Path) -> Result<AiPlugins> {
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let mut plugins = AiPlugins::new();
    let mut failed = 0;
    let start = std::time::Instant::now();
    for source in ai_sources(scenarios) {
        let path = dir.join(leekwars_ls::plugin_file_name(&source));
        match leekwars_ls::compile_plugin(&source, &path) {
            Ok(()) => plugins.insert(source, path),
            Err(_) => failed += 1,
        }
    }
    println!(
        "{} plugin(s) compiled into {} in {:.2} s ({failed} AI(s) without one: compile errors)",
        plugins.len(),
        dir.display(),
        start.elapsed().as_secs_f64()
    );
    Ok(plugins)
}

/// The distinct AIs of `scenarios`, in order of appearance.
pub fn ai_sources(scenarios: &[Value]) -> Vec<AiSource> {
    let mut seen: Vec<AiSource> = Vec::new();
    for scenario in scenarios {
        let teams = scenario.get("teams").and_then(Value::as_array);
        for e in teams.into_iter().flatten().flat_map(|t| {
            t.get("entities")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
        }) {
            if let Some(source) = e.get("ai").and_then(ai_source)
                && !seen.contains(&source)
            {
                seen.push(source);
            }
        }
    }
    seen
}

/// Plays a scenario (with the JIT when `jit`, with the AIs' compiled plugins when
/// `plugins`); returns the oracle-shaped response.
pub fn play(
    scenario: &Value,
    catalog: &Catalog,
    jit: bool,
    plugins: Option<&AiPlugins>,
) -> Result<Value> {
    let fight_type = code(scenario.get("type"), &FIGHT_TYPES, 0)?;
    let context = code(scenario.get("context"), &CONTEXTS, 2)?;
    let seed = int(scenario, "seed", 1) as i32;
    let Some(teams) = scenario.get("teams").and_then(Value::as_array) else {
        bail!("no teams");
    };
    let mut entities = Vec::new();
    let mut setups = Vec::new();
    let mut infos = Vec::new();
    let mut team_infos = Vec::new();
    let mut fight_ids = Map::new();
    let mut next_id = 1;
    for (t, team) in teams.iter().enumerate() {
        let team_id = int(team, "id", 0);
        team_infos.push(TeamInfo {
            id: team_id,
            // Oracle: the name of no team is "".
            name: Some(if team_id > 0 {
                team.get("name")
                    .and_then(Value::as_str)
                    .map_or_else(|| format!("Team {team_id}"), str::to_owned)
            } else {
                String::new()
            }),
            composition: None,
        });
        for e in team
            .get("entities")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let id = int(e, "id", next_id);
            next_id += 1;
            // A turret (`"type": "turret"` or 3, as the oracle's runner reads it): no farmer.
            let turret = match e.get("type") {
                Some(Value::String(s)) => s == "turret",
                Some(v) => v.as_i64() == Some(3),
                None => false,
            };
            let farmer = int(e, "farmer", if turret { -1 } else { t as i64 + 1 });
            let mut base = StatVec::ZERO;
            for (stat, key, default) in [
                (FightStat::Life, "life", 100),
                (FightStat::Tp, "tp", 10),
                (FightStat::Mp, "mp", 3),
                (FightStat::Frequency, "frequency", 100),
                (FightStat::Cores, "cores", 1),
                (FightStat::Ram, "ram", 6),
                (FightStat::Strength, "strength", 0),
                (FightStat::Wisdom, "wisdom", 0),
                (FightStat::Agility, "agility", 0),
                (FightStat::Resistance, "resistance", 0),
                (FightStat::Science, "science", 0),
                (FightStat::Magic, "magic", 0),
            ] {
                base[stat] = int(e, key, default) as i32;
            }
            fight_ids.insert(id.to_string(), json!(entities.len()));
            let ai = e.get("ai").and_then(ai_source);
            let name = e.get("name").and_then(Value::as_str).map_or_else(
                || {
                    if turret {
                        "turret".to_owned()
                    } else {
                        format!("Leek {id}")
                    }
                },
                str::to_owned,
            );
            entities.push(EntitySpec {
                real_id: id,
                kind: if turret {
                    EntityType::Turret
                } else {
                    EntityType::Leek
                },
                team: t,
                level: int(e, "level", 1) as i32,
                name,
                farmer,
                base,
                weapons: ints(e, "weapons"),
                chips: ints(e, "chips"),
                dead: false,
                loot: None,
                cell: e
                    .get("cell")
                    .and_then(Value::as_i64)
                    .and_then(|c| Grid::standard().cell(c as i32)),
            });
            infos.push(EntityInfo {
                ai_name: ai.as_ref().map(|a| a.entry.clone()),
                // Oracle: paths start at the farmer's root folder.
                ai_path: ai.as_ref().map(|a| format!("/{}", a.entry)),
                ai_id: ai.as_ref().map_or(0, |a| oracle_file_id(farmer, a)),
                ai_owner: farmer,
                // Oracle: an entity without farmer has no farmer name nor country.
                farmer_name: (farmer >= 0).then(|| format!("Farmer {farmer}")),
                farmer_country: (farmer >= 0).then(|| "fr".to_owned()),
                skin: 0,
            });
            let registers = e.get("registers").and_then(Value::as_object).map(|m| {
                m.iter()
                    .map(|(k, v)| {
                        (
                            k.clone(),
                            v.as_str().map_or_else(|| v.to_string(), str::to_owned),
                        )
                    })
                    .collect()
            });
            setups.push(EntitySetup {
                ai,
                ai_owner: farmer,
                registers,
                leek_id: id,
            });
        }
    }
    let setup = FightSetup {
        spec: FightSpec {
            catalog,
            seed,
            fight_type: FightType::from(fight_type),
            context: FightContext::from(context),
            entities,
            redraw_start_order: false,
            fixed_map: None,
        },
        info: FightInfo {
            fight_id: int(scenario, "fight_id", 0),
            boss: 0,
            batch: false,
            anonymous: false,
            loadouts: true,
            teams: team_infos,
            entities: infos,
            winner: -1,
        },
        entities: setups,
        max_turns: int(scenario, "max_turns", 64) as i32,
        draw_check_life: scenario
            .get("draw_check_life")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        jit,
    };
    let out = match plugins {
        Some(p) => run_fight_with_plugins(&setup, p),
        None => run_fight(&setup),
    };
    let actions: Vec<Value> = out
        .actions
        .iter()
        .map(|a| Value::Array(a.encode()))
        .collect();
    let ai_logs: Map<String, Value> = out
        .ai_logs
        .into_iter()
        .map(|(fid, lines)| (fid.to_string(), Value::Array(lines)))
        .collect();
    let registers: Map<String, Value> = out
        .registers
        .into_iter()
        .map(|(id, pairs)| {
            let m: Map<String, Value> = pairs.into_iter().map(|(k, v)| (k, json!(v))).collect();
            (id.to_string(), Value::Object(m))
        })
        .collect();
    Ok(json!({
        "id": scenario.get("id"),
        "winner": out.winner,
        "duration": out.duration,
        "actions": actions,
        "ai_logs": ai_logs,
        "turn_ops": out.turn_ops,
        "registers": registers,
        "fight_ids": fight_ids,
    }))
}
