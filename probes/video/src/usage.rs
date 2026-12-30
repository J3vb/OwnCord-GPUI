//! Processor seconds and peak memory of this process.

#[cfg(target_os = "linux")]
pub fn now() -> (f64, u64) {
    // SAFETY: a zeroed `rusage` is valid, and the call fills it.
    let usage = unsafe {
        let mut usage: libc::rusage = std::mem::zeroed();
        libc::getrusage(libc::RUSAGE_SELF, &mut usage);
        usage
    };
    let seconds = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 / 1e6;
    (
        seconds(usage.ru_utime) + seconds(usage.ru_stime),
        usage.ru_maxrss as u64 * 1024,
    )
}

#[cfg(windows)]
pub fn now() -> (f64, u64) {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let mut times = [FILETIME::default(); 4];
    let mut memory = PROCESS_MEMORY_COUNTERS::default();
    let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    let [made, ended, kernel, user] = &mut times;
    // SAFETY: the pseudo handle of this process and live, sized outputs.
    unsafe {
        let _ = GetProcessTimes(GetCurrentProcess(), made, ended, kernel, user);
        let _ = K32GetProcessMemoryInfo(GetCurrentProcess(), &mut memory, size);
    }
    let seconds = |t: &FILETIME| {
        ((u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)) as f64 / 1e7
    };
    (
        seconds(&times[2]) + seconds(&times[3]),
        memory.PeakWorkingSetSize as u64,
    )
}
