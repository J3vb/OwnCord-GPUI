//! How this crate writes: atomic replacement, versioned documents, the writer
//! task, the data folders and the files that are not documents.

pub mod atomic;
pub mod blobs;
pub(crate) mod clean_up;
pub mod document;
pub mod logs;
pub mod part_file;
pub mod paths;
pub mod theme_pictures;
pub mod writer;
