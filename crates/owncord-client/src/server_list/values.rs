//! The tags and regions a server can choose from.

/// The values of a list in their order, each with its code there.
macro_rules! listed {
    ($(#[$doc:meta])* $name:ident { $($value:ident = $code:literal,)* }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        #[allow(missing_docs, reason = "each is its code")]
        pub enum $name { $($value,)* }

        impl $name {
            /// All of them, in the order they are shown.
            pub const ALL: &[Self] = &[$(Self::$value,)*];

            /// What the list calls it.
            pub fn code(self) -> &'static str {
                match self { $(Self::$value => $code,)* }
            }

            /// The one the list calls `code`.
            pub(super) fn of(code: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|v| v.code() == code)
            }
        }
    };
}

listed! {
    /// What a server is about.
    Tag {
        Gaming = "gaming",
        Community = "community",
        Friends = "friends",
        Roleplay = "roleplay",
        Esports = "esports",
        Streaming = "streaming",
        Music = "music",
        Art = "art",
        MoviesTv = "movies-tv",
        Anime = "anime",
        Books = "books",
        Technology = "technology",
        Programming = "programming",
        Science = "science",
        Education = "education",
        LanguageLearning = "language-learning",
        Sports = "sports",
        Hobbies = "hobbies",
    }
}

listed! {
    /// Where a server is.
    Region {
        Europe = "EU",
        NorthAmerica = "NA",
        SouthAmerica = "SA",
        Asia = "AS",
        Oceania = "OC",
        Africa = "AF",
    }
}
