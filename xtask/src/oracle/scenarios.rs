//! Scenario sets for `oracle compare`:
//!
//! - `probes`: one AI per fight function calling it with a spread of arguments (valid,
//!   invalid, null, out of range, every entity) and logging each result with the operation
//!   counter, in two fight types;
//! - `behaviour`: the validation fights (simple AIs, every basic fight type);
//! - `verdant`: the public AI verdant against itself, realistic leeks, many seeds and fight
//!   types;
//! - `private`: the private AI (`$LEEKWARS_PRIVATE_AI`, entry `main.ls`), same fights.
//!
//! Realistic leeks come from the private corpus (`$LEEKWARS_PRIVATE`) when present, else from
//! the replay fixtures.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use leekwars_controller::catalogue::{Category, FUNCTIONS};
use serde_json::{Value, json};

use super::Paths;
use super::validate::{self, Rng};

/// The public AI verdant.
const VERDANT_DIR: &str = "../leekwars-verdant";

/// The scenarios of a set, one JSON line each.
pub fn generate(paths: &Paths, set: &str, count: usize) -> Result<Vec<String>> {
    let values = match set {
        "probes" => probes(),
        "behaviour" => validate::scenarios(count.div_ceil(4).max(1))
            .into_iter()
            .map(|mut s| {
                let id = s["id"].as_str().unwrap_or("?").replace('-', "/");
                s["id"] = json!(format!("behaviour/{id}"));
                s
            })
            .collect(),
        "verdant" => {
            let files = read_ai(&paths.root.join(VERDANT_DIR), "ls")?;
            fights("verdant", &files, "verdant.ls", &leek_pool(paths)?, count)
        }
        "private" => {
            let Some(dir) = std::env::var_os("LEEKWARS_PRIVATE_AI") else {
                bail!("set LEEKWARS_PRIVATE_AI to the private AI's folder");
            };
            let files = read_ai(Path::new(&dir), "ls")?;
            fights("private", &files, "main.ls", &leek_pool(paths)?, count)
        }
        _ => bail!("unknown set `{set}` (probes, behaviour, verdant, private)"),
    };
    Ok(values.iter().map(Value::to_string).collect())
}

/// Every file of an AI folder with the extension, by relative path.
fn read_ai(dir: &Path, ext: &str) -> Result<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in fs::read_dir(&d).with_context(|| format!("reading {}", d.display()))? {
            let path = entry?.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|e| e == ext) {
                let rel = path
                    .strip_prefix(dir)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(rel, fs::read_to_string(&path)?);
            }
        }
    }
    Ok(out)
}

/// Realistic leeks: characteristics and equipment of real fights.
fn leek_pool(paths: &Paths) -> Result<Vec<Value>> {
    fn add(pool: &mut Vec<Value>, record: &Value) {
        for l in record
            .pointer("/data/leeks")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let summon = l.get("summon").and_then(Value::as_bool).unwrap_or(false);
            let kind = l.get("type").and_then(Value::as_i64).unwrap_or(0);
            let Some(eq) = l.get("equipment") else {
                continue;
            };
            if summon || kind != 0 || l.get("life").and_then(Value::as_i64).unwrap_or(0) <= 0 {
                continue;
            }
            let mut leek = json!({});
            for k in [
                "level",
                "life",
                "strength",
                "wisdom",
                "agility",
                "resistance",
                "science",
                "magic",
                "frequency",
                "cores",
                "ram",
                "tp",
                "mp",
            ] {
                leek[k] = l.get(k).cloned().unwrap_or(json!(0));
            }
            leek["weapons"] = eq.get("weapons").cloned().unwrap_or(json!([]));
            leek["chips"] = eq.get("chips").cloned().unwrap_or(json!([]));
            if !pool.contains(&leek) {
                pool.push(leek);
            }
        }
    }
    let mut pool = Vec::new();
    let private = std::env::var_os("LEEKWARS_PRIVATE")
        .map(PathBuf::from)
        .unwrap_or_else(|| paths.root.join("../leekwars-private"));
    let corpus = leekwars_fightlog::corpus::Corpus::new(private.join("data/fights"));
    if let Ok(records) = corpus.raw_records() {
        for r in records.flatten().take(400) {
            if r.get("type").and_then(Value::as_i64) == Some(0) {
                add(&mut pool, &r);
            }
        }
    }
    if pool.is_empty() {
        let dir = paths.root.join("crates/leekwars-replay/tests/fixtures");
        for entry in fs::read_dir(&dir)? {
            let path = entry?.path();
            if path.file_name().is_some_and(|n| n != "game-data.json") {
                let v: Value = serde_json::from_str(&fs::read_to_string(&path)?)?;
                add(&mut pool, &v);
            }
        }
    }
    if pool.is_empty() {
        bail!("no leek found in the corpus or the fixtures");
    }
    Ok(pool)
}

