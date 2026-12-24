//! The shapes of the server's frames and replies: which keys an object has
//! and of what kind their values are, without any value.
//!
//! `fixtures/server-shapes.json` is recorded from the real server by the
//! `server_shapes` scenario (`crates/owncord-realserver-tests`). The fake
//! server is checked against it (`tests/shapes.rs`), so the fake cannot
//! drift into sending what only this client expects, and the real-server run
//! checks that the recording still holds.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use serde_json::Value;

/// What the server documents but no scenario can cause: `retry_after_ms`
/// comes only from a server too busy to take a connection.
const UNRECORDABLE: &[&str] = &["error: retry_after_ms: unknown key"];

/// The frames no scenario causes. Each gets a reason; one that is recorded
/// after all comes off the list (`what_is_listed_as_unrecorded_is_not_recorded`).
const UNRECORDED: &[(&str, &str)] = &[
    ("command_reply", "only a server with a plugin sends it"),
    ("plugin_broadcast", "only a server with a plugin sends it"),
    (
        "message_link_previews",
        "the server reads a page on the internet for it, which the tests do not use",
    ),
];

/// Marks a key some objects of its kind do not have.
const ABSENT: &str = "absent";

/// Key to the kinds its value was seen with.
type Keys = BTreeMap<String, BTreeSet<String>>;

/// One frame type's or reply's objects by path (`""` is the payload itself,
/// `threads[].thread` a nested one). A list of plain values is the path of
/// its items with the one key `*`.
type Shape = BTreeMap<String, Keys>;

/// Shapes by frame type, or by the name of a REST reply.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Shapes(BTreeMap<String, Shape>);

/// The kind of a value. The two layouts the server writes a time in are kinds
/// of their own: the layout is part of the contract.
fn kind(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(_) => "number",
        Value::Array(_) => "list",
        Value::Object(_) => "object",
        Value::String(s) => {
            let digits_as_zero: String = s
                .chars()
                .map(|c| if c.is_ascii_digit() { '0' } else { c })
                .collect();
            if digits_as_zero == "0000-00-00 00:00:00" {
                "stored time"
            } else if digits_as_zero.starts_with("0000-00-00T00:00:00") {
                "rfc3339 time"
            } else {
                "string"
            }
        }
    }
}

fn join(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_owned()
    } else {
        format!("{path}.{key}")
    }
}

fn observe(shape: &mut Shape, path: &str, v: &Value) {
    match v {
        Value::Object(o) => {
            let seen = shape.contains_key(path);
            let keys = shape.entry(path.to_owned()).or_default();
            for (k, kinds) in keys.iter_mut() {
                if !o.contains_key(k) {
                    kinds.insert(ABSENT.to_owned());
                }
            }
            for (k, v) in o {
                let new = !keys.contains_key(k);
                let kinds = keys.entry(k.clone()).or_default();
                kinds.insert(kind(v).to_owned());
                if seen && new {
                    kinds.insert(ABSENT.to_owned());
                }
            }
            for (k, v) in o {
                observe(shape, &join(path, k), v);
            }
        }
        Value::Array(items) => {
            let path = format!("{path}[]");
            for i in items {
                match i {
                    Value::Object(_) => observe(shape, &path, i),
                    plain => {
                        shape
                            .entry(path.clone())
                            .or_default()
                            .entry("*".to_owned())
                            .or_default()
                            .insert(kind(plain).to_owned());
                    }
                }
            }
        }
        _ => {}
    }
}

impl Shapes {
    /// The recording of the real server.
    ///
    /// # Panics
    ///
    /// When the checked-in fixture is not valid.
    pub fn recorded() -> Self {
        #[allow(clippy::expect_used, reason = "a checked-in fixture; tests only")]
        let map: BTreeMap<String, BTreeMap<String, BTreeMap<String, String>>> =
            serde_json::from_str(include_str!("../fixtures/server-shapes.json"))
                .expect("fixtures/server-shapes.json");
        let kinds = |k: String| k.split('|').map(str::to_owned).collect();
        let keys = |m: BTreeMap<String, String>| -> Keys {
            m.into_iter().map(|(k, v)| (k, kinds(v))).collect()
        };
        let shape = |m: BTreeMap<String, _>| -> Shape {
            m.into_iter().map(|(path, k)| (path, keys(k))).collect()
        };
        Self(map.into_iter().map(|(n, s)| (n, shape(s))).collect())
    }

    /// Where `payload` of `name` has a key or a kind of value the real
    /// server was never seen to send; also a name that was not recorded,
    /// unless [`UNRECORDED`] says why. A key left out is not reported.
    pub fn foreign(name: &str, payload: &Value) -> Vec<String> {
        static RECORDED: LazyLock<Shapes> = LazyLock::new(Shapes::recorded);
        if UNRECORDED.iter().any(|(listed, _)| *listed == name) {
            return Vec::new();
        }
        let mut one = Self::default();
        one.observe(name, payload);
        let mut differences = one.differences(&RECORDED);
        differences.retain(|d| !d.contains(": absent, ") && !UNRECORDABLE.contains(&d.as_str()));
        differences
    }

    /// Adds one payload of frame type (or reply) `name`.
    pub fn observe(&mut self, name: &str, payload: &Value) {
        observe(self.0.entry(name.to_owned()).or_default(), "", payload);
    }

