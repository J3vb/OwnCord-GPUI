//! Generates the protocol constants from `schema/schema.json`, a byte copy of
//! OwnCord's `protocol/schema.json` at the commit in `schema/OWNCORD_COMMIT`
//! (docs/architecture/05-protocol.md section 5.1). The output goes to `OUT_DIR` and is
//! never committed or edited by hand.
//!
//! Generated: `PROTOCOL_EPOCH`, `OWNCORD_COMMIT`, `ClientMsgType`,
//! `ServerMsgType`, one enum per closed `enums` entry, `RestErrorCode`,
//! `WsErrorCode`, and `permissions` from `schema/permissions.json`, which
//! `scripts/update-protocol.sh` reads from the server. The build fails (no panic: `main` returns an error) when an
//! entry lacks a field, a wire value repeats within its list, two wire values
//! map to the same Rust name, or the pinned commit is not a full SHA-1.

use serde_json::{Map, Value};
use std::collections::BTreeSet;
use std::error::Error;
use std::fmt::Write as _;
use std::path::PathBuf;

type BuildResult<T> = Result<T, Box<dyn Error>>;

fn main() -> BuildResult<()> {
    println!("cargo::rerun-if-changed=schema/schema.json");
    println!("cargo::rerun-if-changed=schema/OWNCORD_COMMIT");
    println!("cargo::rerun-if-changed=schema/permissions.json");

    let raw = std::fs::read_to_string("schema/schema.json")?;
    let schema: Value = serde_json::from_str(&raw)?;
    let commit = std::fs::read_to_string("schema/OWNCORD_COMMIT")?;
    let commit = commit.trim();
    if commit.len() != 40 || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("schema/OWNCORD_COMMIT must hold one full 40-hex commit id".into());
    }

    let mut out = String::new();
    let epoch = schema
        .get("protocol_epoch")
        .and_then(Value::as_u64)
        .ok_or("schema.json: protocol_epoch is missing or not a number")?;
    let epoch = u32::try_from(epoch)?;
    writeln!(
        out,
        "/// The wire epoch this client speaks, sent in `auth` (schema `protocol_epoch`).\n\
         pub const PROTOCOL_EPOCH: u32 = {epoch};\n"
    )?;
    writeln!(
        out,
        "/// The OwnCord commit the schema, fixtures and `owncord-parse` are pinned to (D-23).\n\
         pub const OWNCORD_COMMIT: &str = {commit:?};\n"
    )?;

    let c2s = entries(&schema, "client_to_server")?;
    client_enum(&mut out, c2s)?;
    let s2c = entries(&schema, "server_to_client")?;
    server_enum(&mut out, s2c)?;

    for e in entries(&schema, "enums")? {
        closed_enum(&mut out, object(e, "enums")?)?;
    }

    let codes = schema
        .get("error_codes")
        .ok_or("schema.json: error_codes is missing")?;
    code_enum(
        &mut out,
        entries(codes, "rest")?,
        "RestErrorCode",
        "Codes in the `error` field of a REST (and other HTTP) JSON error body.",
    )?;
    code_enum(
        &mut out,
        entries(codes, "ws")?,
        "WsErrorCode",
        "Codes in the `code` field of a WebSocket `error` or `auth_error` frame.",
    )?;

    let bits = std::fs::read_to_string("schema/permissions.json")?;
    permissions(&mut out, &serde_json::from_str(&bits)?)?;

    let dest = PathBuf::from(std::env::var("OUT_DIR")?).join("generated.rs");
    std::fs::write(dest, out)?;
    Ok(())
}

fn entries<'a>(v: &'a Value, key: &str) -> BuildResult<&'a Vec<Value>> {
    v.get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("schema.json: {key} is missing or not a list").into())
}

fn object<'a>(v: &'a Value, what: &str) -> BuildResult<&'a Map<String, Value>> {
    v.as_object()
        .ok_or_else(|| format!("schema.json: an entry of {what} is not an object").into())
}

fn text<'a>(entry: &'a Map<String, Value>, key: &str, what: &str) -> BuildResult<&'a str> {
    entry
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("schema.json: an entry of {what} has no string \"{key}\"").into())
}

