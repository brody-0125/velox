//! Convert a local YAML fixture to JSON for metadata-only integration checks.
use std::io::{self, Write};
use velox_canonical_validate::{parse_config_yaml, read_config_yaml};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().collect();
    if args.len() != 2 {
        return Err("usage: normalize_fixture_yaml INPUT_YAML".into());
    }
    let source = read_config_yaml(&args[1])?;
    let metadata: serde_json::Value = parse_config_yaml(&source)?;
    let mut out = io::stdout().lock();
    serde_json::to_writer_pretty(&mut out, &metadata)?;
    out.write_all(b"\n")?;
    Ok(())
}
