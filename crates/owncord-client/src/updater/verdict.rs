//! What a signed manifest means for this install: nothing newer, an offer,
//! or a release that waits for a server or for its turn.

use std::cmp::Ordering;

use jiff::Timestamp;
use semver::Version;
use sha2::{Digest as _, Sha256};

use super::UpdateError;
use super::manifest::{Manifest, Package};

/// What is known about a saved server's protocol epoch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerEpoch {
    /// The server's key, which is what one without a name goes by.
    pub key: String,
    /// The server's name as the user sees it.
    pub name: String,
    /// The epoch it last said it speaks; `None` until it was heard.
    pub epoch: Option<u32>,
}

/// A newer release this install can have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    /// Its version.
    pub version: Version,
    /// Its page, with the notes and the files.
    pub notes_url: String,
    /// The version in use is no longer supported.
    pub required: bool,
    /// What the app can install by itself; `None` when this install is
    /// updated another way.
    pub package: Option<Package>,
    /// The end date of its manifest in Unix seconds; after it the offer is
    /// too old to take.
    pub until: i64,
}

impl Offer {
    /// Its page, when it is one to open.
    #[must_use]
    pub fn page(&self) -> Option<&str> {
        Some(self.notes_url.as_str()).filter(|url| url.starts_with("https://"))
    }
}

/// What a check found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// The app is the newest version.
    UpToDate,
    /// A newer version can be installed.
    Offer(Offer),
    /// A newer version would not work with these servers yet.
    WaitsForServers {
        /// The newer version.
        offer: Offer,
        /// Key and name of the servers it cannot talk to, as far as is
        /// known.
        servers: Vec<(String, String)>,
    },
    /// A newer version is being handed out in steps; not here yet.
    LaterInRollout,
}

/// This install, as far as a check needs it.
#[derive(Debug, Clone)]
pub(super) struct Install<'a> {
    pub version: &'a Version,
    /// The epoch this version speaks.
    pub epoch: u32,
    /// The target it can install by itself.
    pub target: Option<&'a str>,
    /// Its random id for staged rollouts.
    pub id: &'a str,
}

/// Whether `manifest` may be used at all: this channel's, not expired and
/// not older than one accepted before (`seen` is its sequence).
pub(super) fn accept(
    manifest: &Manifest,
    channel: &str,
    now: Timestamp,
    seen: u64,
) -> Result<(), UpdateError> {
    if manifest.channel != channel {
        return Err(UpdateError::NotSigned);
    }
    if manifest.expires <= now {
        return Err(UpdateError::Expired);
    }
    if manifest.sequence < seen {
        return Err(UpdateError::Replayed);
    }
    Ok(())
}

/// What an accepted manifest means for `install`. `asked`: the user did, so
/// the release does not wait for its turn.
pub(super) fn judge(
    manifest: Manifest,
    install: &Install<'_>,
    servers: &[ServerEpoch],
    asked: bool,
) -> Verdict {
    // Two builds of one version are the same version.
    if manifest.version.cmp_precedence(install.version).is_le() {
        return Verdict::UpToDate;
    }
    // A release of another epoch cannot talk to a server that has not moved,
    // and one never heard from counts as such. Nor is it known whether a
    // server still takes an epoch before its own, which matters when a
    // release goes back.
    let next = manifest.protocol_epoch;
    let strangers: Vec<(String, String)> = servers
        .iter()
        .filter(|s| match next.cmp(&install.epoch) {
            Ordering::Equal => false,
            Ordering::Greater => s.epoch.is_none_or(|e| e < next),
            Ordering::Less => s.epoch.is_none_or(|e| e != next),
        })
        .map(|s| (s.key.clone(), s.name.clone()))
        .collect();
    let required = manifest
        .min_supported_version
        .as_ref()
        .is_some_and(|min| install.version < min);
    let turn = bucket(install.id, &manifest.rollout.salt) < manifest.rollout.percent;
    if !(asked || required || turn) {
        return Verdict::LaterInRollout;
    }
    let mut platforms = manifest.platforms;
    let offer = Offer {
        version: manifest.version,
        notes_url: manifest.notes_url,
        required,
        package: install.target.and_then(|t| platforms.remove(t)),
        until: manifest.expires.as_second(),
    };
    if strangers.is_empty() {
        Verdict::Offer(offer)
    } else {
        Verdict::WaitsForServers {
            offer,
            servers: strangers,
        }
    }
}

