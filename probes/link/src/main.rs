//! Link probe: references each stack behind runtime flags so the linker has
//! to resolve all of them, while a plain run (CI) opens no window and no
//! connection.

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let has = |flag: &str| args.iter().any(|a| a == flag);

    // rustls with aws-lc-rs as the process provider (D-05).
    let provider = rustls::crypto::aws_lc_rs::default_provider();
    let suites = provider.cipher_suites.len();
    if provider.install_default().is_err() {
        eprintln!("a crypto provider was already installed");
        return ExitCode::FAILURE;
    }
    println!("rustls aws-lc-rs provider installed ({suites} cipher suites)");

    // libwebrtc: a peer connection factory pulls in the media and DTLS stack
    // (BoringSSL); the uuid helper is a cheap call across the C++ boundary.
    println!(
        "libwebrtc uuid: {}",
        livekit::webrtc::native::create_random_uuid()
    );
    if has("--webrtc") {
        let factory = livekit::webrtc::peer_connection_factory::PeerConnectionFactory::default();
        println!("peer connection factory: {factory:?}");
    }

    // Our HTTP and WebSocket clients without a built-in provider.
    if has("--net") {
        let client = reqwest::Client::builder().no_proxy().build();
        println!("reqwest client built: {}", client.is_ok());
        let _connector = tokio_tungstenite::Connector::Plain;
    }

    // GPUI through gpui-kit: opening the application needs a display.
    if has("--window") {
        gpui_kit::application().run(|_cx| {});
    }
    ExitCode::SUCCESS
}
