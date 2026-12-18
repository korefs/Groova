#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn main() -> eframe::Result {
    groova_android_poc::run_desktop()
}

#[cfg(any(target_os = "android", target_os = "ios"))]
fn main() {}
