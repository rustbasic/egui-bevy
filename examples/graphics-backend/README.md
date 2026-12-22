# Graphics backend diagnostic example

This example compares Bevy rendering backends using the same diagnostic app and `egui_bevy::render_plugin_with_backend` API. Backend defaults and platform selection are provided by the library. Use the UI buttons to restart the app with another backend.

Run from the `egui-bevy` repository root:

```text
cargo run --manifest-path examples/graphics-backend/Cargo.toml
```

The command-line backend can also be selected explicitly:

```text
cargo run --manifest-path examples/graphics-backend/Cargo.toml -- --backend dx12
cargo run --manifest-path examples/graphics-backend/Cargo.toml -- --backend vulkan
cargo run --manifest-path examples/graphics-backend/Cargo.toml -- --backend gl
```

DX12 is Windows-only. The app logs the selected adapter and backend. It sets `RUST_BACKTRACE=full` to help capture diagnostic panics.

The native backends use the same 3D cube in the mapped inspector. Over the scene outside the egui controls, left-drag moves the cube, right-drag rotates it, and scrolling changes its size. The default scene uses a simple diffuse shader for a faster first frame. Pass `--pbr` to compare the backends with Bevy's standard PBR material and a scene light.

`EguiBevyPlugin` checks the GL device's point-shadow comparison sampling and depth texture gathering. It disables each effect only when its shader operation is unsupported. The example uses `egui_bevy::render_log_layer` with Bevy's `LogPlugin` to report each recurring GL shadow texture view message and each egui sRGB framebuffer warning once per run.

The app preserves `--pbr` when a backend button restarts it.
