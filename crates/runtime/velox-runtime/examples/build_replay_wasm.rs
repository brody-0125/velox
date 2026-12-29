use std::{fs::OpenOptions, io::Write};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    if args.len() != 3 {
        return Err("usage: build_replay_wasm INPUT_WAT NEW_OUTPUT_WASM".into());
    }
    let bytes = wat::parse_file(&args[1])?;
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&args[2])?
        .write_all(&bytes)?;
    Ok(())
}
