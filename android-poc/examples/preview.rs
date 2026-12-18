#[cfg(not(target_os = "android"))]
fn main() -> eframe::Result {
    groova_android_poc::run_desktop()
}

#[cfg(target_os = "android")]
fn main() {}
