fn main() {
    let s = owncord_client::import::ImportSource::discover().expect("a source");
    let f = s.read();
    println!(
        "servers {:#?}\npins {:#?}\npeers {:?}\nissues {:?} dropped {}",
        f.servers, f.cert_pins, f.peer_pins, f.issues, f.dropped
    );
    println!(
        "sites {:?}\nlayout {:?}\ndrafts {:?}\nthemes {:?}",
        f.trusted_sites, f.layout, f.drafts, f.themes
    );
    for (k, v) in &f.settings {
        println!("{k} = {v:?}");
    }
}
