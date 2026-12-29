#![windows_subsystem = "windows"]
fn main(){ let me=std::env::current_exe().unwrap(); std::fs::write(me.with_file_name("started.txt"), std::process::id().to_string()).unwrap(); std::thread::sleep(std::time::Duration::from_secs(600)); }
