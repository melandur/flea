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

## clipboard_wayland

`clipboard_wayland/` is clipboard_wayland 0.2.2, Apache-2.0, `clipboard_wayland/LICENSE`. Its
`Cargo.toml` is rewritten by hand with metadata only (`publish = false`, no `documentation`, `keywords`
or `resolver`, none of which acts outside a workspace root), and its one source file, `src/lib.rs`,
is changed: after `defer()`, which the main window calls before it opens,
`Clipboard::connect` no longer starts smithay-clipboard. Text goes to whatever `install` was handed,
which in Flea is `src/selection.rs` `TextClip` on dnd.rs's data device, and smithay-clipboard is
started on first use only when nothing is installed (a window that got no data device) or for the
primary selection, which iced's widgets never use. The chooser never defers, so it starts
smithay-clipboard at `connect` exactly as upstream does: started inside the first Ctrl+V instead, the
worker has seen no keyboard yet and answers that paste with nothing, and drops the first copy.
`Cargo.toml`'s `[patch.crates-io]` puts it in place of the registry copy, and flea-iced depends on it
directly to call `install`.

Why: smithay-clipboard binds a `wl_data_device` of its own on the window's connection the moment the
seat has a keyboard, a few milliseconds before dnd.rs binds one. Hyprland's
`CWLDataDeviceProtocol::dataDeviceForClient` (`src/protocols/core/DataDevice.cpp`, 0.57.2) answers
with the first device a client made, and sends drag enter, motion, drop and selection to that one
alone. So on Hyprland no drop ever reached Flea, its own drags onto a folder included, and Ctrl+V
never saw another client's files (2026-12-15). Sway sends to every device, so the headless suite
could not see it; `tests/iced-headless.sh` now counts the window's `get_data_device` requests.

On the next iced upgrade, check whether `iced_winit` still connects `window_clipboard` at window
creation and whether that still reaches smithay-clipboard; if iced can be handed a clipboard, or
starts none, drop this directory and both entries in `Cargo.toml`. An upgrade that asks for another
`clipboard_wayland` version does not fail the build and Cargo prints nothing: the direct path
dependency counts as a use of the patch, so the registry copy is built beside it and iced calls that
one. `src/selection_tests.rs` `iced_reaches_the_vendored_clipboard_and_no_registry_copy` reddens on
that lock, and `tests/iced-headless.sh`'s data-device count on the window it makes.