    /// The names observed.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }

    /// The fixture's text: per key the kinds, `|` between them.
    pub fn to_json(&self) -> String {
        let map: BTreeMap<_, BTreeMap<_, BTreeMap<_, _>>> = self
            .0
            .iter()
            .map(|(name, shape)| {
                let paths = shape.iter().map(|(path, keys)| {
                    let keys = keys.iter().map(|(k, kinds)| {
                        let kinds: Vec<&str> = kinds.iter().map(String::as_str).collect();
                        (k, kinds.join("|"))
                    });
                    (path, keys.collect())
                });
                (name, paths.collect())
            })
            .collect();
        let mut text = serde_json::to_string_pretty(&map).unwrap_or_default();
        text.push('\n');
        text
    }

    /// What `self` has that `recorded` does not: a frame type, a key, a kind
    /// of value, or a key left out that the recording always has.
    pub fn differences(&self, recorded: &Self) -> Vec<String> {
        let mut out = Vec::new();
        for (name, shape) in &self.0 {
            let Some(rec) = recorded.0.get(name) else {
                out.push(format!("{name}: not recorded"));
                continue;
            };
            for (path, keys) in shape {
                let at = |k: &str| format!("{name}: {}", join(path, k));
                // An object the recording never saw is reported at its
                // parent's key (another kind) or below as unknown keys.
                let Some(rec) = rec.get(path) else {
                    out.extend(keys.keys().map(|k| format!("{}: unknown key", at(k))));
                    continue;
                };
                for (k, kinds) in keys {
                    match rec.get(k) {
                        None => out.push(format!("{}: unknown key", at(k))),
                        Some(rec) => {
                            for kind in kinds.difference(rec) {
                                out.push(format!("{}: {kind}, recorded {rec:?}", at(k)));
                            }
                        }
                    }
                }
                for (k, kinds) in rec {
                    if !keys.contains_key(k) && !kinds.contains(ABSENT) {
                        out.push(format!("{}: absent, recorded {kinds:?}", at(k)));
                    }
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn of(payloads: &[Value]) -> Shapes {
        let mut s = Shapes::default();
        for p in payloads {
            s.observe("x", p);
        }
        s
    }

    #[test]
    fn a_different_shape_is_reported_and_different_values_are_not() {
        let rec = of(&[
            json!({"at": "2026-12-16 10:00:00", "rows": [{"id": 1, "note": "a"}], "ids": [1]}),
            json!({"at": "2026-12-17 10:00:00", "rows": [{"id": 2}], "ids": []}),
        ]);
        let same = json!({"at": "2027-01-01 00:00:00", "rows": [{"id": 9}], "ids": [5, 6]});
        assert_eq!(
            of(std::slice::from_ref(&same)).differences(&rec),
            Vec::<String>::new()
        );

        for (bad, says) in [
            (json!({"at": "2026-12-16T10:00:00Z"}), "x: at: rfc3339 time"),
            (json!({"rows": [{"id": null}]}), "x: rows[].id: null"),
            (
                json!({"rows": [{"id": 1, "nope": 1}]}),
                "x: rows[].nope: unknown key",
            ),
            (json!({"rows": [{"note": "a"}]}), "x: rows[].id: absent"),
            (
                json!({"rows": [{"id": 1, "note": {"a": 1}}]}),
                "x: rows[].note: object",
            ),
            (json!({"ids": ["1"]}), "x: ids[].*: string"),
        ] {
            let mut p = same.clone();
            for (k, v) in bad.as_object().unwrap() {
                p[k] = v.clone();
            }
            let d = of(&[p]).differences(&rec);
            assert!(d.iter().any(|d| d.starts_with(says)), "{says}: {d:?}");
        }
    }

    #[test]
    fn a_frame_that_was_not_recorded_is_foreign() {
        let nothing = json!({});
        assert_eq!(Shapes::foreign("nope", &nothing), ["nope: not recorded"]);
        for (name, _) in UNRECORDED {
            assert_eq!(Shapes::foreign(name, &nothing), Vec::<String>::new());
        }
    }

    /// Every frame of the protocol is recorded or says why not, and never
    /// both: the list can only get shorter.
    #[test]
    fn what_is_listed_as_unrecorded_is_not_recorded() {
        let recorded = Shapes::recorded();
        let recorded: BTreeSet<&str> = recorded.names().collect();
        let listed: BTreeSet<&str> = UNRECORDED.iter().map(|(name, _)| *name).collect();
        let both: Vec<_> = listed.intersection(&recorded).collect();
        assert!(both.is_empty(), "recorded, take off the list: {both:?}");
        let frames = owncord_proto::ServerMsgType::ALL.iter();
        let neither: Vec<_> = frames
            .map(|t| t.as_str())
            .filter(|t| !recorded.contains(t) && !listed.contains(t))
            .collect();
        assert!(neither.is_empty(), "no scenario for {neither:?}");
    }

    #[test]
    fn a_key_first_seen_later_is_one_that_can_be_absent() {
        let rec = of(&[json!({"a": 1}), json!({"a": 1, "b": 2})]);
        assert_eq!(
            of(&[json!({"a": 3})]).differences(&rec),
            Vec::<String>::new()
        );
    }
}
