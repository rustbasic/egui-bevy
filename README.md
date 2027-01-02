# egui-bevy

A small integration between egui and Bevy.

## Live Demo

[Open the browser demo](https://rustbasic.github.io/egui-bevy/)

![egui over a Bevy 3D scene](egui-bevy-v022.png)

## Showcase

[IQPush](https://rustbasic.github.io/iqpush/) is a Sokoban-style game built with egui-bevy. [Play the live demo](https://rustbasic.github.io/iqpush/) | [GitHub project](https://github.com/rustbasic/iqpush).

## Quick start

Add these dependencies to your Bevy app.

```toml
egui = "0.38.1"
egui-bevy = "0.6.9"
```

Add `EguiBevyPlugin` after Bevy's renderer plugins and provide a callback that builds each egui frame.

```rust,ignore
use egui_bevy::EguiBevyPlugin;

app.add_plugins(egui_bevy::default_plugins());
app.add_plugins(EguiBevyPlugin::new(|ctx| {
    egui::Window::new("Hello").show(ctx, |ui| ui.label("Hello from egui"));
}));
```

## Dependencies

| egui-bevy | [egui](https://github.com/emilk/egui) | [Bevy](https://github.com/bevyengine/bevy) |
| --- | --- | --- |
| 0.6.0–0.6.9 | 0.38.1 | ^0.20.0 |
| 0.5.0–0.5.21 | 0.38.1 | ^0.20.0 |
| 0.4.0–0.4.3 | 0.38.0 | ^0.20.0 or later |
| 0.3.2 and earlier | 0.37.0 | ^0.20.0 or later |

## Features

- egui overlays on Bevy 2D and 3D scenes with window-specific input and CJK text entry.
- Embedded and native Deferred Viewports with window controls and optional transparency.
- Native update modes and browser startup with WebGPU and WebGL2 fallback.
- File drag and drop, screenshots, image clipboard support, and hyperlink handling.
- Automatic UI state restoration and app data storage through `EzStorage`.

On mobile WASM, Embedded Viewports and windows shown with `egui_bevy::show_window()` restore separate portrait and landscape layouts when the screen rotates. Use `.with_persistence()` to keep both layouts across reloads.

## Running the examples

Run these commands from the repository root. The examples share the workspace's Cargo target directory.

- `cargo run -p egui-bevy-windows-overlay` runs the [2D overlay example](examples/windows-overlay).
- `cargo run -p multi-viewport` runs the [multi-viewport example](examples/multi-viewport) with Embedded and Deferred Viewports, interactive camera images, and window controls.
- `cargo run -p egui-bevy-wasm-3d-overlay` runs the [3D overlay example](examples/wasm-3d-overlay) on desktop. For the browser version, run `trunk serve` from the example directory.

## Motivation

I started this library because CJK text input worked for me in egui directly, but I couldn't get it working with `bevy_egui`. This project explores a separate integration path for using egui with Bevy.

I haven't yet evaluated the relative advantages and disadvantages of `bevy_egui` and `egui_bevy`, so this project does not claim that one is better than the other.

## Documentation

- [API reference](https://docs.rs/egui-bevy)
- [Release notes](CHANGELOG.md)

This project is developed with the assistance of AI. Contributions are welcome.
