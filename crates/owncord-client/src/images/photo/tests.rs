use super::*;
use crate::images::{DecodedImage, decode, encode_png};

/// Stands for a place or a camera's data: none of it may be left.
const PLACE: &[u8] = b"PLACE";

fn has(bytes: &[u8], what: &[u8]) -> bool {
    bytes.windows(what.len()).any(|w| w == what)
}

/// Exif data with a turn and a place.
fn exif(turn: u8) -> Vec<u8> {
    let mut out = b"II*\0\x08\0\0\0\x02\0\x0F\x01\x02\0\x05\0\0\0\x26\0\0\0".to_vec();
    out.extend([0x12, 0x01, 3, 0, 1, 0, 0, 0, turn, 0, 0, 0, 0, 0, 0, 0]);
    out.extend(PLACE);
    out
}

fn segment(code: u8, parts: &[&[u8]]) -> Vec<u8> {
    let body = parts.concat();
    let size = u16::try_from(body.len() + 2).unwrap();
    [&[0xFF, code], &size.to_be_bytes()[..], &body].concat()
}

const XMP: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";

/// A JPEG of 32 by 16 with `segments` right after its start.
fn jpeg(segments: &[Vec<u8>]) -> Vec<u8> {
    let mut plain = Vec::new();
    let picture = image::RgbImage::from_fn(32, 16, |x, y| {
        image::Rgb([x, y, x * y].map(|c| u8::try_from(c * 7 % 256).unwrap()))
    });
    image::codecs::jpeg::JpegEncoder::new(&mut plain)
        .encode_image(&picture)
        .unwrap();
    [&plain[..2], &segments.concat(), &plain[2..]].concat()
}

/// Chunks of a PNG go before its first `IDAT`.
fn png(chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let plain = encode_png(32, 16, &[200; 32 * 16 * 4]).unwrap();
    let at = plain.windows(4).position(|w| w == b"IDAT").unwrap() - 4;
    let mut out = plain[..at].to_vec();
    for (name, data) in chunks {
        out.extend(u32::try_from(data.len()).unwrap().to_be_bytes());
        out.extend(*name);
        out.extend(*data);
        out.extend(crc32fast::hash(&[&name[..], data].concat()).to_be_bytes());
    }
    [&out, &plain[at..]].concat()
}

fn riff(chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let mut body = b"WEBP".to_vec();
    for (name, data) in chunks {
        body.extend(*name);
        body.extend(u32::try_from(data.len()).unwrap().to_le_bytes());
        body.extend(*data);
        body.resize(body.len().next_multiple_of(2), 0);
    }
    let size = u32::try_from(body.len()).unwrap().to_le_bytes();
    [b"RIFF", &size[..], &body].concat()
}

/// A WebP of 32 by 16 with `more` after its picture.
fn webp(flags: u8, more: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let mut plain = Vec::new();
    image::codecs::webp::WebPEncoder::new_lossless(&mut plain)
        .encode(&[90; 32 * 16 * 3], 32, 16, image::ExtendedColorType::Rgb8)
        .unwrap();
    let head = [flags, 0, 0, 0, 31, 0, 0, 15, 0, 0];
    let mut chunks = vec![(b"VP8X", &head[..]), (b"VP8L", &plain[20..])];
    chunks.extend(more);
    riff(&chunks)
}

fn part(name: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
    let body = parts.concat();
    let size = u32::try_from(body.len() + 8).unwrap();
    [&size.to_be_bytes(), &name[..], &body].concat()
}

