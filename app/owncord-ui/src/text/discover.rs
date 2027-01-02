//! The public server list of the sign-in screen.
//!
//! The words are those of J3vb/OwnCord `Client/src/i18n/discover.ts`
//! (AGPL-3.0).

use gpui::SharedString;
use owncord_client::server_list::{Region, Tag};

use super::{Key, Text, languages};

keys! {
    /// The tab with the saved servers.
    DiscoverMine = "My servers";
    /// The tab with the public ones.
    DiscoverTab = "Discover";
    /// In the empty search field.
    DiscoverSearch = "Search servers";
    /// The fact that names a region.
    DiscoverRegion = "Region";
    /// No tag is chosen.
    DiscoverAnyTag = "All tags";
    /// No language is chosen.
    DiscoverAnyLanguage = "All languages";
    /// No region is chosen.
    DiscoverAnyRegion = "All regions";
    /// The list is on its way.
    DiscoverLoading = "Loading the server list...";
    /// It did not come.
    DiscoverFailed = "The server list could not be loaded.";
    /// Asks for it again.
    DiscoverRetry = "Try again";
    /// Nobody listed a server.
    DiscoverEmpty = "No servers are listed yet.";
    /// The search and the filters leave none.
    DiscoverNoMatch = "No server matches your search.";
    /// How many servers are shown.
    DiscoverCountOne = "{count} server.";
    /// How many servers are shown.
    DiscoverCount = "{count} servers.";
    /// Who runs them.
    DiscoverNote = "Each one is run by its own owner, not by OwnCord.";
    /// Opens the page that says how to list a server.
    DiscoverYours = "List your own server";
    /// Everybody can make an account.
    DiscoverOpen = "Open sign-up";
    /// The owner approves each account.
    DiscoverApproval = "Needs approval";
    /// No server is picked.
    DiscoverNone = "Pick a server to see more about it.";
    /// Whether the picked server answers.
    DiscoverStatus = "Status";
    /// Its address.
    DiscoverAddress = "Address";
    /// Who can make an account.
    DiscoverSignUp = "Sign-up";
    /// Everybody can.
    DiscoverSignUpOpen = "Open to everyone";
    /// The owner approves each one.
    DiscoverSignUpApproval = "The owner approves each account";
    /// The languages spoken there.
    DiscoverLanguages = "Languages";
    /// What the server is about.
    DiscoverTags = "Tags";
    /// What to know before joining.
    DiscoverWarning = "The owner of this server can read your messages. Use a password you don't use anywhere else.";
    /// This app is too old for the server.
    DiscoverNeedsAppUpdate = "This server needs a newer version of OwnCord.";
    /// The server is too old for this app.
    DiscoverNeedsServerUpdate = "This server runs a version that is too old for your OwnCord.";
    /// Goes on to make an account there.
    DiscoverJoin = "Join {name}";
    /// The server is saved already.
    DiscoverSignIn = "Sign in to {name}";
    /// Opens the page that reports it.
    DiscoverReport = "Report this server";
    /// The server is being asked.
    DiscoverChecking = "Checking...";
    /// It answered.
    DiscoverReachable = "Reachable";
    /// It answered, and how fast.
    DiscoverPing = "Reachable \u{B7} {ms} ms";
    /// It gave no answer.
    DiscoverOffline = "Not reachable right now";
    /// A tag.
    TagGaming = "gaming";
    /// A tag.
    TagCommunity = "community";
    /// A tag.
    TagFriends = "friends";
    /// A tag.
    TagRoleplay = "roleplay";
    /// A tag.
    TagEsports = "esports";
    /// A tag.
    TagStreaming = "streaming";
    /// A tag.
    TagMusic = "music";
    /// A tag.
    TagArt = "art";
    /// A tag.
    TagMoviesTv = "movies and TV";
    /// A tag.
    TagAnime = "anime";
    /// A tag.
    TagBooks = "books";
    /// A tag.
    TagTechnology = "technology";
    /// A tag.
    TagProgramming = "programming";
    /// A tag.
    TagScience = "science";
    /// A tag.
    TagEducation = "education";
    /// A tag.
    TagLanguageLearning = "language learning";
    /// A tag.
    TagSports = "sports";
    /// A tag.
    TagHobbies = "hobbies";
    /// A region.
    RegionEurope = "Europe";
    /// A region.
    RegionNorthAmerica = "North America";
    /// A region.
    RegionSouthAmerica = "South America";
    /// A region.
    RegionAsia = "Asia";
    /// A region.
    RegionOceania = "Oceania";
    /// A region.
    RegionAfrica = "Africa";
    /// The certificate asked about is the one in the list.
    CertListed = "This matches the fingerprint in the OwnCord server list.";
    /// It is another one than in the list.
    CertNotListed = "This is not the fingerprint in the OwnCord server list. The server may have a new certificate since the list was last checked. If you are not sure, ask the server's owner.";
}

/// What a tag is called on screen.
#[must_use]
pub fn tag_text(tag: Tag) -> Text {
    Text::new(match tag {
        Tag::Gaming => Key::TagGaming,
        Tag::Community => Key::TagCommunity,
        Tag::Friends => Key::TagFriends,
        Tag::Roleplay => Key::TagRoleplay,
        Tag::Esports => Key::TagEsports,
        Tag::Streaming => Key::TagStreaming,
        Tag::Music => Key::TagMusic,
        Tag::Art => Key::TagArt,
        Tag::MoviesTv => Key::TagMoviesTv,
        Tag::Anime => Key::TagAnime,
        Tag::Books => Key::TagBooks,
        Tag::Technology => Key::TagTechnology,
        Tag::Programming => Key::TagProgramming,
        Tag::Science => Key::TagScience,
        Tag::Education => Key::TagEducation,
        Tag::LanguageLearning => Key::TagLanguageLearning,
        Tag::Sports => Key::TagSports,
        Tag::Hobbies => Key::TagHobbies,
    })
}

/// What a region is called on screen.
#[must_use]
pub fn region_text(region: Region) -> Text {
    Text::new(match region {
        Region::Europe => Key::RegionEurope,
        Region::NorthAmerica => Key::RegionNorthAmerica,
        Region::SouthAmerica => Key::RegionSouthAmerica,
        Region::Asia => Key::RegionAsia,
        Region::Oceania => Key::RegionOceania,
        Region::Africa => Key::RegionAfrica,
    })
}

/// The English name of the language with the two-letter `code`, or the code
/// of one without a name.
#[must_use]
pub fn language_name(code: &str) -> SharedString {
    let found = languages::NAMES.binary_search_by_key(&code, |(code, _)| *code);
    match found.ok().and_then(|ix| languages::NAMES.get(ix)) {
        Some((_, name)) => SharedString::new_static(name),
        None => code.to_owned().into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_language_has_its_english_name_and_an_unknown_one_its_code() {
        let codes: Vec<&str> = languages::NAMES.iter().map(|(code, _)| *code).collect();
        assert!(codes.is_sorted());
        for (code, name) in [
            ("nl", "Dutch"),
            ("aa", "Afar"),
            ("zu", "Zulu"),
            ("xx", "xx"),
        ] {
            assert_eq!(language_name(code), name);
        }
    }
}