/// `auth_ok` -> `AuthOk`, `BAD_REQUEST` -> `BadRequest`.
fn rust_name(wire: &str) -> BuildResult<String> {
    let mut name = String::new();
    for part in wire.split(['_', '-', '.']).filter(|p| !p.is_empty()) {
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            name.push(first.to_ascii_uppercase());
            name.extend(chars.map(|c| c.to_ascii_lowercase()));
        }
    }
    let valid = name.chars().next().is_some_and(|c| c.is_ascii_uppercase())
        && name.chars().all(|c| c.is_ascii_alphanumeric());
    if valid {
        Ok(name)
    } else {
        Err(format!("schema.json: wire value {wire:?} gives no valid Rust name").into())
    }
}

/// One checked variant: Rust name, wire value, doc text.
struct Variant {
    name: String,
    wire: String,
    doc: String,
}

/// Builds variants and enforces both uniqueness rules for one list.
fn variants(
    list: &[Value],
    what: &str,
    doc: impl Fn(&Map<String, Value>, &str) -> String,
) -> BuildResult<Vec<Variant>> {
    let mut wires = BTreeSet::new();
    let mut names = BTreeSet::new();
    let mut out = Vec::with_capacity(list.len());
    for e in list {
        let e = object(e, what)?;
        let wire = text(e, "wire", what)?;
        let name = rust_name(wire)?;
        if !wires.insert(wire.to_string()) {
            return Err(format!("schema.json: {what}: wire value {wire:?} repeats").into());
        }
        if !names.insert(name.clone()) {
            return Err(format!("schema.json: {what}: two wire values map to {name}").into());
        }
        out.push(Variant {
            doc: doc(e, wire),
            name,
            wire: wire.to_string(),
        });
    }
    if out.is_empty() {
        return Err(format!("schema.json: {what} is empty").into());
    }
    Ok(out)
}

fn note_doc(e: &Map<String, Value>, wire: &str) -> String {
    match e.get("note").and_then(Value::as_str) {
        Some(note) => format!("`{wire}`: {}", note.replace('\n', " ")),
        None => format!("`{wire}`"),
    }
}

/// The common part of every generated enum: type, `ALL`, `as_str`,
/// `from_wire`, `Display`.
fn enum_head(out: &mut String, name: &str, doc: &str, vs: &[Variant]) -> BuildResult<()> {
    writeln!(out, "#[doc = {doc:?}]")?;
    writeln!(
        out,
        "#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]"
    )?;
    writeln!(out, "pub enum {name} {{")?;
    for v in vs {
        writeln!(out, "    #[doc = {:?}]\n    {},", v.doc, v.name)?;
    }
    writeln!(out, "}}\n")?;
    writeln!(out, "impl {name} {{")?;
    writeln!(out, "    /// Every value, in schema order.")?;
    writeln!(out, "    pub const ALL: &'static [{name}] = &[")?;
    for v in vs {
        writeln!(out, "        {name}::{},", v.name)?;
    }
    writeln!(out, "    ];\n")?;
    writeln!(out, "    /// The value on the wire.")?;
    writeln!(
        out,
        "    pub const fn as_str(self) -> &'static str {{\n        match self {{"
    )?;
    for v in vs {
        writeln!(out, "            {name}::{} => {:?},", v.name, v.wire)?;
    }
    writeln!(out, "        }}\n    }}\n")?;
    writeln!(
        out,
        "    /// Parses a wire value; `None` for one this build does not know."
    )?;
    writeln!(
        out,
        "    pub fn from_wire(s: &str) -> Option<Self> {{\n        match s {{"
    )?;
    for v in vs {
        writeln!(out, "            {:?} => Some({name}::{}),", v.wire, v.name)?;
    }
    writeln!(out, "            _ => None,\n        }}\n    }}")?;
    Ok(())
}

fn enum_tail(out: &mut String, name: &str) -> BuildResult<()> {
    writeln!(out, "}}\n")?;
    writeln!(
        out,
        "impl core::fmt::Display for {name} {{\n    \
         fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {{\n        \
         f.write_str(self.as_str())\n    }}\n}}\n"
    )?;
    Ok(())
}