/// Fights where every leek runs the same AI.
fn fights(
    name: &str,
    files: &BTreeMap<String, String>,
    entry: &str,
    pool: &[Value],
    count: usize,
) -> Vec<Value> {
    let mut rng = Rng(0x7665_7264 ^ name.len() as u64);
    let mut out = Vec::new();
    let kinds = [
        ("solo", "garden", 2, 1),
        ("farmer", "garden", 2, 3),
        ("team", "garden", 2, 3),
        ("battle_royale", "battle_royale", 4, 1),
    ];
    for n in 0..count {
        let (kind, context, teams, per_team) = kinds[n % kinds.len()];
        let mut next = 1;
        let mut team_list = Vec::new();
        for t in 0..teams {
            let mut entities = Vec::new();
            for _ in 0..per_team {
                let mut leek = pool[(rng.next() % pool.len() as u64) as usize].clone();
                let farmer = if kind == "farmer" { t as i64 + 1 } else { next };
                leek["id"] = json!(next);
                leek["name"] = json!(format!("L{next}"));
                leek["farmer"] = json!(farmer);
                leek["ai"] = json!({"files": files, "entry": entry, "version": 4});
                entities.push(leek);
                next += 1;
            }
            let mut team = json!({ "entities": entities });
            if kind == "team" {
                team["id"] = json!(t + 1);
                team["name"] = json!(format!("Team {}", t + 1));
            }
            team_list.push(team);
        }
        out.push(json!({
            "id": format!("{name}/{kind}/{n}"),
            "type": kind, "context": context,
            "seed": rng.range(1, i64::from(i32::MAX)),
            "teams": team_list,
        }));
    }
    out
}

/// Argument spread of the probes.
const SPREAD: &str = "[null, 0, 1, 2, 3, -1, 37, 306, 9999, 1.7, \"2\", [1, 2], true]";
/// The shorter spread for the second and later parameters.
const SPREAD2: &str = "[null, 0, 1, 3, -1, 306, 2.5]";

/// The probe AI of one function: every overload with the spread.
fn probe_code(name: &str, arities: &[usize]) -> String {
    let mut code = format!("var A = {SPREAD};\nvar B = {SPREAD2};\n");
    code.push_str("debug(\"start \" + getOperations());\n");
    for &n in arities {
        match n {
            0 => code.push_str(&format!("debug([{name}(), getOperations()]);\n")),
            1 => code.push_str(&format!(
                "for (var i = 0; i < count(A); i++) {{ debug([i, {name}(A[i]), getOperations()]); }}\n"
            )),
            2 => code.push_str(&format!(
                "for (var i = 0; i < count(A); i++) {{ for (var j = 0; j < count(B); j++) {{ debug([i, j, {name}(A[i], B[j]), getOperations()]); }} }}\n"
            )),
            3 => code.push_str(&format!(
                "for (var i = 0; i < count(B); i++) {{ for (var j = 0; j < count(B); j++) {{ debug([i, j, {name}(B[i], B[j], [B[j], 2]), getOperations()]); debug([i, j, {name}(B[i], B[j], B[i]), getOperations()]); }} }}\n"
            )),
            _ => code.push_str(&format!(
                "for (var i = 0; i < count(B); i++) {{ debug([i, {name}(B[i], B[i], B[i], B[i]), getOperations()]); }}\n"
            )),
        }
    }
    code
}

