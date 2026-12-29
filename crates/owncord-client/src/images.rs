//! Pictures from the server and, with consent, from other sites: decoding
//! under limits and the fetching, caching `ImageStore` (D-18, IMG-1..IMG-7,
//! section 8 "Images", D-210), and the previews of pages on other sites
//! (D-211).

pub mod crop;
pub mod decode;
pub(crate) mod photo;
pub mod previews;
pub mod store;

pub use crop::{ChosenPicture, CutPicture, Part, PictureProblem, PictureRules};
pub use decode::{
    DecodeFailure, DecodedImage, Fit, ImageFormat, animate, bmp_to_png, decode, encode_png,
    fit_size, is_bmp, sniff,
};
pub use owncord_transport::Failure as ExternalFailure;
pub use owncord_transport::{MediaReply, TransportError};
pub use previews::{PreviewState, SitePreview, SitePreviews};
pub use store::{
    Animation, AvatarSize, BoxFuture, ImageFailure, ImageKey, ImageSource, ImageState, ImageStore,
    ImageStoreConfig, MAX_EXTERNAL_URL_BYTES, MediaFetch,
};

/// A picture of the call's video as the frame GPUI's `RenderImage` takes.
/// `None` when its bytes do not match its size.
pub fn picture_frame(picture: owncord_voice_api::Picture) -> Option<image::Frame> {
    let (width, height) = (picture.size.width, picture.size.height);
    image::RgbaImage::from_raw(width, height, picture.bgra).map(image::Frame::new)
}
