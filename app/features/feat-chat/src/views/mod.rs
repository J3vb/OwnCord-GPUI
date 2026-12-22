//! The shell's views; no business logic.

pub(crate) mod autocomplete;
pub mod chrome;
pub(crate) mod create_thread;
pub mod direct;
pub mod dm_bar;
pub mod dm_data;
pub mod dm_panel;
pub mod dm_people;
pub mod dm_popup;
pub mod dm_requests;
pub mod dm_resize;
pub(crate) mod external;
pub(crate) mod files;
pub(crate) mod group_dialogs;
pub(crate) mod group_dm;
pub(crate) mod kind_row;
pub(crate) mod links;
pub mod message_actions;
pub mod messages;
pub(crate) mod new_message;
pub mod offline;
pub mod panels;
pub(crate) mod pictures;
pub mod pins;
pub mod reaction_picker;
pub(crate) mod reactors;
pub(crate) mod rich;
pub mod search;
pub mod shell;
pub mod status_menu;
pub mod tabs;
pub mod thread_panel;
pub mod voice;

pub use dm_requests::RequestView;
pub use new_message::NewMessageView;
