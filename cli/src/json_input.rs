use std::borrow::Cow;
use std::collections::HashSet;
use std::fmt;
use std::mem;

use jpatch::{Operation, Patch};
use serde::de::{self, Deserialize, DeserializeOwned, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::Value;

pub fn document(bytes: &[u8]) -> serde_json::Result<Value> {
    decode(bytes, restore_keys)
}

pub fn unique_document(bytes: &[u8]) -> serde_json::Result<Value> {
    serde_json::from_slice::<UniqueMembers>(bytes)?;
    document(bytes)
}

pub fn patch(bytes: &[u8]) -> serde_json::Result<Patch> {
    serde_json::from_slice::<UniqueMembers>(bytes)?;
    decode(bytes, |patch: &mut Patch| {
        for operation in patch {
            match operation {
                Operation::Add { value, .. }
                | Operation::Replace { value, .. }
                | Operation::Test { value, .. } => restore_keys(value),
                Operation::Remove { .. } | Operation::Move { .. } | Operation::Copy { .. } => {}
            }
        }
    })
}

// Validate the original JSON before deserializing into types that collapse duplicate keys.
struct UniqueMembers;

impl<'de> Deserialize<'de> for UniqueMembers {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(Self)
    }
}

impl<'de> Visitor<'de> for UniqueMembers {
    type Value = Self;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("JSON with unique object member names")
    }

    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self, M::Error> {
        let mut names = HashSet::new();
        while let Some(name) = map.next_key::<String>()? {
            if names.contains(&name) {
                return Err(de::Error::custom(format_args!(
                    "duplicate object member {name:?}"
                )));
            }
            names.insert(name);
            map.next_value::<Self>()?;
        }
        Ok(self)
    }

    fn visit_seq<S: SeqAccess<'de>>(self, mut sequence: S) -> Result<Self, S::Error> {
        while sequence.next_element::<Self>()?.is_some() {}
        Ok(self)
    }

    fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_str<E: de::Error>(self, _: &str) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_unit<E: de::Error>(self) -> Result<Self, E> {
        Ok(self)
    }
}

fn decode<T: DeserializeOwned>(
    bytes: &[u8],
    restore: impl FnOnce(&mut T),
) -> serde_json::Result<T> {
    let escaped = escape_keys(bytes);
    let mut value = serde_json::from_slice(&escaped)?;
    if matches!(escaped, Cow::Owned(_)) {
        restore(&mut value);
    }
    Ok(value)
}

// Serde JSON uses a $-prefixed object key to carry arbitrary-precision numbers.
// Double the leading $ of input keys to keep them distinct from that marker.
// In valid JSON, only a member name can be followed by a colon. Serde JSON
// still validates the syntax and decodes every string and number.
fn escape_keys(bytes: &[u8]) -> Cow<'_, [u8]> {
    let mut output = Vec::new();
    let mut copied = 0;
    let mut input = bytes.iter().copied().enumerate();
    while let Some((open, _)) = input.find(|&(_, byte)| byte == b'"') {
        let mut escaped = false;
        let Some((close, _)) = input.find(|&(_, byte)| {
            let closing_quote = !escaped && byte == b'"';
            escaped = !escaped && byte == b'\\';
            closing_quote
        }) else {
            break;
        };

        let start = open + 1;
        let contents = &bytes[start..close];
        if (contents.starts_with(b"$") || contents.starts_with(br"\u0024"))
            && bytes[close + 1..].trim_ascii_start().starts_with(b":")
        {
            output.extend_from_slice(&bytes[copied..start]);
            output.push(b'$');
            copied = start;
        }
    }
    if copied == 0 {
        Cow::Borrowed(bytes)
    } else {
        output.extend_from_slice(&bytes[copied..]);
        Cow::Owned(output)
    }
}

fn restore_keys(value: &mut Value) {
    match value {
        Value::Object(object) => {
            *object = mem::take(object)
                .into_iter()
                .map(|(mut key, mut child)| {
                    if key.starts_with("$$") {
                        key.remove(0);
                    }
                    restore_keys(&mut child);
                    (key, child)
                })
                .collect();
        }
        Value::Array(items) => items.iter_mut().for_each(restore_keys),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::escape_keys;

    #[test]
    fn escapes_dollar_keys_without_rewriting_strings() {
        let input = br#"{"$schema" : "$value", "text":"\"$key\": 0", "\u0024$next":1}"#;
        let expected = br#"{"$$schema" : "$value", "text":"\"$key\": 0", "$\u0024$next":1}"#;
        assert_eq!(escape_keys(input).as_ref(), expected);
    }
}
