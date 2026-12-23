//! Marked videos, pictures that never show, and the names of files (D-492).

use super::*;

/// A video marked as a spoiler shows neither its poster nor its name until
/// its cover is clicked; the pictures beside it keep their own covers.
#[gpui::test]
fn a_spoiler_video_is_covered_until_the_click(cx: &mut TestAppContext) {
    let ids = ["SPOILER_p0", "SPOILER_end.mp4"];
    let (_, mut vcx, _, _, _) = with_pictures(cx, "trip", &ids, 0);
    let drawn = |vcx: &mut VisualTestContext, name| vcx.debug_bounds(name).is_some();
    assert!(drawn(&mut vcx, "video-spoiler-12-0"));
    assert!(!drawn(&mut vcx, "video-label-12-0") && !drawn(&mut vcx, "video-play-12-0"));
    let covered = bounds(&mut vcx, "video-spoiler-12-0").size;

    click(&mut vcx, "video-spoiler-12-0");
    assert!(!drawn(&mut vcx, "video-spoiler-12-0"));
    assert_eq!(bounds(&mut vcx, "video-poster-12-0").size, covered);
    assert!(drawn(&mut vcx, "picture-spoiler-12-0"), "one at a time");
}

/// Edge case: a file that is not the picture it says it is never shows, so
/// its box saves the file under its plain name instead of trying again.
#[gpui::test]
fn a_picture_that_cannot_be_shown_can_be_saved(cx: &mut TestAppContext) {
    let (_, mut vcx, _, pics, _) = with_pictures(cx, "trip", &["broken"], 0);
    assert!(drawn_soon(&mut vcx, "picture-save"));
    assert!(vcx.debug_bounds("picture-retry").is_none());
    let fetched = pics.fetched();
    click(&mut vcx, "picture-save");
    assert!(vcx.did_prompt_for_new_path());
    assert_eq!(pics.fetched(), fetched, "not tried again");
}

/// Edge case: the connection drops while a picture loads. That one can be
/// tried again, except a type that only the server's preview can show.
#[gpui::test]
fn a_picture_that_did_not_arrive_can_be_tried_again(cx: &mut TestAppContext) {
    let (_, mut vcx, _, _, _) = with_pictures(cx, "trip", &["p0"], 1);
    assert!(drawn_soon(&mut vcx, "picture-retry"));
    assert!(vcx.debug_bounds("picture-save").is_none());
}

#[gpui::test]
fn a_photo_the_server_did_not_convert_can_be_saved(cx: &mut TestAppContext) {
    let (_, mut vcx, _, _, _) = with_pictures(cx, "trip", &["photo.heic"], 1);
    assert!(drawn_soon(&mut vcx, "picture-save"));
}
