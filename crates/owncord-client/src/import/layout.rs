//! How the user had arranged the current client: the order of its server tabs
//! and their folders, the folded sidebar groups, and Hide muted channels.
//! What its values mean is ported from J3vb/OwnCord
//! `Client/src/lib/prefs/serverRailLayout.ts`, `Client/src/stores/ui.store.ts`
//! and `Client/src/stores/channelGroups.ts` (AGPL-3.0).

use std::collections::{BTreeMap, BTreeSet};

use owncord_persist::{
    MAX_FOLDER_NAME_CHARS, MAX_LAYOUT_FIELD_BYTES, MAX_LAYOUT_GROUPS, MAX_LAYOUT_SERVERS,
    TabFolder, TabPlace,
};
use serde_json::Value;

use super::server_key;

/// The order of the tabs and their folders, a JSON list.
const TABS_KEY: &str = "owncord:server-rail-layout";
/// The folded groups of one server, a JSON list; the host follows.
const FOLDED: &str = "owncord:collapsed:";
const HIDE_MUTED_KEY: &str = "owncord:settings:hideMutedChannels";
/// The colours a folder can have there, in the order they have here.
const COLORS: [&str; 6] = [
    "#5865f2", "#3ba55d", "#faa61a", "#ed4245", "#eb459e", "#747f8d",
];

/// What was arranged there. Servers are named by our key.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FoundLayout {
    /// The order of the server tabs and their folders.
    pub tabs: Vec<TabPlace>,
    /// The sidebar leaves out the channels the user muted.
    pub hide_muted: bool,
    /// The folded groups per server, by the ids the sidebar gives them here.
    pub folded: BTreeMap<String, BTreeSet<String>>,
}

pub(super) fn read(prefs: &BTreeMap<String, String>) -> FoundLayout {
    FoundLayout {
        tabs: prefs.get(TABS_KEY).map(|t| tabs(t)).unwrap_or_default(),
        hide_muted: prefs.get(HIDE_MUTED_KEY).is_some_and(|v| v == "true"),
        folded: folded(prefs),
    }
}

/// A server named twice counts once, and a folder left empty is none.
fn tabs(json: &str) -> Vec<TabPlace> {
    let Ok(Value::Array(items)) = serde_json::from_str(json) else {
        return Vec::new();
    };
    let mut seen = BTreeSet::new();
    let mut key = |host: &Value| {
        let (key, _) = server_key(host.as_str()?)?;
        (seen.len() < MAX_LAYOUT_SERVERS && seen.insert(key.clone())).then_some(key)
    };
    let mut folders = 0;
    let place = |item: &Value| match item.get("kind")?.as_str()? {
        "server" => key(item.get("host")?).map(TabPlace::Server),
        "folder" => {
            let hosts = item.get("hosts")?.as_array()?;
            let servers: Vec<String> = hosts.iter().filter_map(&mut key).collect();
            if servers.is_empty() {
                return None;
            }
            folders += 1;
            let name = item.get("name").and_then(Value::as_str).unwrap_or_default();
            let color = item.get("color").and_then(Value::as_str);
            let color = COLORS.iter().position(|c| Some(*c) == color);
            Some(TabPlace::Folder(TabFolder {
                id: folders,
                name: name.trim().chars().take(MAX_FOLDER_NAME_CHARS).collect(),
                color: color.and_then(|at| u8::try_from(at).ok()).unwrap_or(0),
                servers,
            }))
        }
        _ => None,
    };
    items.iter().filter_map(place).collect()
}

fn folded(prefs: &BTreeMap<String, String>) -> BTreeMap<String, BTreeSet<String>> {
    let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (name, json) in prefs {
        let key = name.strip_prefix(FOLDED).and_then(server_key);
        let (Some((key, _)), Ok(groups)) = (key, serde_json::from_str::<Vec<String>>(json)) else {
            continue;
        };
        let ids = out.entry(key).or_default();
        for id in groups.iter().filter_map(|g| group_id(g)) {
            if ids.len() < MAX_LAYOUT_GROUPS && id.len() <= MAX_LAYOUT_FIELD_BYTES {
                ids.insert(id);
            }
        }
    }
    out.retain(|_, ids| !ids.is_empty());
    out
}

