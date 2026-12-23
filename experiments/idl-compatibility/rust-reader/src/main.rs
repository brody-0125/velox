use prost::Message;
use std::{env, fs, path::Path};
mod old {
    include!(concat!(env!("OUT_DIR"), "/old/fixture.rs"));
}
mod new {
    include!(concat!(env!("OUT_DIR"), "/new/fixture.rs"));
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = env::args().collect();
    let [_, mode, input, output] = args.as_slice() else {
        return Err("usage: idl-fixture-reader {write|read|inspect} INPUT OUTPUT".into());
    };
    let input = Path::new(input);
    let output = Path::new(output);
    fs::create_dir_all(output)?;
    if mode == "write" {
        let old = old::Observation {
            available: Some(false),
            ..Default::default()
        };
        let new = new::Observation {
            available: Some(false),
            count: Some(u64::MAX),
            quality: Some(77),
            note: Some("future".into()),
        };
        fs::write(output.join("old.pb"), old.encode_to_vec())?;
        fs::write(output.join("new.pb"), new.encode_to_vec())?;
        fs::write(
            output.join("variant.pb"),
            new::Variant {
                observed: Some(new::variant::Observed::FutureLabel("future".into())),
            }
            .encode_to_vec(),
        )?;
        fs::write(
            output.join("missing.pb"),
            old::Observation::default().encode_to_vec(),
        )?;
        for (idx, count) in [0, (1u64 << 53) + 1, u64::MAX].into_iter().enumerate() {
            fs::write(
                output.join(format!("counter{idx}.pb")),
                old::Observation {
                    count: Some(count),
                    ..Default::default()
                }
                .encode_to_vec(),
            )?;
        }
    } else if mode == "read" {
        let missing = old::Observation::decode(fs::read(input.join("missing.pb"))?.as_slice())?;
        let explicit = old::Observation::decode(fs::read(input.join("old.pb"))?.as_slice())?;
        let newer = new::Observation::decode(fs::read(input.join("old.pb"))?.as_slice())?;
        let direct = old::Observation::decode(fs::read(input.join("new.pb"))?.as_slice())?;
        let variant = old::Variant::decode(fs::read(input.join("variant.pb"))?.as_slice())?;
        let mut exact = true;
        for (idx, count) in [0, (1u64 << 53) + 1, u64::MAX].into_iter().enumerate() {
            let data = old::Observation::decode(
                fs::read(input.join(format!("counter{idx}.pb")))?.as_slice(),
            )?;
            exact &= data.count == Some(count);
        }
        fs::write(output.join("new.pb"), direct.encode_to_vec())?;
        fs::write(output.join("variant.pb"), variant.encode_to_vec())?;
        println!("{{\"missing_vs_false\":{},\"uint64_roundtrip\":{},\"old_to_new\":{},\"unknown_enum_old_numeric\":{},\"old_terminal_known_fields\":{},\"new_variant_old_no_known_alternative\":{}}}",
            missing.available.is_none() && explicit.available == Some(false),
            exact, newer.available == Some(false) && newer.note.is_none(),
            direct.quality.ok_or("quality missing")?,
            direct.available == Some(false) && direct.count == Some(u64::MAX),
            variant.observed.is_none());
    } else if mode == "inspect" {
        let newer = new::Observation::decode(fs::read(input.join("new.pb"))?.as_slice())?;
        let variant = new::Variant::decode(fs::read(input.join("variant.pb"))?.as_slice())?;
        println!("{{\"new_field_survives_binary_relay\":{},\"unknown_enum_survives_binary_relay\":{},\"new_variant_survives_binary_relay\":{}}}",
            newer.note.as_deref() == Some("future"),
            newer.quality == Some(77),
            variant.observed == Some(new::variant::Observed::FutureLabel("future".into())));
    } else {
        return Err("unknown mode".into());
    }
    Ok(())
}
