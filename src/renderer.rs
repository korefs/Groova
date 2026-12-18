//! Which GPU API draws the window. OpenGL unless the user picks wgpu (Vulkan; Metal on
//! macOS) in Settings › Window. The UI is a few thousand 2D triangles that only redraw
//! when something changes, so wgpu brings no visible speedup here, and it was measured
//! at about three times the memory and five times the video memory (issue #42). It's
//! there for drivers whose OpenGL misdraws, or for whoever prefers it.

use std::path::Path;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Renderer {
    OpenGl,
    Wgpu,
    /// Windows' software adapter. Only for this launch, never a saved preference.
    #[cfg(windows)]
    Warp,
}

static ACTIVE: OnceLock<Renderer> = OnceLock::new();

const RETRY_WGPU: &str = "--renderer-retry=wgpu";
const RETRY_OPENGL: &str = "--renderer-retry=opengl";
#[cfg(windows)]
const RETRY_WARP: &str = "--renderer-retry=warp";
const RETRY_PREFIX: &str = "--renderer-retry";

/// The renderer this launch is a retry on, if it is one.
pub fn retry() -> Option<Renderer> {
    retry_in(std::env::args_os().skip(1))
}

fn retry_in(mut args: impl Iterator<Item = std::ffi::OsString>) -> Option<Renderer> {
    args.find_map(|a| match a.to_str()? {
        RETRY_WGPU => Some(Renderer::Wgpu),
        RETRY_OPENGL => Some(Renderer::OpenGl),
        #[cfg(windows)]
        RETRY_WARP => Some(Renderer::Warp),
        _ => None,
    })
}

/// The relaunch's arguments: this launch's own (a jam link to join, say), without the
/// predecessor's `--after=` or an earlier retry flag, plus the flag to retry on `on`.
pub fn retry_args(args: impl Iterator<Item = std::ffi::OsString>, on: Renderer) -> Vec<String> {
    let mut out: Vec<String> = args
        .filter_map(|a| a.into_string().ok())
        .filter(|a| !a.starts_with("--after=") && !a.starts_with(RETRY_PREFIX))
        .collect();
    let flag = match on {
        Renderer::OpenGl => RETRY_OPENGL,
        Renderer::Wgpu => RETRY_WGPU,
        #[cfg(windows)]
        Renderer::Warp => RETRY_WARP,
    };
    out.push(flag.into());
    out
}

/// Try each hardware API at most once, then software on Windows. Only probe for
/// Vulkan/Metal if OpenGL failed first, never during a normal launch.
pub fn fallback(current: Renderer, is_retry: bool, available: impl FnOnce() -> bool) -> Option<Renderer> {
    match current {
        Renderer::Wgpu if !is_retry => Some(Renderer::OpenGl),
        Renderer::OpenGl if !is_retry && available() => Some(Renderer::Wgpu),
        #[cfg(windows)]
        Renderer::OpenGl | Renderer::Wgpu => Some(Renderer::Warp),
        #[cfg(windows)]
        Renderer::Warp => None,
        #[cfg(not(windows))]
        _ => None,
    }
}

/// The renderer a retry asks for, else the saved choice. A wgpu that can't open a window
/// isn't checked for here: eframe finds out while making its own, and `main` then
/// relaunches on OpenGL. Checking first cost every wgpu launch a second GPU instance.
pub fn init(data_dir: &Path) -> Renderer {
    let r = pick(retry(), data_dir);
    let _ = ACTIVE.set(r);
    r
}

fn pick(retry: Option<Renderer>, data_dir: &Path) -> Renderer {
    retry.unwrap_or_else(|| load(data_dir))
}

/// The renderer this run draws with.
pub fn active() -> Renderer {
    *ACTIVE.get_or_init(|| Renderer::OpenGl)
}

impl Renderer {
    pub fn is_software(self) -> bool {
        match self {
            #[cfg(windows)]
            Self::Warp => true,
            Self::OpenGl | Self::Wgpu => false,
        }
    }
}

pub fn load(data_dir: &Path) -> Renderer {
    match std::fs::read_to_string(data_dir.join("renderer")).unwrap_or_default().trim() {
        "wgpu" => Renderer::Wgpu,
        _ => Renderer::OpenGl,
    }
}

pub fn save(data_dir: &Path, r: Renderer) -> std::io::Result<()> {
    let name = match r {
        Renderer::OpenGl => "opengl",
        Renderer::Wgpu => "wgpu",
        #[cfg(windows)]
        Renderer::Warp => return Ok(()),
    };
    std::fs::write(data_dir.join("renderer"), name)
}

/// The API wgpu draws through here.
pub fn api_name() -> &'static str {
    if cfg!(target_os = "macos") { "Metal" } else { "Vulkan" }
}

pub fn backends() -> wgpu::Backends {
    if cfg!(target_os = "macos") { wgpu::Backends::METAL } else { wgpu::Backends::VULKAN }
}

