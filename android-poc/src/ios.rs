//! Swift supplies the native keyboard, Bonjour and decoder. winit owns UIApplicationMain.
use std::ffi::{CStr, CString, c_char};
use std::path::PathBuf;
use std::sync::Arc;

use eframe::{egui_wgpu::WgpuSetup, wgpu};

// With UIApplicationMain the event loop can terminate directly on a renderer
// error, without returning it to groova_run. Keep simulator diagnostics scoped
// to the window and graphics stack, not network or playback requests.
#[cfg(target_abi = "sim")]
struct GraphicsLog;

#[cfg(target_abi = "sim")]
impl log::Log for GraphicsLog {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        matches!(metadata.target().split("::").next(), Some("eframe" | "egui_wgpu" | "wgpu" | "wgpu_core" | "wgpu_hal" | "winit"))
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) { eprintln!("{}: {}", record.target(), record.args()); }
    }

    fn flush(&self) {}
}

unsafe extern "C" {
    // Synchronous copy. Negative: error, zero: nil, otherwise UTF-8 byte count + 1.
    fn groova_command(action: *const c_char, value: *const c_char, extra: *const c_char,
                      out: *mut u8, capacity: i32) -> i32;
}

fn command(action: &str, value: &str, extra: &str) -> Result<Option<String>, ()> {
    let action = CString::new(action).map_err(|_| ())?;
    let value = CString::new(value).map_err(|_| ())?;
    let extra = CString::new(extra).map_err(|_| ())?;
    let mut buffer = [0; 4096];
    // SAFETY: Swift borrows these C strings and the bounded buffer only for this call.
    let count = unsafe {
        groova_command(action.as_ptr(), value.as_ptr(), extra.as_ptr(), buffer.as_mut_ptr(), buffer.len() as i32)
    };
    if count == 0 { return Ok(None); }
    let length = usize::try_from(count).ok().and_then(|n| n.checked_sub(1)).ok_or(())?;
    let text = std::str::from_utf8(buffer.get(..length).ok_or(())?).map_err(|_| ())?;
    Ok(Some(text.to_owned()))
}

#[unsafe(no_mangle)]
unsafe extern "C" fn groova_run(directory: *const c_char) -> i32 {
    if directory.is_null() { return 1; }
    // SAFETY: main.swift passes a non-null NUL-terminated application support path.
    let Ok(path) = unsafe { CStr::from_ptr(directory) }.to_str() else { return 1 };
    let dir = PathBuf::from(path);
    #[cfg(target_abi = "sim")]
    if log::set_logger(&GraphicsLog).is_ok() { log::set_max_level(log::LevelFilter::Info); }
    let mut options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    // The simulator exposes only 15 inter-stage variables, below the default
    // request of 16. egui needs no compute shaders, but does need a texture
    // large enough for the native screen (including Retina iPads).
    if let WgpuSetup::CreateNew(setup) = &mut options.wgpu_options.wgpu_setup {
        setup.device_descriptor = Arc::new(|adapter| wgpu::DeviceDescriptor {
            label: Some("Groova UI"),
            required_limits: wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()),
            ..Default::default()
        });
    }
    if let Err(error) = eframe::run_native("Groova", options, Box::new(move |cc| {
        Ok(Box::new(crate::App::new(&cc.egui_ctx, Some(dir), Arc::new(command))))
    })) {
        eprintln!("Groova iOS: {error}");
        return 1;
    }
    0
}

#[unsafe(no_mangle)]
extern "C" fn groova_cancel_import() { crate::library::cancel_import(); }

#[unsafe(no_mangle)]
unsafe extern "C" fn groova_control(action: *const c_char, value: i64) {
    if action.is_null() { return; }
    // SAFETY: Playback.swift passes a borrowed, NUL-terminated action name.
    if let Ok(action) = unsafe { CStr::from_ptr(action) }.to_str() {
        crate::player::control(action, value);
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn groova_read_range(url: *const c_char, start: u64, size: u32, destination: *mut u8) -> i32 {
    if url.is_null() || destination.is_null() { return -1; }
    // SAFETY: Swift holds a NUL-terminated URL and an exclusive `size`-byte
    // output buffer alive until this blocking request returns on the loader queue.
    let Ok(url) = unsafe { CStr::from_ptr(url) }.to_str() else { return -1 };
    let Ok(data) = crate::resolve::read_range(url, start, size as usize) else { return -1 };
    if data.len() != size as usize { return -1; }
    unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), destination, data.len()) };
    data.len() as i32
}