/// The id our sidebar saves the group under that it calls `theirs`.
fn group_id(theirs: &str) -> Option<String> {
    match theirs {
        // The direct messages are no group of our sidebar.
        "" | "section:dms" => None,
        "section:pinned" => Some("pinned".to_owned()),
        "Voice" => Some("voice".to_owned()),
        // A category of a server that sends no ids goes by its name.
        _ => match theirs.strip_prefix("cat:").map(str::parse::<u64>) {
            Some(Ok(id)) => Some(format!("cat:{id}")),
            _ => Some(format!("name:{theirs}")),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(entries: &[(&str, &str)]) -> FoundLayout {
        let own = |(k, v): &(&str, &str)| ((*k).to_owned(), (*v).to_owned());
        read(&entries.iter().map(own).collect())
    }

    fn server(key: &str) -> TabPlace {
        TabPlace::Server(key.into())
    }

    #[test]
    fn tabs_folders_and_folded_groups_come_under_our_names() {
        let tabs = r##"[
            {"kind":"server","host":"B.example.org:443"},
            {"kind":"folder","id":"x1","name":" Games ","color":"#faa61a","collapsed":true,
             "hosts":["a.example.org","c.example.org:8443"]},
            {"kind":"server","host":"d.example.org"}]"##;
        let layout = found(&[
            (TABS_KEY, tabs),
            (HIDE_MUTED_KEY, "true"),
            (
                "owncord:collapsed:c.example.org:8443",
                r#"["cat:7","Voice","section:pinned","section:dms","Old name"]"#,
            ),
        ]);
        let games = TabPlace::Folder(TabFolder {
            id: 1,
            name: "Games".into(),
            color: 2,
            servers: vec!["a.example.org".into(), "c.example.org:8443".into()],
        });
        assert_eq!(
            layout.tabs,
            [server("b.example.org"), games, server("d.example.org")]
        );
        assert!(layout.hide_muted);
        let groups = ["cat:7", "name:Old name", "pinned", "voice"];
        assert_eq!(
            layout.folded["c.example.org:8443"],
            groups.map(String::from).into()
        );
    }

    /// Edge case: the file is somebody else's. What does not fit is left out,
    /// and nothing goes over what our own file may hold.
    #[test]
    fn a_damaged_or_oversized_layout_leaves_only_what_fits() {
        assert_eq!(
            found(&[
                (TABS_KEY, r#"{"kind":"server"}"#),
                (HIDE_MUTED_KEY, "\"yes\""),
                ("owncord:collapsed:a.example.org", r#"["cat:7",7]"#),
                ("owncord:collapsed:", r#"["cat:7"]"#),
            ]),
            FoundLayout::default()
        );
        let mut items = vec![
            r#"{"kind":"server","host":"a.example.org"}"#.to_owned(),
            r#"{"kind":"server","host":"A.example.org"}"#.to_owned(),
            r#"{"kind":"server","host":"not a host"}"#.to_owned(),
            r#"{"kind":"folder","hosts":["a.example.org"]}"#.to_owned(),
            r#"{"kind":"other"}"#.to_owned(),
            "7".to_owned(),
            format!(
                r#"{{"kind":"folder","name":"{}","color":"red","hosts":["b.example.org",7]}}"#,
                "x".repeat(400)
            ),
        ];
        items.extend(
            (0..MAX_LAYOUT_SERVERS + 9)
                .map(|n| format!(r#"{{"kind":"server","host":"s{n}.example.org"}}"#)),
        );
        let groups: Vec<_> = (1..=MAX_LAYOUT_GROUPS + 9)
            .map(|n| format!("\"cat:{n}\""))
            .chain([format!("\"{}\"", "x".repeat(MAX_LAYOUT_FIELD_BYTES))])
            .rev()
            .collect();
        let layout = found(&[
            (TABS_KEY, &format!("[{}]", items.join(","))),
            (
                "owncord:collapsed:a.example.org",
                &format!("[{}]", groups.join(",")),
            ),
        ]);
        assert_eq!(layout.tabs[0], server("a.example.org"));
        let TabPlace::Folder(folder) = &layout.tabs[1] else {
            panic!("a folder: {:?}", layout.tabs[1]);
        };
        assert_eq!(folder.name.len(), MAX_FOLDER_NAME_CHARS);
        assert_eq!((folder.id, folder.color), (1, 0));
        let mut file = owncord_persist::LayoutFile {
            tabs: layout.tabs,
            ..Default::default()
        };
        assert_eq!(file.tabs.len(), MAX_LAYOUT_SERVERS);
        let own = file.servers.entry("a.example.org".into()).or_default();
        own.folded = layout.folded["a.example.org"].clone();
        assert_eq!(own.folded.len(), MAX_LAYOUT_GROUPS);
        assert!(file.within_bounds());
    }
}
