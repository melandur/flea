# vendor

## iced_wgpu

`iced_wgpu/` is iced_wgpu 0.14.0 exactly as crates.io ships it, MIT, `iced_wgpu/LICENSE`, with one
change: in `src/window/compositor.rs`, iced's default `web-colors` mode no longer picks
`Rgba16Float` for the swapchain. `Cargo.toml`'s `[patch.crates-io]` puts it in place of the
registry copy.

Why: with `web-colors`, iced writes gamma-encoded colours and takes the first non-sRGB surface
format. wgpu creates `Rgba16Float` swapchains in `EXTENDED_SRGB_LINEAR`, and from Mesa 26.3 the
Wayland WSI lists that format first wherever the compositor offers `wp_color_management_v1`, and
tags the surface linear (`set_tf_named(5)`, ext_linear). Hyprland then encoded the already-encoded
values a second time: measured on 2026-12-07 on RADV, Mesa 26.3.1 and Hyprland 0.57.2, Github Dark's
`#0d1117` background was shown as `#49525d` under Vulkan and as `#0d1117` under GL, and a headless
sway on the same Mesa showed it right under both. The same binary was unchanged since 2026-12-02.

On the next iced upgrade, look at that format choice in the new `iced_wgpu` first: if it already
avoids a linear float format under `web-colors`, drop this directory and the patch entry.
