//! Convert a local YAML fixture to JSON for metadata-only integration checks.
use std::{
    fs::File,
    io::{self, Read, Write},
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().collect();
    if args.len() != 2 {
        return Err("usage: normalize_fixture_yaml INPUT_YAML".into());
    }
    let mut source = Vec::new();
    File::open(&args[1])?
        .take(1024 * 1024 + 1)
        .read_to_end(&mut source)?;
    if source.len() > 1024 * 1024 {
        return Err("fixture exceeds 1 MiB".into());
    }
    let metadata: serde_json::Value = serde_yaml::from_slice(&source)?;
    let mut out = io::stdout().lock();
    serde_json::to_writer_pretty(&mut out, &metadata)?;
    out.write_all(b"\n")?;
    Ok(())
}
