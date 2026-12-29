use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Number, Value};
use std::fmt;

/// Parse one JSON document without losing duplicate object members to last-write-wins.
/// Callers bound the input bytes. Keep serde_json's nesting and trailing-data checks.
pub fn parse_unique_json(bytes: &[u8]) -> serde_json::Result<Value> {
    serde_json::from_slice::<UniqueValue>(bytes).map(|parsed| parsed.0)
}

struct UniqueValue(Value);

impl<'de> Deserialize<'de> for UniqueValue {
    fn deserialize<D: Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        de.deserialize_any(UniqueVisitor).map(Self)
    }
}

struct UniqueVisitor;

impl<'de> Visitor<'de> for UniqueVisitor {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("JSON with unique object member names")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut input: A) -> Result<Value, A::Error> {
        let mut object = Map::new();
        while let Some(name) = input.next_key::<String>()? {
            if object.contains_key(&name) {
                return Err(de::Error::custom("duplicate object member"));
            }
            object.insert(name, input.next_value::<UniqueValue>()?.0);
        }
        Ok(Value::Object(object))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut input: A) -> Result<Value, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = input.next_element::<UniqueValue>()? {
            items.push(item.0);
        }
        Ok(Value::Array(items))
    }

    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_bool<E>(self, b: bool) -> Result<Value, E> {
        Ok(Value::Bool(b))
    }

    fn visit_i64<E>(self, n: i64) -> Result<Value, E> {
        Ok(n.into())
    }

    fn visit_u64<E>(self, n: u64) -> Result<Value, E> {
        Ok(n.into())
    }

    fn visit_f64<E: de::Error>(self, n: f64) -> Result<Value, E> {
        Number::from_f64(n)
            .map(Value::Number)
            .ok_or_else(|| E::custom("non-finite number"))
    }

    fn visit_str<E>(self, s: &str) -> Result<Value, E> {
        Ok(Value::String(s.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_json_values_and_checks_each_object_independently() {
        let valid = br#"[{"a":[-1,1.25,18446744073709551615,true,false,null]},{"a":"\u03c0"}]"#;
        assert_eq!(
            parse_unique_json(valid).unwrap(),
            serde_json::from_slice::<Value>(valid).unwrap()
        );
        let err = parse_unique_json(br#"[{"private-name":1,"private-\u006eame":1}]"#).unwrap_err();
        assert!(err.to_string().contains("duplicate object member"));
        assert!(!err.to_string().contains("private-name"));
    }

    #[test]
    fn preserves_document_and_nesting_limits() {
        let deep = format!("{}0{}", "[".repeat(130), "]".repeat(130));
        for invalid in ["[] true", "1e999", "{\"a\":}", &deep] {
            assert!(parse_unique_json(invalid.as_bytes()).is_err());
        }
    }
}
