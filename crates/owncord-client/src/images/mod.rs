//! Pictures from the server and, with consent, from other sites: decoding
//! under limits and the fetching, caching `ImageStore` (D-18, IMG-1..IMG-7,
//! section 8 "Images", D-210), and the previews of pages on other sites
//! (D-211).

pub mod decode;
pub mod previews;
pub mod store;

pub use decode::{
    DecodeFailure, DecodedImage, Fit, ImageFormat, animate, bmp_to_png, decode, encode_png,
    fit_size, sniff,
};
pub use owncord_transport::Failure as ExternalFailure;
pub use owncord_transport::{MediaReply, TransportError};
pub use previews::{PreviewState, SitePreview, SitePreviews};
pub use store::{
    Animation, BoxFuture, ImageFailure, ImageKey, ImageSource, ImageState, ImageStore,
    ImageStoreConfig, MAX_EXTERNAL_URL_BYTES, MediaFetch,
};
