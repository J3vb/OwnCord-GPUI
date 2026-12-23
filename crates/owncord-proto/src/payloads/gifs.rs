//! GIF search and the user's saved GIFs (OwnCord `docs/api.md`:
//! `GET /gif/search`, `GET /gif/trending` and `/gif/favorites`).

use std::fmt;

use serde::{Deserialize, Serialize};

/// One form of a GIF.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct GifMedia {
    /// Its address on the provider's site.
    pub url: String,
}

/// The forms of a GIF the clients use.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct GifFormats {
    /// The small one, for a grid.
    #[serde(default)]
    pub tinygif: Option<GifMedia>,
    /// The one to send.
    #[serde(default)]
    pub gif: Option<GifMedia>,
}

/// One GIF of a search.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct GifResult {
    /// Its id at the provider.
    #[serde(default)]
    pub id: String,
    /// What it shows; may be empty.
    #[serde(default)]
    pub title: String,
    /// Its forms.
    #[serde(default)]
    pub media_formats: GifFormats,
}

/// `GET /api/v1/gif/search` and `GET /api/v1/gif/trending`: one page.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct GifSearchReply {
    /// The GIFs.
    #[serde(default)]
    pub results: Vec<GifResult>,
    /// Asks for the next page; empty or absent on the last one.
    #[serde(default)]
    pub next: Option<String>,
}

/// A GIF the user saved, and the body of `PUT /api/v1/gif/favorites`.
#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct GifFavorite {
    /// The GIF to send.
    pub url: String,
    /// The small one, for a grid.
    pub preview_url: String,
    /// What it shows; may be empty.
    pub title: String,
}

impl fmt::Debug for GifFavorite {
    /// Sizes only: what a user saves is theirs (LOG-1).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GifFavorite")
            .field("url_len", &self.url.len())
            .field("title_len", &self.title.len())
            .finish_non_exhaustive()
    }
}

/// `GET /api/v1/gif/favorites`, newest first.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct GifFavoritesReply {
    /// The saved GIFs.
    pub favorites: Vec<GifFavorite>,
}
