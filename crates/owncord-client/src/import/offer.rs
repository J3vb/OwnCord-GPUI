//! What the import card lists before anything is imported: the saved
//! servers, from one small file. The rest of the current client's data (its
//! webview storage above all) is read by the import itself.

use super::{
    Found, ImportSource, PROFILES_KEY, SETTINGS_FILE, SavedServer, read_map, read_servers,
};

impl ImportSource {
    /// The current client's saved servers; none when they cannot be read.
    #[must_use]
    pub fn servers(&self) -> Vec<SavedServer> {
        read_map(&self.dir.join(SETTINGS_FILE))
            .and_then(|settings| read_servers(settings.get(PROFILES_KEY)))
            .map(|(servers, _)| servers)
            .unwrap_or_default()
    }

    /// [`ImportSource::read`] for the `offered` servers: those the user saw
    /// and said yes to, whatever the current client saved since.
    #[must_use]
    pub fn read_offered(&self, offered: Vec<SavedServer>) -> Found {
        Found {
            servers: offered,
            ..self.read()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::old_client;
    use super::*;

    /// The offer lists what a full read finds, without the other files.
    #[test]
    fn the_offer_needs_the_settings_file_alone() {
        let dir = old_client("offer");
        let all = ImportSource::at(dir.path().to_path_buf()).read();
        for file in std::fs::read_dir(dir.path()).unwrap() {
            let file = file.unwrap();
            if file.file_name() == SETTINGS_FILE {
                continue;
            }
            if file.file_type().unwrap().is_dir() {
                std::fs::remove_dir_all(file.path()).unwrap();
            } else {
                std::fs::remove_file(file.path()).unwrap();
            }
        }
        let source = ImportSource::at(dir.path().to_path_buf());
        assert_eq!(source.servers().len(), 2);
        assert_eq!(source.servers(), all.servers);
        dir.write(SETTINGS_FILE, "{");
        assert!(source.servers().is_empty(), "unreadable: no offer");
    }

    /// Edge case: the current client changes its list while the card is
    /// open. The servers shown are imported, with the pins of now.
    #[test]
    fn an_import_takes_the_servers_that_were_offered() {
        let dir = old_client("offered");
        let source = ImportSource::at(dir.path().to_path_buf());
        let offered = source.servers();
        dir.write(SETTINGS_FILE, "{}");
        let found = source.read_offered(offered.clone());
        assert_eq!(found.servers, offered);
        assert_eq!(found.cert_pins, source.read().cert_pins);
        assert!(!found.cert_pins.certs.is_empty());
    }
}
