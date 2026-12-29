//! Single-process composition for checkouts with the measurement receiver.
mod replay_rule;
mod session;

use std::{
    env,
    io::{self, Write},
    path::Path,
};
use velox_runtime::{
    io_error, measurement::measurement_replay, read_limited, MAX_CONFIG, MAX_REPLAY,
};

fn main() -> io::Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let (paths, name) = match args.as_slice() {
        [flag, rule] if flag == "--rule-wasm" => (None, Some(rule)),
        [registry, schedule] => (Some((registry, schedule)), None),
        [registry, schedule, rule] => (Some((registry, schedule)), Some(rule)),
        _ => return Err(io_error("expected registry and schedule or --rule-wasm NAME")),
    };
    let rule = match name.map(|s| s.to_str()) {
        None | Some(Some("identity")) => session::IDENTITY,
        Some(Some("trap")) => {
            r#"(module (func (export "evaluate") (param i32) (result i32) unreachable))"#
        }
        _ => return Err(io_error("unknown fixture rule")),
    };
    let Some((registry, schedule)) = paths else {
        return io::stdout()
            .lock()
            .write_all(&wat::parse_str(rule).map_err(io_error)?);
    };
    let yaml = String::from_utf8(read_limited(Path::new(registry), MAX_CONFIG)?)
        .map_err(io_error)?;
    let bytes = read_limited(Path::new(schedule), MAX_REPLAY)?;
    let decisions = measurement_replay(&yaml, &bytes)?;
    let scored = session::run(&decisions, rule)?;
    io::stdout().lock().write_all(&scored)
}
