//! The sealed envelope shared by Pauli's desk files and
//! riskrt's exposure file.
//!
//! ~~~text
//! { "schema": ..., "body_sha256": ..., "body": { ... } }
//! ~~~
//!
//! The checksum is the SHA-256 of the body written as compact
//! JSON with sorted keys.

use serde::Deserialize;

use serde_json::{Map, Value};

use sha2::{Digest, Sha256};

use super::shown;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    schema: String,

    body_sha256: String,

    body: Value,
}

/// A body whose checksum has been verified.
pub(crate) struct Opened {
    pub(crate) body_sha256: String,

    pub(crate) body: Value,
}

/// Open an envelope that must carry `schema`.
pub(crate) fn open(bytes: &[u8], schema: &str) -> Result<Opened, String> {
    let envelope: Envelope = serde_json::from_slice(bytes)
        .map_err(|error| format!("not a sealed file: {}", shown(&error.to_string(), 120)))?;

    if envelope.schema != schema {
        return Err(format!(
            "schema is {}, expected {schema}",
            shown(&envelope.schema, 64)
        ));
    }

    if digest(&envelope.body)? != envelope.body_sha256 {
        return Err("checksum mismatch, the file is damaged or was edited".to_owned());
    }

    Ok(Opened {
        body_sha256: envelope.body_sha256,

        body: envelope.body,
    })
}

/// Seal a body and write the envelope as indented JSON.
pub(crate) fn seal(schema: &str, body: Value) -> Result<String, String> {
    let mut envelope = Map::new();

    envelope.insert("body_sha256".to_owned(), Value::String(digest(&body)?));

    envelope.insert("body".to_owned(), body);

    envelope.insert("schema".to_owned(), Value::String(schema.to_owned()));

    let mut text = serde_json::to_string_pretty(&Value::Object(envelope))
        .map_err(|error| error.to_string())?;

    text.push('\n');

    Ok(text)
}

/// SHA-256 of a value as compact JSON with sorted keys.
pub(crate) fn digest(value: &Value) -> Result<String, String> {
    let mut bytes = Vec::new();

    canonical(value, &mut bytes)?;

    Ok(format!("{:x}", Sha256::digest(&bytes)))
}

fn canonical(value: &Value, out: &mut Vec<u8>) -> Result<(), String> {
    match value {
        Value::Null => out.extend_from_slice(b"null"),

        Value::Bool(true) => out.extend_from_slice(b"true"),

        Value::Bool(false) => out.extend_from_slice(b"false"),

        Value::Number(number) => {
            if !number.is_u64() && !number.is_i64() {
                return Err("file holds a number that is not an integer".to_owned());
            }

            out.extend_from_slice(number.to_string().as_bytes());
        }

        Value::String(text) => quoted(text, out)?,

        Value::Array(items) => {
            out.push(b'[');

            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(b',');
                }

                canonical(item, out)?;
            }

            out.push(b']');
        }

        Value::Object(map) => {
            let mut entries: Vec<(&String, &Value)> = map.iter().collect();

            entries.sort_by(|a, b| a.0.cmp(b.0));

            out.push(b'{');

            for (index, (key, item)) in entries.into_iter().enumerate() {
                if index > 0 {
                    out.push(b',');
                }

                quoted(key, out)?;

                out.push(b':');

                canonical(item, out)?;
            }

            out.push(b'}');
        }
    }

    Ok(())
}

fn quoted(text: &str, out: &mut Vec<u8>) -> Result<(), String> {
    serde_json::to_writer(out, text).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    use serde_json::json;

    #[test]
    fn seals_and_opens_its_own_envelope() {
        let body = json!({"b": 1, "a": [true, null, "x"], "c": {"z": "1.50", "y": 2}});

        let text = seal("test.schema.v1", body.clone()).unwrap();

        assert!(text.ends_with("}\n"));

        let opened = open(text.as_bytes(), "test.schema.v1").unwrap();

        assert_eq!(opened.body, body);
        assert_eq!(opened.body_sha256, digest(&body).unwrap());
    }

    #[test]
    fn the_digest_is_of_compact_sorted_json() {
        let body = json!({"b": 1, "a": "x"});

        let expected = format!("{:x}", Sha256::digest(br#"{"a":"x","b":1}"#));

        assert_eq!(digest(&body).unwrap(), expected);
    }

    #[test]
    fn refuses_edits_other_schemas_and_fractions() {
        let text = seal("test.schema.v1", json!({"a": "1.50"})).unwrap();

        let edited = text.replace("1.50", "9.50");

        assert!(
            open(edited.as_bytes(), "test.schema.v1")
                .err()
                .unwrap()
                .contains("checksum")
        );

        assert!(
            open(text.as_bytes(), "other.schema.v1")
                .err()
                .unwrap()
                .contains("expected other.schema.v1")
        );

        assert!(open(b"[]", "test.schema.v1").is_err());

        assert!(seal("test.schema.v1", json!({"a": 1.5})).is_err());
    }
}