/// Use DX12 only for the explicit software retry.
/// And memory over speed (#154): wgpu's default sets aside big blocks of video memory up
/// front, and eframe's keeps three window-sized images in flight. At a Retina window's
/// size that was over 1.2 GB of video memory, which a Mac counts as the app's own; the
/// UI needs neither.
pub fn wgpu_options(renderer: Renderer) -> eframe::egui_wgpu::WgpuConfiguration {
    let mut setup = eframe::egui_wgpu::WgpuSetupCreateNew::without_display_handle();
    setup.instance_descriptor.backends = backends();
    if renderer.is_software() {
        setup.instance_descriptor.backends = wgpu::Backends::DX12;
        setup.native_adapter_selector = Some(std::sync::Arc::new(|adapters, surface| {
            adapters.iter().find(|adapter| {
                adapter.get_info().device_type == wgpu::DeviceType::Cpu
                    && surface.is_none_or(|s| adapter.is_surface_supported(s))
            }).cloned().ok_or_else(|| "No compatible Direct3D 12 software adapter (WARP)".into())
        }));
    }
    let device = setup.device_descriptor.clone();
    setup.device_descriptor = std::sync::Arc::new(move |adapter| wgpu::DeviceDescriptor { memory_hints: wgpu::MemoryHints::MemoryUsage, ..device(adapter) });
    eframe::egui_wgpu::WgpuConfiguration {
        surface: eframe::egui_wgpu::SurfaceConfig::LOW_LATENCY,
        wgpu_setup: eframe::egui_wgpu::WgpuSetup::CreateNew(setup),
        ..Default::default()
    }
}

/// Whether a wgpu adapter answers. Only for deciding whether to retry on wgpu after
/// OpenGL failed; it builds a GPU instance of its own, so never on the way to a window.
pub fn available() -> bool {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = backends();
    let instance = wgpu::Instance::new(desc);
    let Ok(rt) = tokio::runtime::Builder::new_current_thread().build() else { return false };
    let adapter = rt.block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()));
    adapter.is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    fn os(args: &[&str]) -> impl Iterator<Item = OsString> {
        args.iter().map(OsString::from).collect::<Vec<_>>().into_iter()
    }

    #[test]
    fn retry_args_keep_the_launch_and_add_the_flag() {
        let launch = ["--after=42", "groova://jam/ABC123"];
        assert_eq!(retry_args(os(&launch), Renderer::Wgpu), ["groova://jam/ABC123", RETRY_WGPU]);
        assert_eq!(retry_args(os(&launch), Renderer::OpenGl), ["groova://jam/ABC123", RETRY_OPENGL]);
        assert_eq!(retry_args(std::iter::empty(), Renderer::Wgpu), [RETRY_WGPU]);
    }

    #[test]
    fn retry_args_drop_an_earlier_retry() {
        let launch = ["--after=7", RETRY_WGPU, "groova://jam/ABC123", "--renderer-retry"];
        assert_eq!(retry_args(os(&launch), Renderer::OpenGl), ["groova://jam/ABC123", RETRY_OPENGL]);
        let args = retry_args(os(&[RETRY_OPENGL]), Renderer::Wgpu);
        assert_eq!(retry_in(args.into_iter().map(OsString::from)), Some(Renderer::Wgpu));
    }

    #[test]
    fn retry_reads_either_direction() {
        assert_eq!(retry_in(os(&["groova://jam/ABC123"])), None);
        assert_eq!(retry_in(os(&[RETRY_WGPU])), Some(Renderer::Wgpu));
        assert_eq!(retry_in(os(&["--after=1", RETRY_OPENGL])), Some(Renderer::OpenGl));
    }

    #[test]
    fn hardware_fallback_respects_the_initial_choice_and_never_cycles() {
        use Renderer::{OpenGl, Wgpu};
        assert_eq!(fallback(OpenGl, false, || true), Some(Wgpu));
        assert_eq!(fallback(Wgpu, false, || unreachable!()), Some(OpenGl));
        #[cfg(windows)]
        let last = Some(Renderer::Warp);
        #[cfg(not(windows))]
        let last = None;
        assert_eq!(fallback(OpenGl, false, || false), last);
        assert_eq!(fallback(OpenGl, true, || unreachable!()), last);
        assert_eq!(fallback(Wgpu, true, || unreachable!()), last);
    }

    #[cfg(windows)]
    #[test]
    fn software_retry_is_final_and_keeps_the_launch_arguments() {
        let args = retry_args(os(&["--after=7", RETRY_WGPU, "groova://jam/ABC123"]), Renderer::Warp);
        assert_eq!(args, ["groova://jam/ABC123", RETRY_WARP]);
        assert_eq!(retry_in(args.into_iter().map(OsString::from)), Some(Renderer::Warp));
        assert_eq!(fallback(Renderer::Warp, true, || unreachable!()), None);
    }

    #[cfg(windows)]
    #[test]
    fn only_software_retries_select_dx12_and_require_a_software_adapter() {
        use eframe::egui_wgpu::WgpuSetup;
        let WgpuSetup::CreateNew(warp) = wgpu_options(Renderer::Warp).wgpu_setup else { panic!() };
        assert_eq!(warp.instance_descriptor.backends, wgpu::Backends::DX12);
        assert!(warp.native_adapter_selector.unwrap()(&[], None).is_err());
        let WgpuSetup::CreateNew(vulkan) = wgpu_options(Renderer::Wgpu).wgpu_setup else { panic!() };
        assert_eq!(vulkan.instance_descriptor.backends, wgpu::Backends::VULKAN);
        assert!(vulkan.native_adapter_selector.is_none());
    }

    #[test]
    fn pick_keeps_wgpu_and_follows_a_retry() {
        let dir = std::env::temp_dir().join(format!("ytm-renderer-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(pick(None, &dir), Renderer::OpenGl);
        save(&dir, Renderer::Wgpu).unwrap();
        // Saved wgpu stays wgpu: no adapter check turns it into OpenGL here.
        assert_eq!(pick(None, &dir), Renderer::Wgpu);
        assert_eq!(pick(Some(Renderer::OpenGl), &dir), Renderer::OpenGl);
        #[cfg(windows)]
        {
            save(&dir, Renderer::Warp).unwrap();
            assert_eq!(pick(None, &dir), Renderer::Wgpu);
        }
        save(&dir, Renderer::OpenGl).unwrap();
        assert_eq!(pick(Some(Renderer::Wgpu), &dir), Renderer::Wgpu);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
