//! `getLoadout(json)`: a loadout file's text turned into equipment the AI can pass to
//! `setLoadout`, as the reference's `LoadoutClass` (generator 12d7f60) reads it: items named by
//! id or by name (with or without the `weapon_` / `chip_` prefix), unknown items reported once,
//! capital by characteristic, components with their slot and wanted bonuses.

use std::collections::HashSet;

use leekwars_engine::catalog::Catalog;
use serde_json::{Map, Value as Json, json};

/// Characteristics of a loadout's capital, in the reference's `Entity.STAT_NAMES`.
pub(crate) const STAT_NAMES: [&str; 12] = [
    "life",
    "strength",
    "wisdom",
    "agility",
    "resistance",
    "science",
    "magic",
    "frequency",
    "tp",
    "mp",
    "cores",
    "ram",
];

/// Longest loadout name, in code points.
const NAME_MAX_LENGTH: usize = 60;
/// Component slots.
const COMPONENT_SLOTS: i64 = 8;

/// A console line `getLoadout` writes: an error, or a warning.
pub(crate) struct Note {
    /// An error line (else a warning).
    pub error: bool,
    /// The text.
    pub text: String,
}

/// The loadouts of a JSON text (one object, or an array when it describes several, a
/// `{loadouts: […]}` envelope unwrapped), items turned into ids; `None` with an error note when
/// it is not JSON or describes none. Unknown items are left out, with one warning.
pub(crate) fn read(catalog: &Catalog, text: &str) -> (Option<Json>, Vec<Note>) {
    let mut notes = Vec::new();
    // No JSON value at all (Jackson's missing node) describes no equipment; it is not invalid.
    let blank = text.trim_matches([' ', '\t', '\n', '\r']).is_empty();
    let parsed = if blank {
        Ok(Json::Null)
    } else {
        serde_json::from_str::<Json>(text)
    };
    let Ok(data) = parsed else {
        notes.push(Note {
            error: true,
            text: "getLoadout : JSON invalide".to_owned(),
        });
        return (None, notes);
    };
    let data = match data {
        Json::Object(ref o) if o.get("loadouts").is_some_and(Json::is_array) => {
            o["loadouts"].clone()
        }
        d => d,
    };
    let mut unknown = Vec::new();
    let result = match &data {
        Json::Array(entries) => Json::Array(
            entries
                .iter()
                .filter_map(Json::as_object)
                .map(|e| normalize(catalog, e, &mut unknown))
                .collect(),
        ),
        Json::Object(o) => normalize(catalog, o, &mut unknown),
        _ => {
            notes.push(Note {
                error: true,
                text: "getLoadout : aucun équipement dans ce JSON".to_owned(),
            });
            return (None, notes);
        }
    };
    if !unknown.is_empty() {
        notes.push(Note {
            error: false,
            text: format!(
                "getLoadout : objets inconnus ignorés : {}",
                unknown.join(", ")
            ),
        });
    }
    (Some(result), notes)
}

