//! Giving memory back while the window stays hidden (minimized or in the tray).

use std::time::Duration;

/// How long the window stays hidden before memory is given back: long enough that a quick
/// minimize and restore never pays for reloading covers.
pub const AFTER: Duration = Duration::from_secs(60);

/// A hint for the video decoder, checked infrequently on its worker thread. If the
/// OS can't tell us, use the normal (still bounded) picture budget.
#[cfg(target_os = "macos")]
pub fn memory_pressure() -> bool {
    let mut level = 0i32;
    let mut len = std::mem::size_of_val(&level);
    // SAFETY: the name is NUL-terminated, the output points to `len` writable bytes,
    // and the null input requests a read only. 1 = normal, 2 = warning, 4 = critical.
    let result = unsafe {
        libc::sysctlbyname(c"kern.memorystatus_vm_pressure_level".as_ptr(), std::ptr::addr_of_mut!(level).cast(), &mut len, std::ptr::null_mut(), 0)
    };
    result == 0 && level > 1
}

#[cfg(windows)]
pub fn memory_pressure() -> bool {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut status = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    // SAFETY: size and writable storage match the structure expected by Windows.
    unsafe { GlobalMemoryStatusEx(&mut status) }.is_ok() && status.ullAvailPhys < 512 * 1024 * 1024
}

#[cfg(target_os = "linux")]
pub fn memory_pressure() -> bool {
    std::fs::read_to_string("/proc/meminfo").ok().and_then(|text| {
        let available = text.lines().find_map(|line| line.strip_prefix("MemAvailable:"))?;
        available.split_whitespace().next()?.parse::<u64>().ok()
    }).is_some_and(|kib| kib < 512 * 1024)
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub fn memory_pressure() -> bool { false }

/// Ask the OS to page out what the process isn't using now. Only the working set shrinks:
/// nothing is freed, and what's used again comes back from memory (the standby list), not
/// the disk, unless the PC runs short.
pub fn working_set() {
    #[cfg(windows)]
    {
        use windows::Win32::System::{Memory::{SETPROCESSWORKINGSETSIZEEX_FLAGS, SetProcessWorkingSetSizeEx}, Threading::GetCurrentProcess};
        // (SIZE_T)-1 for both: "removes as many pages as possible from the working set".
        if let Err(e) = unsafe { SetProcessWorkingSetSizeEx(GetCurrentProcess(), usize::MAX, usize::MAX, SETPROCESSWORKINGSETSIZEEX_FLAGS(0)) } {
            log::debug!("trimming the working set: {e}");
        }
    }
}
