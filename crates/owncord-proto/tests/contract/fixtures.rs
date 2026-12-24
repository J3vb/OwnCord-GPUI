//! OwnCord's frozen wire transcripts, read and filled in, and what a test
//! asks of one frame.

use owncord_proto::Envelope;
use owncord_proto::payloads::ServerPayload;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

pub(crate) const DIR: &str = env!("CARGO_MANIFEST_DIR");

/// Why a fixture path was refused.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum FixtureError {
    /// The relative path was absolute or climbed out with `..`.
    OutsideFixtures(PathBuf),
    /// No file exists at the resolved path.
    Missing(PathBuf),
    /// The file exists but could not be read as UTF-8 text.
    Unreadable(PathBuf, std::io::ErrorKind),
}

/// Resolves `relative` under `<crate_dir>/fixtures/` and checks that the file
/// exists. Pass `env!("CARGO_MANIFEST_DIR")` as `crate_dir`.
pub(crate) fn fixture_path(crate_dir: &str, relative: &str) -> Result<PathBuf, FixtureError> {
    let rel = Path::new(relative);
    let escapes = rel
        .components()
        .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir));
    if escapes || relative.is_empty() {
        return Err(FixtureError::OutsideFixtures(rel.to_path_buf()));
    }
    let path = Path::new(crate_dir).join("fixtures").join(rel);
    if path.is_file() {
        Ok(path)
    } else {
        Err(FixtureError::Missing(path))
    }
}

/// Reads a fixture as UTF-8 text.
pub(crate) fn read_fixture(crate_dir: &str, relative: &str) -> Result<String, FixtureError> {
    let path = fixture_path(crate_dir, relative)?;
    std::fs::read_to_string(&path).map_err(|err| FixtureError::Unreadable(path, err.kind()))
}

pub(crate) struct Frame {
    pub(crate) journey: String,
    pub(crate) dir: String,
    pub(crate) frame: Value,
}

pub(crate) fn fixtures() -> Vec<Frame> {
    let dir = PathBuf::from(DIR).join("fixtures").join("epoch-2");
    let mut names: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.ends_with(".json"))
        .collect();
    names.sort();
    assert!(names.len() >= 30, "fixtures missing: {names:?}");
    let mut out = Vec::new();
    let mut counter = 0_i64;
    for name in names {
        let text = read_fixture(DIR, &format!("epoch-2/{name}")).unwrap();
        let mut doc: Value = serde_json::from_str(&text).unwrap();
        substitute(&mut doc, &mut counter);
        let journey = doc["journey"].as_str().unwrap().to_string();
        for (_conn, frames) in doc["connections"].as_object().unwrap() {
            for f in frames.as_array().unwrap() {
                out.push(Frame {
                    journey: journey.clone(),
                    dir: f["dir"].as_str().unwrap().to_string(),
                    frame: f["frame"].clone(),
                });
            }
        }
    }
    out
}

/// Replaces `"<name:type>"` placeholders with a value of that JSON type. A
/// `client_message_id` gets the protocol's `<13-digit ms>:<uuid v4>` form.
fn substitute(v: &mut Value, counter: &mut i64) {
    substitute_in(v, "", counter);
}

fn substitute_in(v: &mut Value, key: &str, counter: &mut i64) {
    match v {
        Value::String(s) if key == "client_message_id" && s == "<id:string>" => {
            *counter += 1;
            *v = json!(format!(
                "1794657600000:00000000-0000-4000-8000-{:012}",
                *counter
            ));
        }
        Value::String(s) if s.starts_with('<') && s.ends_with('>') => {
            let kind = s
                .rsplit(':')
                .next()
                .unwrap_or_default()
                .trim_end_matches('>');
            let name = s
                .trim_start_matches('<')
                .split(':')
                .next()
                .unwrap_or_default();
            *counter += 1;
            *v = match (name, kind) {
                (_, "null") => Value::Null,
                ("ts", "string") => json!("2026-12-16 12:00:00"),
                ("clock", "number") => json!(1_794_657_600_000_i64 + *counter),
                (_, "number") => json!(*counter),
                ("id", "string") => json!(format!("00000000-0000-4000-8000-{:012}", *counter)),
                (_, "string") => json!(format!("placeholder-{counter}")),
                other => panic!("unknown placeholder {other:?}"),
            };
        }
        Value::Array(items) => items
            .iter_mut()
            .for_each(|i| substitute_in(i, key, counter)),
        Value::Object(map) => map
            .iter_mut()
            .for_each(|(k, i)| substitute_in(i, k, counter)),
        _ => {}
    }
}

/// Decodes one frame as `T` through the real envelope path.
pub(crate) fn decode_as<T: ServerPayload>(frame: &Value) -> Result<T, String> {
    let text = serde_json::to_string(frame).unwrap();
    let env = Envelope::parse(&text).map_err(|e| e.to_string())?;
    env.decode::<T>().map_err(|e| e.to_string())
}

pub(crate) fn json_type(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

pub(crate) fn shape(v: &Value) -> BTreeMap<String, &'static str> {
    v.as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.clone(), json_type(v)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_paths_outside_fixtures() {
        for bad in ["../Cargo.toml", "/etc/passwd", "a/../../b", ""] {
            assert!(
                matches!(
                    fixture_path(DIR, bad),
                    Err(FixtureError::OutsideFixtures(_))
                ),
                "{bad}"
            );
        }
        assert!(matches!(
            fixture_path(DIR, "nope.txt"),
            Err(FixtureError::Missing(_))
        ));
    }
}