/// The place of an install in a rollout, 0 to 99: the same for one release,
/// another for the next.
fn bucket(id: &str, salt: &str) -> u8 {
    let hash = Sha256::new()
        .chain_update(id.as_bytes())
        .chain_update(salt.as_bytes())
        .finalize();
    let place = match hash[..] {
        [a, b, ..] => u16::from_be_bytes([a, b]) % 100,
        _ => 0,
    };
    u8::try_from(place).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    fn manifest() -> Manifest {
        serde_json::from_value(serde_json::json!({
            "channel": "stable",
            "version": "1.2.0",
            "sequence": 7,
            "expires": "2027-03-01T00:00:00Z",
            "protocol_epoch": 2,
            "notes_url": "https://github.com/J3vb/OwnCord-GPUI/releases/tag/v1.2.0",
            "platforms": { "here": { "url": "u", "size": 1, "sha256": "" } },
        }))
        .unwrap()
    }

    fn judged(m: Manifest, running: &str, servers: &[ServerEpoch], asked: bool) -> Verdict {
        let install = Install {
            version: &version(running),
            epoch: 2,
            target: Some("here"),
            id: "0123",
        };
        judge(m, &install, servers, asked)
    }

    /// The servers that hold back `m` for version 1.0.0.
    fn waits_for(m: Manifest, all: &[ServerEpoch]) -> Vec<String> {
        match judged(m, "1.0.0", all, true) {
            Verdict::WaitsForServers { offer, servers } => {
                assert_eq!(offer.version, version("1.2.0"));
                servers.into_iter().map(|(_, name)| name).collect()
            }
            other => panic!("nothing waits: {other:?}"),
        }
    }

    fn server(name: &str, epoch: Option<u32>) -> ServerEpoch {
        ServerEpoch {
            key: format!("{name}.example"),
            name: name.into(),
            epoch,
        }
    }

    #[test]
    fn only_a_newer_version_is_offered() {
        for same_or_newer in ["1.2.0", "1.2.0+7", "1.2.1", "2.0.0-rc.1"] {
            let got = judged(manifest(), same_or_newer, &[], true);
            assert_eq!(got, Verdict::UpToDate, "{same_or_newer}");
        }
        for older in ["1.1.9", "1.2.0-rc.1", "0.0.0"] {
            let got = judged(manifest(), older, &[], true);
            assert!(matches!(got, Verdict::Offer(_)), "{older}");
        }
    }

    #[test]
    fn a_manifest_that_is_old_expired_or_another_channels_is_refused() {
        let now = |text: &str| text.parse::<Timestamp>().unwrap();
        let early = now("2027-02-01T00:00:00Z");
        let check = |channel, at, seen| accept(&manifest(), channel, at, seen);
        assert_eq!(check("stable", early, 7), Ok(()));
        assert_eq!(check("stable", early, 8), Err(UpdateError::Replayed));
        assert_eq!(check("beta", early, 0), Err(UpdateError::NotSigned));
        let end = now("2027-03-01T00:00:00Z");
        assert_eq!(check("stable", end, 0), Err(UpdateError::Expired));
    }

    #[test]
    fn a_new_epoch_waits_for_every_saved_server() {
        let next = Manifest {
            protocol_epoch: 3,
            ..manifest()
        };
        let mut servers = [
            server("Home", Some(3)),
            server("Club", Some(2)),
            server("Old", None),
        ];
        assert_eq!(waits_for(next.clone(), &servers), ["Club", "Old"]);
        servers[1].epoch = Some(3);
        servers[2].epoch = Some(4);
        assert!(matches!(
            judged(next, "1.0.0", &servers, true),
            Verdict::Offer(_)
        ));
        // The same epoch asks nothing of the servers.
        let behind = [server("Old", None)];
        assert!(matches!(
            judged(manifest(), "1.0.0", &behind, true),
            Verdict::Offer(_)
        ));
    }

    #[test]
    fn a_release_that_goes_back_an_epoch_waits_for_the_servers_that_moved_on() {
        let back = Manifest {
            protocol_epoch: 1,
            ..manifest()
        };
        let mut servers = [
            server("Moved", Some(2)),
            server("Stayed", Some(1)),
            server("Old", None),
        ];
        assert_eq!(waits_for(back.clone(), &servers), ["Moved", "Old"]);
        servers[0].epoch = Some(1);
        assert!(matches!(
            judged(back, "1.0.0", &servers[..2], true),
            Verdict::Offer(_)
        ));
    }

    #[test]
    fn a_rollout_goes_by_the_install_until_the_user_asks_or_must_update() {
        let at = |percent| {
            let mut m = manifest();
            m.rollout.percent = percent;
            m
        };
        assert_eq!(judged(at(0), "1.0.0", &[], false), Verdict::LaterInRollout);
        assert!(matches!(
            judged(at(0), "1.0.0", &[], true),
            Verdict::Offer(_)
        ));
        assert!(matches!(
            judged(at(100), "1.0.0", &[], false),
            Verdict::Offer(_)
        ));
        let must = Manifest {
            min_supported_version: Some(version("1.1.0")),
            ..at(0)
        };
        let Verdict::Offer(offer) = judged(must, "1.0.0", &[], false) else {
            panic!("a version that is no longer supported is offered at once");
        };
        assert!(offer.required);
        let places: std::collections::BTreeSet<u8> =
            (0..500).map(|n| bucket(&n.to_string(), "1.2.0")).collect();
        assert!(places.len() > 90 && places.iter().all(|p| *p < 100));
    }

    #[test]
    fn an_install_without_a_package_still_hears_of_the_release() {
        let mut m = manifest();
        m.platforms.clear();
        let Verdict::Offer(offer) = judged(m, "1.0.0", &[], true) else {
            panic!("no offer");
        };
        assert_eq!(offer.package, None);
    }
}
