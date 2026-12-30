//! `owncord-services` (L4): what the screens of every feature share and
//! that fetches or saves: pictures (people's too), downloads, text files,
//! audio clips, YouTube videos, uploads, GIFs to pick, the microphone for
//! voice messages, updates of the app, the consent for content from other
//! sites, the trusted sites, the look at the running programs, the shared game
//! and song, and opening someone's profile or menu from any screen. The app starts each one once (`init_*`); features read
//! them from GPUI. [`follow_settings`] keeps a place in step with the user's
//! settings.
//!
//! Never: draws a screen; holds business rules (they live in `owncord-core`
//! and `owncord-client`).

pub mod attach;
pub mod avatars;
mod beat;
pub mod clips;
pub mod downloads;
pub mod emoji;
pub mod external;
pub mod games;
pub mod gifs;
pub mod music;
pub mod people;
pub mod picture_upload;
pub mod pictures;
pub mod programs;
pub mod recording;
mod settings;
mod sharing;
pub mod support;
pub mod text_files;
pub mod themes;
pub mod trusted;
pub mod updates;
pub mod uploads;
pub mod youtube;

pub use avatars::{
    Spot, avatar_picture, banner_picture, file_picture, member_picture, moving_picture,
};
pub use beat::Pace;
pub use clips::{Clips, init_clips, init_videos};
pub use downloads::{Downloads, init_downloads};
pub use emoji::{emoji_picture, set_animate_emoji};
pub use external::{ExternalContent, init_external_content, set_shown_embeds, shown_embeds};
pub use games::{GameDesk, GameNow, init_games};
pub use gifs::{GifDesk, init_gifs};
pub use music::{MusicDesk, SongNow, init_music};
pub use people::{
    HidePanel, People, PeopleChat, Person, init_people, open_profile, opens_profile, people_chat,
    person_menu, profile_panel, set_people_chat,
};
pub use picture_upload::{SendPicture, change_picture, init_picture_upload, remove_picture};
pub use pictures::{
    Pictures, follow_reconnects, forget_left_pictures, init_pictures, main_window_gone,
    set_pictures_in_view,
};
pub use recording::{
    init_recording, keep_recording, recording_ender, recording_input, take_recording,
};
pub use settings::follow_settings;
pub use sharing::Now;
pub use support::{SupportDesk, init_support};
pub use text_files::{init_text_files, text_file};
pub use themes::{ThemeDesk, init_themes};
pub use trusted::{
    TrustedServer, TrustedServers, init_trusted_servers, init_trusted_sites, trusted_servers,
    trusted_sites,
};
pub use updates::{Updates, init_updates};
pub use uploads::{UploadActions, init_uploads};
pub use youtube::{YouTube, init_youtube};