/// A HEIC whose items are a picture, Exif data and XMP text, in that order.
fn heic(items: [&[u8]; 3]) -> Vec<u8> {
    let info = |id: u8, kind: &[u8]| part(b"infe", &[&[2, 0, 0, 0, 0, id, 0, 0], kind]);
    let infos = part(
        b"iinf",
        &[
            &[0, 0, 0, 0, 0, 3],
            &info(1, b"hvc1\0"),
            &info(2, b"Exif\0"),
            &info(3, b"mime\0application/rdf+xml\0"),
        ],
    );
    let places = |start: usize| {
        let mut out = vec![0, 0, 0, 0, 0x44, 0, 0, 3];
        let mut at = start;
        for (id, item) in (1..).zip(items) {
            out.extend([0, id, 0, 0, 0, 1]);
            out.extend(u32::try_from(at).unwrap().to_be_bytes());
            out.extend(u32::try_from(item.len()).unwrap().to_be_bytes());
            at += item.len();
        }
        part(b"iloc", &[&out])
    };
    let kind = part(b"ftyp", &[b"heic\0\0\0\0mif1heic"]);
    let start = kind.len() + 12 + infos.len() + places(0).len() + 8;
    let meta = part(b"meta", &[&[0; 4], &infos, &places(start)]);
    [kind, meta, part(b"mdat", &items)].concat()
}

fn seen(bytes: &[u8]) -> DecodedImage {
    decode(bytes, None).unwrap()
}

/// Every photo below, with a place wherever a camera or a program puts one.
fn photos() -> Vec<(&'static str, Vec<u8>)> {
    let place = [exif::PREFIX, &exif(6)].concat();
    let mut moving = jpeg(&[
        segment(0xE1, &[&place]),
        segment(0xE1, &[XMP, PLACE]),
        segment(0xE1, &[b"http://ns.adobe.com/xmp/extension/\0", PLACE]),
        segment(0xE2, &[b"FPXR\0", PLACE]),
        segment(0xE6, &[b"GoPro\0", PLACE]),
        segment(
            0xED,
            &[b"Photoshop 3.0\08BIM\x04\x04\0\0\0\0\0\x06\x1C", PLACE],
        ),
        segment(0xFE, &[PLACE]),
    ]);
    moving.extend(part(b"moov", &[PLACE]));
    let exif = exif(6);
    let text: &[u8] = b"XML:com.adobe.xmp\0\0\0\0\0PLACE";
    let mut png = png(&[
        (b"eXIf", &exif),
        (b"iTXt", text),
        (b"tEXt", b"Raw profile type exif\0PLACE"),
        (b"tEXt", b"GPSLatitude\0PLACE"),
        (b"caBX", PLACE),
    ]);
    png.extend(PLACE);
    let webp = webp(
        0x0C,
        &[(b"EXIF", &exif), (b"XMP ", PLACE), (b"C2PA", PLACE)],
    );
    let mut heic = heic([b"picture", &[&[0; 4], &exif[..]].concat(), b"<x>PLACE</x>"]);
    heic.extend(part(b"mpvd", &[PLACE]));
    let user = part(b"udta", &[PLACE]);
    heic.extend(part(b"moov", &[&user, &part(b"trak", &[&user])]));
    vec![
        ("jpeg", moving),
        ("png", png),
        ("webp", webp),
        ("heic", heic),
    ]
}

#[test]
fn no_place_is_left_and_the_picture_is_the_same() {
    for (name, photo) in photos() {
        assert!(has(&photo, PLACE), "{name}");
        let clean = cleaned(&photo).unwrap();
        assert!(!has(&clean, PLACE), "{name}");
        assert!(clean.len() <= photo.len(), "{name}");
        assert_eq!(cleaned(&clean).as_deref(), Some(&*clean), "{name}");
        if name == "heic" {
            assert_eq!(clean.len(), photo.len());
            assert!(has(&clean, b"picture"));
            continue;
        }
        let plain = if name == "jpeg" {
            jpeg(&[segment(0xE1, &[exif::PREFIX, &exif(6)])])
        } else {
            photo
        };
        let (before, after) = (seen(&plain), seen(&clean));
        assert_eq!(
            (after.width(), after.height()),
            (before.width(), before.height())
        );
        assert_eq!(after.bgra(), before.bgra(), "{name}");
    }
}

