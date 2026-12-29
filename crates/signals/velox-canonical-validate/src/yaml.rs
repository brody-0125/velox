//! One bounded YAML profile for the registry, VSS overlay and fixture normalizer.
use crate::CanonicalError;
use serde::de::DeserializeOwned;
use serde_saphyr::{budget, options, DuplicateKeyPolicy, MergeKeyPolicy, NonFiniteFloatPolicy};
use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

pub const MAX_YAML_BYTES: usize = 1024 * 1024;
const TOO_LARGE: &str = "configuration YAML exceeds 1 MiB";

/// Limit reads even for inputs without a useful file length.
pub fn read_config_yaml(path: impl AsRef<Path>) -> io::Result<String> {
    read_bounded(File::open(path)?)
}

fn read_bounded(reader: impl Read) -> io::Result<String> {
    let mut input = String::new();
    reader
        .take(MAX_YAML_BYTES as u64 + 1)
        .read_to_string(&mut input)?;
    if input.len() > MAX_YAML_BYTES {
        return Err(io::Error::new(io::ErrorKind::InvalidData, TOO_LARGE));
    }
    Ok(input)
}

/// Decode a single configuration document. Apply domain validation to the result separately.
pub fn parse_config_yaml<T: DeserializeOwned>(input: &str) -> Result<T, CanonicalError> {
    if input.len() > MAX_YAML_BYTES {
        return Err(CanonicalError::InvalidYaml {
            reason: TOO_LARGE.into(),
        });
    }
    let options = options! {
        budget: budget! {
            max_documents: 1,
            max_anchors: 0,
            max_aliases: 0,
            max_depth: 32,
            max_nodes: 65_536,
            max_total_scalar_bytes: MAX_YAML_BYTES,
        },
        duplicate_keys: DuplicateKeyPolicy::Error,
        merge_keys: MergeKeyPolicy::Error,
        reject_unsupported_tags: true,
        reject_tagged_field_names: true,
        non_finite_float_policy: NonFiniteFloatPolicy::RejectAlways,
        with_snippet: false,
    };
    serde_saphyr::from_str_with_options(input, options).map_err(|err| {
        // Parser diagnostics may contain field names or source excerpts.
        let mut reason = String::from("invalid or unsupported configuration YAML");
        if let Some(loc) = err.location() {
            reason.push_str(&format!(" at line {}, column {}", loc.line(), loc.column()));
        }
        CanonicalError::InvalidYaml { reason }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn rejects_ambiguous_or_expanding_documents() {
        for input in [
            "mode: a\nmode: b",
            "items: [{id: 1, 'id': 1}]",
            "a: 1\n---\nb: 2",
            "one: &x value\ntwo: *x",
            "one: &x value",
            "<<: {mode: a}\nmode: b",
            "name: !unrecognized value",
            "value: .inf",
            "value: .nan",
        ] {
            assert!(parse_config_yaml::<Value>(input).is_err(), "{input}");
        }
        assert!(parse_config_yaml::<f64>(".inf").is_err());
    }

    #[test]
    fn errors_do_not_echo_parser_input() {
        let err = parse_config_yaml::<Value>("private-sample: [").unwrap_err();
        assert!(matches!(err, CanonicalError::InvalidYaml { .. }));
        assert!(!err.to_string().contains("private-sample"));
    }

    #[test]
    fn structural_limits_apply_below_the_file_size_limit() {
        let deep = format!("{}1{}", "[".repeat(40), "]".repeat(40));
        let wide = format!("[{}1]", "1,".repeat(65_536));
        for text in [deep, wide] {
            assert!(text.len() < MAX_YAML_BYTES);
            assert!(parse_config_yaml::<Value>(&text).is_err());
        }
    }

    #[test]
    fn exact_file_limit_is_shared_by_reader_and_in_memory_parser() {
        let mut doc = format!("x: 1\n#{}", "a".repeat(MAX_YAML_BYTES - 6));
        assert_eq!(doc.len(), MAX_YAML_BYTES);
        let input = read_bounded(doc.as_bytes()).unwrap();
        assert_eq!(parse_config_yaml::<Value>(&input).unwrap()["x"], 1);
        doc.push_str("ab");
        let mut remaining = doc.as_bytes();
        assert_eq!(
            read_bounded(&mut remaining).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(remaining, b"b");
        assert!(parse_config_yaml::<Value>(&doc[..MAX_YAML_BYTES + 1]).is_err());
        assert!(read_bounded(&[0xff][..]).is_err());
    }
}
