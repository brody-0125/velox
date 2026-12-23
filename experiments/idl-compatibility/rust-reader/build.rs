use std::{env, path::PathBuf};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out = PathBuf::from(env::var("OUT_DIR")?);
    for version in ["old", "new"] {
        let schema = PathBuf::from("../schemas").join(version);
        let input = schema.join("observation.proto");
        println!("cargo:rerun-if-changed={}", input.display());
        let destination = out.join(version);
        std::fs::create_dir_all(&destination)?;
        prost_build::Config::new()
            .out_dir(destination)
            .compile_protos(&[input], &[schema])?;
    }
    Ok(())
}
