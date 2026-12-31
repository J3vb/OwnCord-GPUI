use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::{Duration, Instant};

use block2::RcBlock;
use cpal_old as cpal;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use objc2_avf_audio::*;
use objc2_foundation::*;

fn state(t: &Instant, what: &str) {
    let s = unsafe { AVAudioSession::sharedInstance() };
    unsafe {
        println!(
            "[{:6.3}] {what}: rate {} in {} out {} io {:.5} inlat {:.4} outlat {:.4} perm {:?} cat {:?} opts {:?} mode {:?} route {:?}",
            t.elapsed().as_secs_f32(), s.sampleRate(), s.inputNumberOfChannels(), s.outputNumberOfChannels(),
            s.IOBufferDuration(), s.inputLatency(), s.outputLatency(), s.recordPermission().0,
            s.category().to_string(), s.categoryOptions().0, s.mode().to_string(),
            s.currentRoute().inputs().iter().map(|p| p.portType().to_string()).chain(["->".to_string()]).chain(s.currentRoute().outputs().iter().map(|p| p.portType().to_string())).collect::<Vec<_>>()
        );
    }
}

fn old_api(t: &Instant, what: &str) {
    for (n, id, size) in [("duration", u32::from_be_bytes(*b"chbd"), 4u32), ("rate", u32::from_be_bytes(*b"chsr"), 8)] {
        let mut buf = [0u8; 8];
        let mut sz = size;
        #[allow(deprecated)]
        let st = unsafe { objc2_audio_toolbox::AudioSessionGetProperty(id, &mut sz, buf.as_mut_ptr().cast()) };
        println!("[{:6.3}] old api {what} {n}: status {st} ({:?}) bytes {buf:?}", t.elapsed().as_secs_f32(), st.to_be_bytes().map(char::from));
    }
}

fn set_category(t: &Instant) {
    let s = unsafe { AVAudioSession::sharedInstance() };
    let o = AVAudioSessionCategoryOptions::MixWithOthers | AVAudioSessionCategoryOptions::DefaultToSpeaker | AVAudioSessionCategoryOptions::AllowBluetoothHFP;
    let r = unsafe { s.setCategory_withOptions_error(AVAudioSessionCategoryPlayAndRecord.unwrap(), o) };
    println!("[{:6.3}] setCategory {r:?}", t.elapsed().as_secs_f32());
}
fn set_active(t: &Instant) {
    let s = unsafe { AVAudioSession::sharedInstance() };
    let r = unsafe { s.setActive_error(true) };
    println!("[{:6.3}] setActive {r:?}", t.elapsed().as_secs_f32());
}
fn wait(ms: u64) { std::thread::sleep(Duration::from_millis(ms)); }

fn work(t: Instant) {
    state(&t, "start");
    old_api(&t, "before");
    set_category(&t); wait(700);
    set_active(&t); wait(700);
    state(&t, "active");
    old_api(&t, "after");
    println!("-- the same category once more"); set_category(&t); wait(1000);
    println!("-- active once more"); set_active(&t); wait(1000);
    let d = cpal::default_host().default_output_device().unwrap();
    println!("out configs {:?}", d.supported_output_configs().map(|c| c.collect::<Vec<_>>()));
    println!("in configs {:?}", d.supported_input_configs().map(|c| c.collect::<Vec<_>>()));
    let (on, inn) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let peak = Arc::new(AtomicUsize::new(0));
    let ch = d.default_output_config().map(|c| c.channels()).unwrap_or(2);
    println!("-- open output");
    let c = on.clone();
    let out = d.build_output_stream::<f32, _, _>(cpal::StreamConfig { channels: ch, sample_rate: 48000, buffer_size: cpal::BufferSize::Fixed(960) },
        move |b: &mut [f32], _: &_| { c.fetch_add(b.len() / ch as usize, SeqCst); b.fill(0.0) }, move |e| println!("[{:6.3}] OUT ERROR {e:?}", t.elapsed().as_secs_f32()), None);
    match &out { Ok(s) => println!("out play {:?}", s.play()), Err(e) => println!("out build {e:?}") }
    wait(1000); state(&t, "output runs"); println!("out frames {}", on.load(SeqCst));
    println!("-- open input");
    let cfg = d.default_input_config(); println!("in default {cfg:?}");
    let cfg = cfg.map(|c| (c.channels(), c.sample_rate())).unwrap_or((1, 48000));
    let (c, p) = (inn.clone(), peak.clone());
    let inp = d.build_input_stream::<f32, _, _>(cpal::StreamConfig { channels: cfg.0, sample_rate: cfg.1, buffer_size: cpal::BufferSize::Fixed(cfg.1 / 100) },
        move |b: &[f32], _: &_| { c.fetch_add(b.len(), SeqCst); let m = b.iter().fold(0f32, |a, s| a.max(s.abs())); p.fetch_max((m * 1e6) as usize, SeqCst); }, move |e| println!("[{:6.3}] IN ERROR {e:?}", t.elapsed().as_secs_f32()), None);
    match &inp { Ok(s) => println!("in play {:?}", s.play()), Err(e) => println!("in build {e:?}") }
    for _ in 0..3 { wait(1000); println!("[{:6.3}] out {} in {} peak {}", t.elapsed().as_secs_f32(), on.load(SeqCst), inn.load(SeqCst), peak.load(SeqCst)); }
    state(&t, "both run");
    println!("-- the category while both run");
    for _ in 0..3 { set_category(&t); wait(1000); set_active(&t); wait(500); println!("out {} in {}", on.load(SeqCst), inn.load(SeqCst)); }
    println!("-- done");
    std::process::exit(0);
}

fn main() {
    let t = Instant::now();
    let nc = NSNotificationCenter::defaultCenter();
    let block = RcBlock::new(move |n: NonNull<NSNotification>| {
        let n = unsafe { n.as_ref() };
        let info = n.userInfo().map(|i| format!("{i:?}")).unwrap_or_default();
        let reason = n.userInfo().and_then(|i| i.objectForKey(unsafe { AVAudioSessionRouteChangeReasonKey }?)).and_then(|v| v.downcast::<NSNumber>().ok()).map(|v| v.unsignedIntegerValue());
        println!("[{:6.3}] ROUTE CHANGE reason {reason:?} {}", t.elapsed().as_secs_f32(), info.chars().take(160).collect::<String>().replace('\n', " "));
    });
    let _o = unsafe { nc.addObserverForName_object_queue_usingBlock(AVAudioSessionRouteChangeNotification, None, None, &block) };
    std::thread::spawn(move || work(t));
    NSRunLoop::mainRunLoop().run();
}
