// The window's renderer is the vendored iced_wgpu, and two of its lines are Flea's. Neither shows
// in a test that runs here: which card draws the window shows only on a machine with two, and the
// washed-out colours only on a compositor that speaks wp_color_management_v1. So the source and the
// lock are what is held. A copy vendored again without the changes, or a registry copy built in
// place of this one, reddens here and not on somebody's desktop.
const COMPOSITOR: &str = include_str!("../vendor/iced_wgpu/src/window/compositor.rs");

// The file with all its whitespace taken out, so a reflowed line still matches.
fn squeezed(source: &str) -> String {
    source.split_whitespace().collect()
}

// Every Cargo.lock package entry named iced_wgpu, and whether each came from the registry.
fn iced_wgpu_packages(lock: &str) -> Vec<bool> {
    lock.split("[[package]]").filter(|p| p.lines().any(|l| l.trim() == "name = \"iced_wgpu\"")).map(|p| p.contains("source = ")).collect()
}

#[test]
fn the_window_asks_for_the_low_power_card_unless_the_environment_names_one() {
    let source = squeezed(COMPOSITOR);
    assert!(
        source.contains("power_preference:wgpu::PowerPreference::from_env().unwrap_or(wgpu::PowerPreference::LowPower)"),
        "vendor/iced_wgpu must ask for the low-power card when WGPU_POWER_PREF names none"
    );
    assert!(!source.contains("unwrap_or(wgpu::PowerPreference::HighPerformance)"));
}

#[test]
fn web_colors_never_takes_the_linear_float_swapchain() {
    assert!(squeezed(COMPOSITOR).contains("!wgpu::TextureFormat::is_srgb(format)&&*format!=wgpu::TextureFormat::Rgba16Float"));
}

// Unlike clipboard_wayland, nothing depends on this crate by path, so an iced upgrade that wants
// another version leaves the patch unused and the lock holding the registry's copy alone.
#[test]
fn iced_draws_through_the_vendored_iced_wgpu_and_no_registry_copy() {
    assert_eq!(iced_wgpu_packages(include_str!("../Cargo.lock")), [false], "Cargo.lock must hold vendor/iced_wgpu alone");
    let upgraded = "[[package]]\nname = \"iced_wgpu\"\nversion = \"0.15.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n";
    assert_eq!(iced_wgpu_packages(upgraded), [true]);
}
