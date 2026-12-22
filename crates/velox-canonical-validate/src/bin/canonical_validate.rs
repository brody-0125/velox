use std::{fs, io::Read, path::Path};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    if args.len() != 3 {
        return Err("usage: canonical_validate INPUT_YAML NEW_OUTPUT_DIRECTORY".into());
    }
    let mut source = Vec::new();
    fs::File::open(&args[1])?
        .take(1024 * 1024 + 1)
        .read_to_end(&mut source)?;
    if source.len() > 1024 * 1024 {
        return Err("canonical file exceeds 1 MiB".into());
    }
    let doc = velox_canonical_validate::validate_yaml(std::str::from_utf8(&source)?)
        .map_err(|e| format!("{e:?}"))?;
    let (data, sha) =
        velox_canonical_validate::build_artifact_with_sha256(&doc).map_err(|e| format!("{e:?}"))?;
    let out = Path::new(&args[2]);
    fs::create_dir(out)?;
    fs::write(out.join("canonical-model.json"), data)?;
    fs::write(
        out.join("canonical-model.sha256"),
        format!("{sha}  canonical-model.json\n"),
    )?;
    Ok(())
}
