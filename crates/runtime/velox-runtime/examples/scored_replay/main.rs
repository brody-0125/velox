//! Offline consumer of the finite measurement receiver's decision stream.
#[cfg(feature = "jit")]
#[path = "../../src/replay_rule.rs"]
mod replay_rule;
#[cfg(feature = "jit")]
mod session;

#[cfg(feature = "jit")]
use std::{
    env,
    io::{self, Write},
    path::Path,
};
#[cfg(feature = "jit")]
use velox_runtime::{io_error, read_limited, MAX_REPLAY};

#[cfg(feature = "jit")]
fn main() -> io::Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [decisions] = args.as_slice() else {
        return Err(io_error("usage: scored_replay DECISIONS_JSONL"));
    };
    let bytes = read_limited(Path::new(decisions), MAX_REPLAY)?;
    let scored = session::run(&bytes, session::IDENTITY)?;
    io::stdout().lock().write_all(&scored)
}

#[cfg(not(feature = "jit"))]
fn main() -> std::io::Result<()> {
    Err(std::io::Error::other("scored replay requires jit"))
}
