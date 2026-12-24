//! Ids (`D-12`, `TLS-1`, `B1c`): what defines one, and what cites one that
//! nothing defines.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use regex::Regex;

use super::text::File;
use super::{ENTRIES, HISTORY, Problem, pattern};

/// Names of standards, licences and lists that have the form of an id.
const STANDARDS: &[&str] = &[
    "AES", "AGPL", "BSD", "BSL", "CC0", "CVE", "FNV", "GHSA", "GPL", "HKDF-SHA", "HMAC-SHA",
    "HTTP", "IEEE", "ISO", "LGPL", "LLVM", "MPL", "OFL", "P", "RFC", "RUSTSEC", "SHA", "TEST-NET",
    "UTF",
];

/// `D-12`, or `B1c` without the hyphen.
static CITED: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r"\b(?:([A-Z][A-Z0-9]{0,8}(?:-[A-Z]{2,5})?-)\d+|([A-Z]+)\d+[a-z]?\b)")
});

/// Where a document defines an id: a heading, the first cell of a table row
/// (without a hyphen only the budgets, `B1c`: another table may start with X1),
/// and `**TLS-1**` or `**FIL-1..6**` in a list of requirements.
static DEFINED: LazyLock<Regex> = LazyLock::new(|| {
    let row = r"^\| ([A-Z]+-\d+|B\d+[a-z]?) \|";
    let requirement = r"\*\*([A-Z0-9]+)-(\d+)(?:\.\.(\d+))?\*\*";
    pattern(&format!(r"^#+ ([A-Z]+-\d+) |{row}|{requirement}"))
});

/// The ids this repository defines, and their families.
pub struct Ids {
    defined: BTreeSet<String>,
    families: BTreeSet<String>,
}

impl Ids {
    /// Reads them from the documents in `docs/` and from the names of the entry
    /// files. Section 16 shows the form of an entry in a ``` block.
    pub fn read(files: &[File]) -> Self {
        let mut defined = BTreeSet::new();
        for file in files {
            if !file.rel.starts_with("docs/") {
                continue;
            }
            if ENTRIES
                .iter()
                .any(|(folder, _)| file.rel.starts_with(folder))
            {
                defined.extend(super::entries::id(&file.rel).map(str::to_owned));
            } else if !file.rel.starts_with(HISTORY) {
                for (_, line) in file.prose() {
                    define(line, &mut defined);
                }
            }
        }
        let families = defined
            .iter()
            .filter_map(|id| CITED.captures(id).map(|c| family(&c).to_owned()))
            .collect();
        Self { defined, families }
    }

    /// The ids in a line that lead nowhere.
    pub fn problems(&self, (number, line): (usize, &str)) -> Vec<Problem> {
        let mut out = Vec::new();
        for found in CITED.captures_iter(line) {
            let (id, family) = (&found[0], family(&found));
            if self.defined.contains(id) {
                continue;
            }
            if self.families.contains(family) {
                out.push((
                    number,
                    format!("nothing defines {id}; cite the id you mean"),
                ));
            } else if let Some(name) = family.strip_suffix('-')
                && !STANDARDS.contains(&name)
            {
                let what = "is no id of this repository; say it in words, or add the family \
                            of a standard to STANDARDS in xtask/src/docs/ids.rs";
                out.push((number, format!("{id} {what}")));
            }
        }
        out
    }
}

/// `D-` of `D-12`, `B` of `B1c`.
fn family<'a>(found: &regex::Captures<'a>) -> &'a str {
    let part = found.get(1).or_else(|| found.get(2));
    part.map_or("", |part| part.as_str())
}

fn define(line: &str, out: &mut BTreeSet<String>) {
    for found in DEFINED.captures_iter(line) {
        if let Some(id) = found.get(1).or_else(|| found.get(2)) {
            out.insert(id.as_str().to_owned());
        } else {
            let number = |i| found.get(i).and_then(|n| n.as_str().parse::<u32>().ok());
            let first = number(4).unwrap_or(0);
            let ids = first..=number(5).unwrap_or(first);
            out.extend(ids.map(|n| format!("{}-{n}", &found[3])));
        }
    }
}