#[test]
fn a_turned_photo_stays_turned() {
    for turn in 1..=8 {
        let exif = exif(turn);
        let turned = [
            jpeg(&[segment(0xE1, &[exif::PREFIX, &exif])]),
            png(&[(b"eXIf", &exif)]),
            webp(0x08, &[(b"EXIF", &exif)]),
        ];
        for photo in turned {
            let clean = cleaned(&photo).unwrap();
            let kept = clean.windows(8).find(|w| w.starts_with(b"\x01\x12\0\x03"));
            assert_eq!(kept.is_some(), turn != 1, "{turn}");
            let at = clean.windows(4).position(|w| w == b"\x01\x12\0\x03");
            assert_eq!(at.map_or(1, |at| clean[at + 9]), turn);
            assert_eq!(seen(&clean).width(), seen(&photo).width(), "{turn}");
        }
    }
}

#[test]
fn a_photo_that_is_cut_off_is_cleaned_as_far_as_it_goes() {
    for (name, photo) in photos() {
        for end in 0..photo.len() {
            let Some(clean) = cleaned(&photo[..end]) else {
                assert!(end < 24, "{name} {end}");
                continue;
            };
            assert!(!has(&clean, PLACE), "{name} {end}");
            assert!(clean.len() <= end.max(12), "{name} {end}");
        }
    }
}

#[test]
fn bytes_that_make_no_sense_do_no_harm() {
    let mut random = fastrand::Rng::with_seed(7);
    for (_, photo) in photos() {
        for _ in 0..3000 {
            let mut broken = photo.clone();
            for _ in 0..random.usize(1..6) {
                let (at, pick) = (random.usize(..broken.len()), random.usize(..4));
                broken[at] = [0, 1, 0xFF, random.u8(..)][pick];
            }
            let _ = cleaned(&broken);
        }
    }
}

#[test]
fn an_hdr_photo_keeps_its_bright_parts() {
    let gain = |more: &str| {
        format!(
            "<?xpacket begin='' id='PLACE'?><x:xmpmeta xmlns:x='adobe:ns:meta/' x:xmptk='PLACE,'>\
             <rdf:Description xmlns:hdrgm='http://ns.adobe.com/hdr-gain-map/1.0/' rdf:about='' \
             hdrgm:Version='1.0' tiff:Model='PLACE' exif:GPSLatitude='51.5'>{more}\
             <hdrgm:GainMapMax><rdf:Seq><rdf:li>2.5</rdf:li></rdf:Seq></hdrgm:GainMapMax>\
             <exif:GPSLongitude>4.25</exif:GPSLongitude></rdf:Description></x:xmpmeta>"
        )
    };
    let item = "<Container:Item Item:Semantic='GainMap' Item:Length='640'/>";
    let place = [exif::PREFIX, &exif(6)].concat();
    let index = segment(0xE2, &[b"MPF\0", b"index"]);
    let first = jpeg(&[
        segment(0xE1, &[&place]),
        segment(0xE1, &[XMP, gain(item).as_bytes()]),
        index.clone(),
        segment(0xFE, &[PLACE]),
    ]);
    let second = jpeg(&[segment(0xE1, &[XMP, gain("").as_bytes()])]);
    let photo = [&first, &[0; 5][..], &second, b"video PLACE"].concat();
    let clean = cleaned(&photo).unwrap();

    // The index states where the second picture is: it did not move.
    let place = first.len() + 5;
    assert_eq!(clean.len(), place + second.len());
    assert_eq!(seen(&clean[place..]).bgra(), seen(&second).bgra());
    assert!(has(&clean, &index));
    for gone in [PLACE, b"51.5", b"4.25"] {
        assert!(!has(&clean, gone));
    }
    for picture in [&clean[..place], &clean[place..]] {
        assert!(has(picture, b"hdrgm:Version='1.0'"));
        assert!(has(
            picture,
            b"<hdrgm:GainMapMax><rdf:Seq><rdf:li>2.5</rdf:li>"
        ));
    }
    assert!(has(&clean, item.as_bytes()));
}

#[test]
fn other_files_are_no_photos() {
    let video = part(b"ftyp", &[b"isom\0\0\0\0isommp42"]);
    for file in [
        &b""[..],
        b"GIF89a",
        b"%PDF-1.7",
        b"RIFF\x04\0\0\0WAVE",
        &video,
    ] {
        assert_eq!(cleaned(file), None);
    }
    let missing = std::env::temp_dir().join("oc-photo-that-is-not-there.jpg");
    assert!(cleaned_file(&missing).is_err());
}
