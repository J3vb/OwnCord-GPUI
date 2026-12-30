//! Pictures, files, video links and content from other sites.

keys! {
    /// A download was saved; `{name}`.
    DownloadSaved = "Saved {name}";
    /// Opens the saved file.
    DownloadOpen = "Open";
    /// Shows the saved file in the file manager.
    DownloadShowInFolder = "Show in folder";
    /// "Message link copied".
    ToastMessageLinkCopied = "Message link copied";
    /// "Image unavailable": a picture that did not load.
    ImageUnavailable = "Image unavailable";
    /// A picture over the size the client draws.
    ImageTooLarge = "Too large to show here";
    /// A picture whose file the client cannot draw.
    ImageNotShown = "Couldn't show this image.";
    /// "Retry image": loads a failed picture again.
    RetryImage = "Retry image";
    /// "Download" (a file card's button and name, UI-19).
    Download = "Download";
    /// "Downloading {percent}%".
    Downloading = "Downloading {percent}%";
    /// "Expand": shows the rest of a text file in its card.
    FileExpand = "Expand";
    /// "Collapse".
    FileCollapse = "Collapse";
    /// "1 line" under a text file's preview.
    FileLineOne = "{count} line";
    /// "{count} lines".
    FileLines = "{count} lines";
    /// "1+ line": the file has more than the preview holds.
    FileLineMoreOne = "{count}+ line";
    /// "{count}+ lines".
    FileLinesMore = "{count}+ lines";
    /// The preview holds only the start of the file; `{size}`.
    FileCutBytes = "Showing the first {size}. Download the file to see the rest.";
    /// The preview holds only the first `{count}` lines.
    FileCutLines = "Showing the first {count} lines. Download the file to see the rest.";
    /// "Couldn't download the file. Try again.".
    DownloadFailed = "Couldn't download the file. Try again.";
    /// "Couldn't download the file. The server answered {status}. Try again.".
    DownloadFailedStatus = "Couldn't download the file. The server answered {status}. Try again.";
    /// "Couldn't download the file. Check your connection and try again.".
    DownloadNoConnection = "Couldn't download the file. Check your connection and try again.";
    /// "Couldn't download the file. It is too large.".
    DownloadTooLarge = "Couldn't download the file. It is too large.";
    /// "Couldn't save the file. Try another folder, or free up disk space.".
    DownloadNotWritten = "Couldn't save the file. Try another folder, or free up disk space.";
    /// "Copy image" (a picture's menu).
    PictureCopy = "Copy image";
    /// "Copy link".
    PictureCopyLink = "Copy link";
    /// "Open link".
    PictureOpenLink = "Open link";
    /// "Save image".
    PictureSave = "Save image";
    /// Notice after Copy Image.
    PictureCopied = "Image copied";
    /// Notice when Copy Image did not work.
    PictureCopyFailed = "Couldn't copy the image. Try again.";
    /// Notice after Copy Link.
    PictureLinkCopied = "Link copied";
    /// "Spoiler": the cover of a picture or video marked as one, and the
    /// mark on another file's card.
    PictureSpoiler = "Spoiler";
    /// "GIF": the mark on an animated picture.
    GifMark = "GIF";
    /// "Play GIF".
    GifPlay = "Play GIF";
    /// "Pause GIF".
    GifPause = "Pause GIF";
    /// "Trending": the GIFs that are popular now, or a search.
    GifTrending = "Trending";
    /// "Favourites": the GIFs the user saved.
    GifFavorites = "Favourites";
    /// The Favorites tab without any.
    GifFavoritesEmpty = "No favourites yet. Star a GIF to save it here.";
    /// The star of a GIF that is not saved.
    GifFavorite = "Add to favourites";
    /// The star of a saved GIF.
    GifUnfavorite = "Remove from favourites";
    /// Notice: the star did not reach the server.
    GifSaveFailed = "Couldn't update favourites. Try again.";
    /// Notice: the server keeps no more saved GIFs.
    GifSavedFull = "You've reached the limit of saved GIFs. Remove one to add another.";
    /// "Search Klipy" (the GIF search field).
    GifSearch = "Search Klipy";
    /// "Powered by Klipy", which the provider asks for.
    GifAttribution = "Powered by Klipy";
    /// Lets the GIF picker load from the provider's site.
    GifLoad = "Load GIFs from Klipy";
    /// "Loading…" (the GIF picker).
    GifLoading = "Loading…";
    /// A GIF search without a result.
    GifNone = "No GIFs found";
    /// The GIF search did not work.
    GifFailed = "Couldn't load GIFs.";
    /// The server offers no GIFs.
    GifDisabled = "GIFs are turned off on this server.";
    /// "Deleted sticker: Wave": a sticker the server no longer has.
    StickerDeleted = "Deleted sticker: {name}";
    /// "Sticker: Wave": a quote of a sticker message.
    StickerQuote = "Sticker: {name}";
    /// "Play" (an audio clip).
    ClipPlay = "Play";
    /// "Pause" (an audio clip).
    ClipPause = "Pause";
    /// "Mute clips".
    ClipMute = "Mute clips";
    /// "Unmute clips".
    ClipUnmute = "Unmute clips";
    /// "Can't play this file.".
    ClipFailed = "Can't play this file.";
    /// "Open in your video player".
    VideoOpen = "Open in your video player";
    /// "Opening {percent}%".
    VideoOpening = "Opening {percent}%";
    /// "Can't open this video.".
    VideoFailed = "Can't open this video.";
    /// "Can't play this format" (a video this client does not know).
    VideoFormatUnknown = "Can't play this format";
    /// "Play on YouTube".
    YouTubePlay = "Play on YouTube";
    /// "Play on YouTube opens your browser".
    YouTubeNote = "Play on YouTube opens your browser";
    /// "Play here" (a video that plays in its message).
    YouTubePlayHere = "Play here";
    /// "Open in your browser" (under a video that plays in its message).
    YouTubeOpenBrowser = "Open in your browser";
    /// "YouTube video" (a video card without a title).
    YouTubeFallbackTitle = "YouTube video";
    /// "Preview unavailable" (a page preview from another site failed).
    PreviewFailed = "Preview unavailable";
    /// "Retry preview".
    PreviewRetry = "Retry preview";
    /// "Load external content from {host}" (an item from another site that
    /// has not loaded, UI-21).
    ExternalLoad = "Load external content from {host}";
    /// "Zoom in" (image viewer, UI-22).
    ViewerZoomIn = "Zoom in";
    /// "Zoom out".
    ViewerZoomOut = "Zoom out";
    /// "{percent}%": the viewer's zoom.
    ViewerZoom = "{percent}%";
    /// "Fit to window".
    ViewerFit = "Fit to window";
    /// "Copy image".
    ViewerCopy = "Copy image";
    /// "Copy link": the viewer's Copy where the clipboard takes no images.
    ViewerCopyLink = "Copy link";
    /// "Save".
    ViewerSave = "Save";
    /// "Open original in browser".
    ViewerOpen = "Open original in browser";
    /// "Previous image".
    ViewerPrevious = "Previous image";
    /// "Next image".
    ViewerNext = "Next image";
    /// "{index} of {total}".
    ViewerPosition = "{index} of {total}";
    /// "{width} × {height}": a picture's size in pixels.
    ViewerDimensions = "{width} \u{d7} {height}";
    /// "Couldn't load the full-size image.".
    ViewerFullFailed = "Couldn't load the full-size image.";
    /// "Leaving OwnCord": the question before a link opens.
    LeavingTitle = "Leaving OwnCord";
    /// Beside the link's text.
    LeavingTextSays = "The text says";
    /// Beside the link's address.
    LeavingGoesTo = "It goes to";
    /// The link's text is an address of its own.
    LeavingOtherSite = "The text names another site than the one this link goes to.";
    /// The address has characters that look like others, or that do not show.
    LeavingLookAlike = "This address has characters that can make it look like another address.";
    /// The address starts with a name and an @.
    LeavingUserName = "The part before the @ is a name, not the site this link goes to.";
    /// "Always open links to {host}": the tick box.
    LeavingTrust = "Always open links to {host}";
    /// Opens the link.
    LeavingGo = "Go to site";
    /// "Load external content on this server?"
    ExternalConsentTitle = "Load external content on this server?";
    /// The consent dialog's line about the IP address.
    ExternalConsentBody =
        "This content is fetched from your PC, so the site it comes from can see your IP address. Link previews built by your server never need this.";
    /// "Load automatically on this server".
    ExternalConsentAuto = "Load automatically on this server";
    /// "Ask each time".
    ExternalConsentAsk = "Ask each time";
}