fn client_enum(out: &mut String, list: &[Value]) -> BuildResult<()> {
    let what = "client_to_server";
    let vs = variants(list, what, note_doc)?;
    let name = "ClientMsgType";
    enum_head(out, name, "Client-to-server message types.", &vs)?;

    writeln!(
        out,
        "\n    /// How the server times the handler (schema `deadline`)."
    )?;
    writeln!(
        out,
        "    pub const fn deadline(self) -> CommandDeadline {{\n        match self {{"
    )?;
    for (v, e) in vs.iter().zip(list) {
        let e = object(e, what)?;
        let deadline = match text(e, "deadline", what)? {
            "bound" => "Bound",
            "exempt" => "Exempt",
            "handshake" => "Handshake",
            other => {
                return Err(format!("schema.json: {}: unknown deadline {other:?}", v.wire).into());
            }
        };
        writeln!(
            out,
            "            {name}::{} => CommandDeadline::{deadline},",
            v.name
        )?;
    }
    writeln!(out, "        }}\n    }}\n")?;

    writeln!(
        out,
        "    /// The `ready.capabilities` key that gates this command, if any."
    )?;
    writeln!(
        out,
        "    pub const fn capability(self) -> Option<&'static str> {{\n        match self {{"
    )?;
    for (v, e) in vs.iter().zip(list) {
        let e = object(e, what)?;
        match e.get("capability") {
            None => writeln!(out, "            {name}::{} => None,", v.name)?,
            Some(c) => {
                let c = c
                    .as_str()
                    .ok_or_else(|| format!("schema.json: {}: capability not a string", v.wire))?;
                writeln!(out, "            {name}::{} => Some({c:?}),", v.name)?;
            }
        }
    }
    writeln!(out, "        }}\n    }}")?;
    enum_tail(out, name)?;

    writeln!(
        out,
        "/// How the server times a command's handler (schema `deadline`).\n\
         #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]\n\
         pub enum CommandDeadline {{\n    \
         /// Runs under the server's 10 s per-frame deadline.\n    Bound,\n    \
         /// Runs on the connection context, not cut short.\n    Exempt,\n    \
         /// Read by the auth handshake, never by the handler registry.\n    Handshake,\n}}\n"
    )?;
    Ok(())
}

fn server_enum(out: &mut String, list: &[Value]) -> BuildResult<()> {
    let what = "server_to_client";
    let vs = variants(list, what, note_doc)?;
    let name = "ServerMsgType";
    enum_head(out, name, "Server-to-client message types.", &vs)?;
    writeln!(
        out,
        "\n    /// Whether the frame carries or discloses a message body (schema `content`)."
    )?;
    writeln!(
        out,
        "    pub const fn carries_content(self) -> bool {{\n        match self {{"
    )?;
    for (v, e) in vs.iter().zip(list) {
        let e = object(e, what)?;
        let content = e
            .get("content")
            .and_then(Value::as_bool)
            .ok_or_else(|| format!("schema.json: {}: content is not a bool", v.wire))?;
        writeln!(out, "            {name}::{} => {content},", v.name)?;
    }
    writeln!(out, "        }}\n    }}")?;
    enum_tail(out, name)
}

fn closed_enum(out: &mut String, e: &Map<String, Value>) -> BuildResult<()> {
    let what = "enums";
    let wire_name = text(e, "name", what)?;
    let name = text(e, "ts", what)?;
    rust_name(name)?;
    let values = e
        .get("values")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("schema.json: enum {wire_name} has no values"))?;
    let vs = variants(values, wire_name, note_doc)?;
    let doc = format!("The closed set `{wire_name}` of the protocol schema.");
    enum_head(out, name, &doc, &vs)?;
    enum_tail(out, name)
}

/// `"KickMembers": "0x40000"` -> `KICK_MEMBERS`.
fn permissions(out: &mut String, bits: &Map<String, Value>) -> BuildResult<()> {
    writeln!(
        out,
        "/// The bits of a role's `permissions`, as the server names them.\npub mod permissions {{"
    )?;
    let mut seen = 0_u64;
    for (name, bit) in bits {
        let bit = bit.as_str().and_then(|b| b.strip_prefix("0x"));
        let bit = bit.ok_or_else(|| format!("permissions.json: {name} is no 0x number"))?;
        let bit = u64::from_str_radix(bit, 16)?;
        if !bit.is_power_of_two() || seen & bit != 0 {
            return Err(format!("permissions.json: {name} is not a bit of its own").into());
        }
        seen |= bit;
        let mut constant = String::new();
        for c in name.chars() {
            if c.is_ascii_uppercase() && !constant.is_empty() {
                constant.push('_');
            }
            constant.push(c.to_ascii_uppercase());
        }
        writeln!(
            out,
            "    /// `{name}`.\n    pub const {constant}: u64 = {bit:#x};"
        )?;
    }
    writeln!(out, "}}\n")?;
    Ok(())
}

fn code_enum(out: &mut String, list: &[Value], name: &str, doc: &str) -> BuildResult<()> {
    let vs = variants(list, name, note_doc)?;
    enum_head(out, name, doc, &vs)?;
    enum_tail(out, name)
}