/// Extra hand-written probes for functions the generic spread does not exercise well.
fn special_probe(name: &str) -> Option<&'static str> {
    Some(match name {
        "summon" => {
            "var r = summon(CHIP_PUNY_BULB, getCell() + 1, function() { debug([\"bulb\", getEntity(), getCell(), getOperations()]); moveToward(getNearestEnemy()); });\ndebug([r, getOperations()]);\ndebug(summon(CHIP_PUNY_BULB, getCell() - 1, function(x) { debug(x); }, \"Named\"));\ndebug(getSummons());\n"
        }
        "say" | "listen" => {
            "debug(listen()); debug(say(\"hello \" + getTurn())); debug(say([1, 2])); debug(say(null)); debug(listen());\n"
        }
        "sendTo" | "sendAll" | "getMessages" => {
            "debug(getMessages()); debug(sendTo(1, 2, [1, 2])); debug(sendTo(2, 3, \"x\")); debug(sendAll(4, {a: 1})); debug(sendTo(0, 1, 1)); debug(getMessages(1)); debug(getMessages(-1)); debug(getMessages(99));\n"
        }
        "setRegister" | "getRegister" | "getRegisters" | "deleteRegister" => {
            "debug(getRegisters()); debug(setRegister(\"a\", 1)); debug(setRegister(\"b\", [1, 2])); debug(getRegister(\"a\")); deleteRegister(\"b\"); debug(getRegisters()); debug(getRegister(\"zz\"));\n"
        }
        _ => return None,
    })
}

fn probe_scenario(id: String, kind: &str, code: &str, version: u8) -> Value {
    let leek = |id: i64, farmer: i64, ai: Value| {
        json!({
            "id": id, "name": format!("P{id}"), "farmer": farmer, "level": 150,
            "life": 2500, "tp": 14, "mp": 5, "strength": 300, "agility": 150, "wisdom": 100,
            "resistance": 50, "science": 120, "magic": 80, "frequency": 200 - id, "cores": 20,
            "ram": 20, "weapons": [37, 47, 108], "chips": [1, 4, 73, 59, 84, 20, 32],
            "ai": ai,
        })
    };
    let ai = json!({"files": {"probe.leek": code}, "version": version});
    let quiet = json!({"files": {"quiet.leek": "debug(getTurn());"}, "version": 4});
    let teams = if kind == "battle_royale" {
        json!([
            {"entities": [leek(1, 1, ai)]},
            {"entities": [leek(2, 2, quiet.clone())]},
            {"entities": [leek(3, 3, quiet)]},
        ])
    } else {
        json!([
            {"entities": [leek(1, 1, ai), leek(2, 1, quiet.clone())]},
            {"entities": [leek(3, 2, quiet.clone()), leek(4, 2, quiet)]},
        ])
    };
    json!({
        "id": id, "type": kind,
        "context": if kind == "battle_royale" { "battle_royale" } else { "garden" },
        "seed": 4242, "max_turns": 2, "teams": teams,
    })
}

fn category_name(c: Category) -> &'static str {
    match c {
        Category::Entity => "entity",
        Category::Weapon => "weapon",
        Category::Chip => "chip",
        Category::Field => "field",
        Category::Fight => "fight",
        Category::Util => "util",
        Category::Network => "network",
    }
}

/// The per-function probes.
fn probes() -> Vec<Value> {
    let mut out = Vec::new();
    for info in &FUNCTIONS {
        let mut arities: Vec<usize> = info.signatures.iter().map(|s| s.params.len()).collect();
        arities.sort_unstable();
        arities.dedup();
        let code =
            special_probe(info.name).map_or_else(|| probe_code(info.name, &arities), str::to_owned);
        let version = if info.max_version.is_some() { 3 } else { 4 };
        for kind in ["farmer", "battle_royale"] {
            out.push(probe_scenario(
                format!(
                    "probe/{}/{}-{kind}",
                    category_name(info.category),
                    info.name
                ),
                kind,
                &code,
                version,
            ));
        }
    }
    out
}
