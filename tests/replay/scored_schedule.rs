//! Single-process composition for checkouts with the measurement receiver.
mod replay_rule;
mod session;

use std::{
    env,
    io::{self, Write},
    path::Path,
};
use velox_runtime::{io_error, measurement::measurement_replay, read_limited, MAX_CONFIG, MAX_REPLAY};

fn main() -> io::Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [registry, schedule] = args.as_slice() else {
        return Err(io_error("usage: scored_schedule SIGNALS_YAML SCHEDULE_JSONL"));
    };
    let yaml = String::from_utf8(read_limited(Path::new(registry), MAX_CONFIG)?).map_err(io_error)?;
    let bytes = read_limited(Path::new(schedule), MAX_REPLAY)?;
    let decisions = measurement_replay(&yaml, &bytes)?;
    let scored = session::run(&decisions, session::IDENTITY)?;
    io::stdout().lock().write_all(&scored)
}
