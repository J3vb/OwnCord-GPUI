//! Link normalisation against the cases the OwnCord server and client share.
//! The fixture is J3vb/OwnCord `protocol/fixtures/link-url-normalisation.json`
//! at the pinned commit (`crates/owncord-proto/schema/OWNCORD_COMMIT`).

use owncord_text::embed_link::normalize_link_url;

#[test]
fn every_shared_case_normalises_like_the_server() {
    let raw = include_str!("fixtures/link-url-normalisation.json");
    let doc: serde_json::Value = serde_json::from_str(raw).expect("fixture parses");
    let cases = doc["cases"].as_array().expect("cases");
    assert!(cases.len() > 20);
    for case in cases {
        let input = case["in"].as_str().expect("in");
        let want = case["want"].as_str();
        assert_eq!(
            normalize_link_url(input).as_deref(),
            want,
            "{}",
            case["name"]
        );
    }
}