/// One loadout, in `getCurrentLoadout`'s format (same reading as the site's loadout import).
fn normalize(catalog: &Catalog, source: &Map<String, Json>, unknown: &mut Vec<String>) -> Json {
    let name = match source.get("name") {
        Some(Json::String(s)) => java_trim(s).chars().take(NAME_MAX_LENGTH).collect(),
        _ => String::new(),
    };
    let weapon = |raw: &Json| {
        resolve(
            raw,
            Some("weapon_"),
            |id| catalog.weapon(id).is_some(),
            |n| catalog.weapon_named(n),
        )
    };
    let chip = |raw: &Json| {
        resolve(
            raw,
            Some("chip_"),
            |id| catalog.chip(id).is_some(),
            |n| catalog.chip_named(n),
        )
    };
    let weapons = items(source.get("weapons"), &weapon, unknown);
    let forgotten = items(source.get("forgotten_weapons"), &weapon, unknown);
    let chips = items(source.get("chips"), &chip, unknown);

    let mut components = Vec::new();
    let mut used_slots = HashSet::new();
    let mut used_templates = HashSet::new();
    if let Some(Json::Array(list)) = source.get("components") {
        for c in list.iter().filter_map(Json::as_object) {
            let raw = c
                .get("item")
                .or_else(|| c.get("template"))
                .or_else(|| c.get("name"));
            let template = raw.and_then(|r| {
                resolve(
                    r,
                    None,
                    |id| catalog.is_component(id),
                    |n| catalog.component_named(n),
                )
            });
            let Some(template) = template else {
                unknown.push(label(raw));
                continue;
            };
            // A template is equipped once.
            if !used_templates.insert(template) {
                continue;
            }
            let slot = c.get("slot").or_else(|| c.get("index"));
            let mut s = slot.and_then(int_value).map_or(-1, i64::from);
            if !(0..COMPONENT_SLOTS).contains(&s) || used_slots.contains(&s) {
                s = 0;
                while used_slots.contains(&s) {
                    s += 1;
                }
            }
            if s >= COMPONENT_SLOTS {
                continue;
            }
            used_slots.insert(s);
            // The wanted alteration: `bonuses` when present (a getInventory piece, whose
            // `stats` is the total), otherwise `stats` (the export format).
            let wanted = if c.contains_key("bonuses") {
                c.get("bonuses")
            } else {
                c.get("stats")
            };
            let mut stats = Map::new();
            if let Some(Json::Object(w)) = wanted {
                for (stat, v) in w {
                    let value = to_double(Some(v));
                    if value.is_finite() && value.abs() < 1e9 {
                        let rounded = java_round(value);
                        if rounded != 0 {
                            stats.insert(stat.clone(), json!(rounded));
                        }
                    }
                }
            }
            components.push(json!({ "slot": s, "item": template, "stats": stats }));
        }
    }

    // Capital invested: `capitals` (getCurrentLoadout, whose `stats` is the total), otherwise
    // `stats` (the export format).
    let source_stats = if source.contains_key("capitals") {
        source.get("capitals")
    } else {
        source.get("stats")
    };
    let mut stats = Map::new();
    for stat in STAT_NAMES {
        let capital = to_double(source_stats.and_then(|s| s.get(stat)));
        let v = if capital.is_finite() {
            capital.floor().clamp(0.0, 1e9) as i64
        } else {
            0
        };
        stats.insert(stat.to_owned(), json!(v));
    }
    json!({
        "name": name,
        "weapons": weapons,
        "forgotten_weapons": forgotten,
        "chips": chips,
        "components": components,
        "stats": stats,
    })
}

/// The ids of a list of items, each once, in order; unknown ones are noted.
fn items(
    list: Option<&Json>,
    resolver: &dyn Fn(&Json) -> Option<i32>,
    unknown: &mut Vec<String>,
) -> Vec<i32> {
    let mut out = Vec::new();
    let Some(Json::Array(list)) = list else {
        return out;
    };
    let mut seen = HashSet::new();
    for raw in list {
        match resolver(raw) {
            None => unknown.push(label(Some(raw))),
            Some(id) if seen.insert(id) => out.push(id),
            Some(_) => {}
        }
    }
    out
}

/// How an unknown item is reported: a string as is, anything else as JSON.
fn label(raw: Option<&Json>) -> String {
    match raw {
        None => "null".to_owned(),
        Some(Json::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

/// An item named by its id (a number, or a string of 1 to 9 digits) or by its name, with or
/// without `prefix`; `None` when unknown.
fn resolve(
    raw: &Json,
    prefix: Option<&str>,
    exists: impl Fn(i32) -> bool,
    by_name: impl Fn(&str) -> Option<i32>,
) -> Option<i32> {
    match raw {
        Json::Number(n) => {
            let id = i32::try_from(n.as_i64()?).ok()?;
            exists(id).then_some(id)
        }
        Json::String(s) => {
            let name = java_trim(s);
            if (1..=9).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_digit()) {
                let id: i32 = name.parse().ok()?;
                return exists(id).then_some(id);
            }
            let name = prefix.and_then(|p| name.strip_prefix(p)).unwrap_or(name);
            by_name(name)
        }
        _ => None,
    }
}

/// A slot: a number converted to `int` (Jackson `canConvertToInt` then `asInt`, truncating).
fn int_value(v: &Json) -> Option<i32> {
    let Json::Number(n) = v else { return None };
    if let Some(i) = n.as_i64() {
        return i32::try_from(i).ok();
    }
    let f = n.as_f64()?;
    (f.is_finite() && f >= f64::from(i32::MIN) && f <= f64::from(i32::MAX)).then_some(f as i32)
}

/// A number, or a string that writes one (Java `Double.parseDouble`); NaN otherwise.
fn to_double(v: Option<&Json>) -> f64 {
    match v {
        Some(Json::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Json::String(s)) => {
            let t = java_trim(s);
            // Java accepts a type suffix (`1.5d`, `2f`).
            let t = t.strip_suffix(['d', 'D', 'f', 'F']).unwrap_or(t);
            t.parse::<f64>().unwrap_or(f64::NAN)
        }
        _ => f64::NAN,
    }
}

/// Java `Math.round(double)` (half up), for `|x| < 1e9`.
fn java_round(x: f64) -> i64 {
    (x + 0.5).floor() as i64
}

/// Java `String.trim`: strips the characters up to U+0020 at both ends.
fn java_trim(s: &str) -> &str {
    s.trim_matches(|c: char| c <= ' ')
}
