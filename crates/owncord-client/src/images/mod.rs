//! Pictures from the server: decoding under limits and the fetching,
//! caching `ImageStore` (D-18, IMG-1..IMG-7, section 8 "Images").

pub mod decode;
pub mod store;

pub use decode::{DecodeFailure, DecodedImage, Fit, ImageFormat, decode, fit_size, sniff};
pub use owncord_transport::{MediaReply, TransportError};
pub use store::{
    BoxFuture, ImageFailure, ImageKey, ImageSource, ImageState, ImageStore, ImageStoreConfig,
    MediaFetch,
};
