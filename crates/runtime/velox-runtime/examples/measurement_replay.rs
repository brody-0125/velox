//! Run a finite synthetic measurement schedule without SHM or network I/O.
use std::{
    env,
    io::{self, Write},
    path::Path,
};
use velox_runtime::{io_error, measurement::measurement_replay, read_limited, MAX_REPLAY};

fn main() -> io::Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [registry, schedule] = args.as_slice() else {
        return Err(io_error(
            "usage: measurement_replay SIGNALS_YAML SCHEDULE_JSONL",
        ));
    };
    let catalog = velox_canonical_validate::read_config_yaml(Path::new(registry))?;
    let bytes = read_limited(Path::new(schedule), MAX_REPLAY)?;
    io::stdout()
        .lock()
        .write_all(&measurement_replay(&catalog, &bytes)?)
}
