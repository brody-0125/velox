//! Score decisions in event order. The measurement receiver owns all clock,
//! recovery, binding and source-generation transitions.
use super::replay_rule;
use serde_json::{json, Value};
use std::io;
use velox_runtime::{io_error, MAX_REPLAY};

pub const IDENTITY: &str =
    r#"(module (func (export "evaluate") (param i32) (result i32) local.get 0))"#;
const MAX_EVENTS: usize = 16384;

fn positive(v: &Value) -> io::Result<u64> {
    v.as_u64()
        .filter(|&n| n > 0)
        .ok_or_else(|| io_error("invalid source position or index"))
}

fn eligible(row: &Value) -> io::Result<Option<f64>> {
    let input = row.get("input").ok_or_else(|| io_error("missing input"))?;
    if row["time_trusted"] != false
        || !row["now_ns"].is_u64()
        || !row["gateway_epoch"].is_string()
        || !row["views"].is_object()
        || row.get("execution").is_some()
    {
        return Err(io_error("expected unscored logical decision"));
    }
    if input.is_null() {
        if ["session", "sequence", "channel", "ingest_ns"]
            .iter()
            .any(|&key| row.get(key).is_some())
        {
            return Err(io_error("tick carries a delivery"));
        }
        return Ok(None);
    }
    let session = &row["session"];
    let source = positive(&session["source_id"])?;
    let generation = positive(&session["generation"])?;
    let sequence = positive(&row["sequence"])?;
    let channel = row["channel"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| io_error("missing channel"))?;
    if session["authority"] != "fixture" || !row["ingest_ns"].is_u64() {
        return Err(io_error("missing simulation evidence"));
    }
    let view = &row["views"][format!("{source}/{channel}")];
    let state = view["state"].as_str();
    let value = match state {
        Some("fresh") if view["quality"] == "OK" => Some(
            view["value"]
                .as_f64()
                .filter(|v| v.is_finite())
                .ok_or_else(|| io_error("fresh view without value"))?,
        ),
        Some("no_data" | "recovering" | "unavailable")
            if view.get("value") == Some(&Value::Null) && view["quality"] != "OK" =>
        {
            None
        }
        _ => return Err(io_error("inconsistent measurement view")),
    };
    match input["status"].as_str() {
        Some("accepted") => {
            if view["position"] != json!([generation, sequence]) {
                return Err(io_error("accepted position differs from current view"));
            }
            Ok(value)
        }
        Some("ignored" | "rejected") if input["reason"].is_string() => Ok(None),
        _ => Err(io_error("unknown input disposition")),
    }
}

fn rows(bytes: &[u8]) -> impl Iterator<Item = io::Result<Value>> + '_ {
    bytes
        .split(|b| *b == b'\n')
        .filter(|line| !line.is_empty())
        .map(|line| serde_json::from_slice(line).map_err(io_error))
}

pub fn run(bytes: &[u8], rule: &str) -> io::Result<Vec<u8>> {
    use velox_wasm_host::PooledWasmHost;

    if bytes.len() > MAX_REPLAY {
        return Err(io_error("decision stream too large"));
    }
    // Validate the entire stream before loading or running a rule. Do not
    // reorder clock regressions or keep a second list of parsed snapshots.
    let mut previous = 0;
    for (offset, row) in rows(bytes).enumerate() {
        let row = row?;
        let index = positive(&row["event_index"])?;
        if offset >= MAX_EVENTS || index <= previous {
            return Err(io_error("decision count or event order"));
        }
        previous = index;
        eligible(&row)?;
    }
    if previous == 0 {
        return Err(io_error("empty decision stream"));
    }
    let wasm = wat::parse_str(rule).map_err(io_error)?;
    let mut host =
        PooledWasmHost::from_wasm_bytes(&wasm, Default::default(), -1).map_err(io_error)?;
    let mut output = Vec::new();
    for row in rows(bytes) {
        let mut row = row?;
        row["execution"] = match eligible(&row)? {
            None => json!({"status":"skipped"}),
            Some(value) => serde_json::to_value(replay_rule::evaluate(&mut host, value))?,
        };
        row["rule_revision"] = json!(host.telemetry.revision);
        serde_json::to_writer(&mut output, &row)?;
        output.push(b'\n');
        if output.len() > MAX_REPLAY {
            return Err(io_error("scored replay too large"));
        }
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(index: u64) -> Value {
        json!({
            "event_index":index, "now_ns":5, "ingest_ns":1, "gateway_epoch":"sim-a",
            "time_trusted":false, "input":{"status":"accepted"}, "channel":"front_left",
            "sequence":1, "session":{"authority":"fixture","source_id":7,"generation":2},
            "views":{"7/front_left":{"state":"fresh","position":[2,1],"quality":"OK","value":0}}
        })
    }

    #[test]
    fn only_matching_fresh_deliveries_score() {
        let mut delivery = input(1);
        assert_eq!(eligible(&delivery).unwrap(), Some(0.0));
        delivery["sequence"] = json!(2);
        assert!(eligible(&delivery).is_err());
        delivery["input"] = json!({"status":"ignored","reason":"duplicate"});
        assert_eq!(eligible(&delivery).unwrap(), None);
        delivery["input"] = json!({"status":"rejected","reason":"clock_discontinuity"});
        assert_eq!(eligible(&delivery).unwrap(), None);
        let tick = json!({
            "input":null, "views":delivery["views"], "gateway_epoch":"sim-a",
            "now_ns":1, "time_trusted":false
        });
        assert_eq!(eligible(&tick).unwrap(), None);
    }

    #[test]
    fn finite_validation_precedes_scoring() {
        let a = input(2);
        for text in [
            String::new(),
            format!("{a}\n{{"),
            format!("{a}\n{a}"),
            format!("{a}\n{}", input(1)),
        ] {
            assert!(run(text.as_bytes(), IDENTITY).is_err());
        }
    }

    #[test]
    fn deterministic_score_and_ignored_repeat() {
        let mut b = input(2);
        b["input"] = json!({"status":"ignored","reason":"duplicate"});
        let text = format!("{}\n{b}\n", input(1));
        let first = run(text.as_bytes(), IDENTITY).unwrap();
        assert_eq!(first, run(text.as_bytes(), IDENTITY).unwrap());
        let mut scored = rows(&first);
        assert_eq!(scored.next().unwrap().unwrap()["execution"]["score"], 0);
        let next = scored.next().unwrap().unwrap();
        assert_eq!(next["execution"], json!({"status":"skipped"}));
    }
}
