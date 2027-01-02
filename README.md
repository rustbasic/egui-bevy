# egui-bevy

A small integration between egui and Bevy.

## Live Demo

[Open the browser demo](https://rustbasic.github.io/egui-bevy/)

![egui over a Bevy 3D scene](egui-bevy-v022.png)

## Showcase

[IQPush](https://rustbasic.github.io/iqpush/) is a Sokoban-style game built with egui-bevy. [Play the live demo](https://rustbasic.github.io/iqpush/) | [GitHub project](https://github.com/rustbasic/iqpush).

## Changelog

See [CHANGELOG.md](CHANGELOG.md) for release notes.

## Dependencies

| egui-bevy | [egui](https://github.com/emilk/egui) | [Bevy](https://github.com/bevyengine/bevy) |
| --- | --- | --- |
| 0.6.0–0.6.9 | 0.38.1 | ^0.20.0 |
| 0.5.0–0.5.21 | 0.38.1 | ^0.20.0 |
| 0.4.0–0.4.3 | 0.38.0 | ^0.20.0 or later |
| 0.3.2 and earlier | 0.37.0 | ^0.20.0 or later |

Starting with 0.6.0, the default Cargo features include native update modes and checked world asset spawning.

```toml
egui-bevy = "0.6.9"
```

To select either integration individually, set `default-features = false` and enable `winit` or `world-asset-validation` as needed.

## Motivation

I started this library because CJK text input worked for me in egui directly, but I couldn't get it working with `bevy_egui`. This project explores a separate integration path for using egui with Bevy.

I haven't yet evaluated the relative advantages and disadvantages of `bevy_egui` and `egui_bevy`, so this project does not claim that one is better than the other.

## Current status

The library provides `EguiBevyPlugin` to composite egui over the final Core2d or Core3d camera output after Bevy's upscaling pass. Add it after Bevy's renderer plugins and provide a callback that builds each egui frame.

Configure the graphics backend through Bevy's `RenderPlugin` before adding `EguiBevyPlugin`. Use `egui_bevy::default_plugins().set(egui_bevy::render_plugin_with_backend(egui_bevy::RenderBackend::Default))` for platform defaults. This honors `WGPU_BACKEND` when set and otherwise selects DX12 on Windows, Metal on Apple platforms, or Vulkan on other native platforms. Explicit `RenderBackend` variants override `WGPU_BACKEND`. The `default_render_plugin()` helper prefers DX12 on Windows and uses Bevy's defaults elsewhere. Enable the corresponding Bevy render features. Native GL may require `bevy_render/gles` and a compatible ANGLE setup.

On Windows with an active GL adapter, `EguiBevyPlugin` runs Bevy's `Render`, `RenderGraph`, `Core2d`, and `Core3d` schedules on one thread to reduce GL context lock contention during GPU resource preparation and camera rendering.

For Bevy PBR scenes on native GL, `EguiBevyPlugin` checks the active device and disables point-light shadows and SSAO individually when their shaders are unsupported. The `gl-pbr` feature also exposes `EguiBevyGlPbrPlugin` for applications that use the compatibility handling independently.

Use `egui_bevy::default_plugins()` to install Bevy's default plugins with egui-bevy's native console filter. This shows each recurring GL shadow texture view diagnostic and each egui sRGB framebuffer warning once per run. Applications that configure their own `LogPlugin` can set `fmt_layer: egui_bevy::render_log_layer`.

On GL backends without alternate texture view formats, including WebGL2, `EguiBevyPlugin` uses an sRGB base texture for `Rgba8Unorm` camera image targets configured with an `Rgba8UnormSrgb` view. `request_image_texture()` preserves the preview's sRGB colors on those devices.

```rust,ignore
app.add_plugins(egui_bevy::default_plugins());
app.add_plugins(EguiBevyPlugin::new(|ctx| {
    egui::Window::new("Hello").show(ctx, |ui| ui.label("Hello from egui"));
}));
```

By default, each Bevy window gets an independent egui context and UI frame. The callback runs on Bevy's main thread. The plugin forwards window-specific pointer, keyboard, DPI, and IME input, as well as clipboard copy, cut, and paste, then composites egui over the window's Core2d or Core3d view. Shared egui state across windows is also available through shared deferred viewports, described below. Each Bevy window supports one egui overlay; multiple camera views in one window are not supported. On WebAssembly, browser DOM text input is connected to the primary window only. The integration has been tested on Windows and WebAssembly; other platforms have not yet been tested.

The plugin automatically applies egui's cursor to each Bevy window. This includes resize cursors on `egui::Window` edges and corners and the text cursor over editable fields. When egui returns to its default icon, the plugin restores the application's cursor.

Use `ctx.set_theme(egui::Theme::Light)`, `ctx.set_theme(egui::Theme::Dark)`, or `ctx.set_theme(egui::ThemePreference::System)` to change the egui theme. Widgets such as sliders and separators update with the active theme. System mode follows Bevy's window theme when the backend reports it, and shared Embedded and Deferred Viewports follow the root viewport's theme. Use `ctx.set_visuals_of()` to customize each palette. Try the **Theme** controls in the [multi-viewport example](examples/multi-viewport).

Read `EguiWindowPointerInputs::get(window_entity)` after `EguiBevySet::RunUi` to receive the mouse buttons, mouse motion, wheel events, and touch events that egui did not capture in that window. A drag or touch that starts in the scene keeps receiving movement and release when it crosses an egui panel. Use `with_pointer_button_input_blocking(false)`, `with_scroll_input_blocking(false)`, or `with_touch_input_blocking(false)` to disable the corresponding filter.

Read `EguiWindowKeyboardInputs::get(window_entity)` after the same set for filtered `ButtonInput<KeyCode>`. Use it for scene controls and shortcuts that should pause while egui has keyboard focus in that window. Losing window focus or giving egui keyboard focus releases held keys in this resource. Bevy's global keyboard state and raw `KeyboardInput` messages remain available.

For a single Bevy window, the plugin also filters Bevy's global `ButtonInput<MouseButton>`, `AccumulatedMouseScroll`, and `Touches`. It clears the raw wheel and touch queues after egui reads them. With multiple Bevy windows, those global inputs and raw queues remain available. Use `EguiWindowPointerInputs` for filtering by window.

### Native app update modes

Native apps can select an update preset for the whole app. Add `EguiBevyPlugin` after Bevy's `WinitPlugin`, as provided by `egui_bevy::default_plugins()`. The default features include X11 support on Linux. Apps that already build Bevy with Wayland only can set `default-features = false` and re-enable `winit` to keep that setup.

```rust,ignore
app.add_plugins(egui_bevy::default_plugins());
app.add_plugins(
    EguiBevyPlugin::new(draw_ui).with_update_mode(egui_bevy::UpdateMode::Reactive),
);
```

| Mode | App updates while a window is visible |
| --- | --- |
| `Inherit` (default) | Use the app's existing Bevy `WinitSettings`. |
| `Continuous` | Run continuously, including when the visible windows are unfocused. |
| `Reactive` | Wake immediately for window input and when an egui repaint is due. Update about every 100 ms when idle. While unfocused, ignore raw device events. |
| `LowPower` | Wake for window events or egui repaints, with a 500 ms idle timeout. Ignore raw device events. |

`TextEdit` caret blinking uses elapsed time, so it keeps its expected cadence during infrequent updates in `LowPower`.

`Continuous`, `Reactive`, and `LowPower` use a 500 ms low-power wait when all displayed native windows are minimized. This includes the root, regular secondary windows, and Deferred Viewports. Restoring any window resumes the selected preset. Intentionally hidden windows are excluded. When the window manager cannot confirm the minimized state, the visible-window preset stays in effect.

Change `ResMut<egui_bevy::UpdateMode>` in a Bevy system to switch presets while the app is running. Selecting `Inherit` restores the app's Bevy settings from before the override. The Root Viewport demonstrates the runtime selector in the [multi-viewport example](examples/multi-viewport).

### Shared egui viewports

Enable `with_shared_viewports()` to use one egui context for the root window and its deferred child viewports. To render a child viewport in an existing secondary Bevy window, add `EguiViewport` with the same unique `ViewportId` used by `show_viewport_deferred`, as shown below. On native platforms, an unmapped deferred viewport gets a Bevy window and camera created by the plugin; on WebAssembly, deferred viewports remain embedded in the root viewport:

```rust,ignore
let inspector = egui::ViewportId::from_hash_of("inspector");

app.add_plugins(
    EguiBevyPlugin::new(move |ctx| {
        ctx.show_viewport_deferred(
            inspector,
            egui::ViewportBuilder::default().with_title("Inspector"),
            |ui, _class| {
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.label("Inspector contents");
                });
            },
        );
    })
    .with_shared_viewports(),
);

// Spawn this as an existing secondary Bevy window:
commands.spawn((Window::default(), EguiViewport(inspector)));
```

The primary window is the root viewport. Existing secondary Bevy windows are associated with deferred child viewports only when marked with `EguiViewport`; on native platforms, the plugin creates a Bevy window and camera for each unmapped deferred viewport.

Use `show_viewport_deferred_with_mode` with `ViewportDisplayMode::Embedded` to display a viewport inside its parent. Native windows handle egui's `ViewportCommand::Title`, `Decorations`, `Resizable`, `InnerSize`, `OuterPosition`, `Minimized`, `Maximized`, and `Focus`, subject to window manager support. Use `ctx.send_viewport_cmd()` for the current window or `ctx.send_viewport_cmd_to()` with a viewport ID to address another window. Pass `false` to `Minimized` or `Maximized` to restore that state. `OuterPosition` uses egui points in desktop space.

In the root or a native Deferred Viewport, check `ctx.input(|input| input.viewport().close_requested())` to respond to the window's close button. Send `egui::ViewportCommand::CancelClose` during that UI pass to keep the window open. After the user confirms, send `egui::ViewportCommand::Close` from the same viewport.

Use `show_switchable_viewport()` for a library-managed title bar in both Embedded and Deferred modes. Pass the viewport's `mode`, `open` state, and a per-viewport flag for the mode switch. `ViewportBuilder::with_close_button(bool)` controls the close button independently. The mode switch sits immediately to the left of the close button or at the right edge when the close button is hidden.

In Embedded mode, use the arrow at the left of the title bar to hide the body or restore the window to its previous size. In Deferred mode, the minimize button sits before the mode switch and close buttons. Use `ViewportBuilder::with_minimize_button(false)` to hide the collapse or minimize button. In `multi-viewport`, the entire Root Viewport menu scrolls horizontally and vertically. Use **Restore Transparent Preview** in that menu to restore the minimized window.

`ViewportBuilder::with_resizable(bool)` controls resizing in both modes. Library-managed Deferred windows have a thin outline. On Windows and Linux, a two-line corner grip appears when resizing is enabled. Try the switch, close, and resize controls in **Automatic Preview** in the [multi-viewport example](examples/multi-viewport).

While you drag a resize handle on an Embedded Viewport or `egui::Window` with a mouse or touch, egui-bevy hides tooltips. Tooltips resume normally when you release the handle.

Use `show_window_in_ui()` to place a floating egui window inside an Embedded Viewport. Pressing the inner window brings the entire viewport to the front of the root window stack.

Use `egui::ViewportBuilder::with_transparent(true)` with a library-created Deferred Viewport for per-pixel transparency. The generated camera clears to transparent and carries `EguiViewport(viewport_id)` so the app can configure its scene layers and transform. With no alpha-capable window surface on Windows, egui-bevy renders the camera and egui to an image and presents it in a layered window. The standard builder also provides `with_always_on_top()` and `with_mouse_passthrough(true)` for desktop overlays.

With `show_switchable_viewport()`, the same transparency flag lets the parent viewport show through the embedded window's background. A Bevy camera image also needs an alpha-capable format and a transparent clear color, as shown by **Transparent Preview** in `multi-viewport`.

Transparent viewports start without decorations by default. Set `with_decorations(true)` to show a title bar, or send `ViewportCommand::Decorations(bool)` to change its visibility while the window is open. On Windows layered windows, egui-bevy draws the title bar and Windows moves the entire viewport when you drag it. Try the **Transparent Preview title bar** checkbox in `multi-viewport`.

Drag resizing is disabled by default for transparent Deferred Viewports. Use `with_resizable(true)` when creating the window or `ViewportCommand::Resizable(bool)` while it is open. Windows layered windows have a 1-point border and a two-line corner grip, with wider drag targets along the edges and corners. `InnerSize` also works when drag resizing is disabled. The **Transparent Preview resizable** checkbox in `multi-viewport` starts enabled.

Each Windows layered window keeps its last presented frame while a GPU readback is pending. Readbacks resume after a minimized window is restored.

Call `request_image_texture()` inside any viewport that displays a Bevy image. It replaces the deprecated `image_texture()` alias with the same arguments. Each native viewport registers its own texture ID. The multi-viewport example displays the same camera image in an embedded Image target and in the Deferred Viewport's **Camera preview**.

Each renderer keeps image registrations for up to 10 seconds after they are no longer requested or drawn. When the same Bevy image scrolls back into view, `request_image_texture()` can reuse the cached `TextureId`. The idle cache holds up to 256 registrations and an estimated 64 MiB of texture data, evicting the oldest unused entries first. The sRGB fallback updates copies only for images drawn by egui.

To make a camera image interactive, allocate its rectangle with `egui::Sense::drag()`, draw the image and any overlay controls, then call `EguiImagePointerInput::from_response(&response)` on the image's response. Use `drag_motion(button)` and `wheel` for scene controls, and `hover_uv` for image-relative coordinates. A drag started on the exposed image continues across the overlay. The mouse wheel reaches the scene only over the exposed image.

### Running the examples

Run these commands from the repository root. All three examples share the workspace's `Cargo.lock` and `target/` directory.

- `cargo run -p egui-bevy-windows-overlay` draws egui on a simple 2D Bevy scene. [2D overlay example](examples/windows-overlay)
- `cargo run -p multi-viewport` shows mapped and automatic Deferred Viewports, interactive Image targets, transparency, and UI state restoration. Its root menu lets you select the native graphics backend, try a window close confirmation, copy screenshots, paste images, and open a link. [Multi-viewport example](examples/multi-viewport)
- `cargo run -p egui-bevy-wasm-3d-overlay` draws egui on a 3D scene on desktop. For the browser version, run `trunk serve` from the example directory and use `?renderer=webgl2` to try WebGL2 first. [3D overlay example](examples/wasm-3d-overlay)

To use independent egui contexts in two native Bevy windows, install `EguiBevyPlugin::new(draw_ui)` and give each window a camera. In a startup system, the default camera targets the primary window.

```rust,ignore
use bevy::{camera::RenderTarget, prelude::*, window::WindowRef};

let secondary = commands.spawn(Window::default()).id();
commands.spawn(Camera2d);
commands.spawn((Camera2d, RenderTarget::Window(WindowRef::Entity(secondary))));
```

### Browser graphics backends

Starting with 0.6.3, call `web_render_plugin()` before running a WASM app to try WebGPU and WebGL2 in one build. Set the preferred backend to `WebRenderBackend::WebGpu` or `WebRenderBackend::WebGl2` and pass the same canvas selector to the helper and to Bevy's `Window::canvas`.

```rust,ignore
use egui_bevy::{WebRenderBackend, web_render_plugin};

let (renderer, backend) = web_render_plugin("#bevy-canvas", WebRenderBackend::WebGpu).await?;
app.add_plugins(egui_bevy::default_plugins().set(renderer).set(WindowPlugin {
    primary_window: Some(Window {
        canvas: Some("#bevy-canvas".into()),
        ..default()
    }),
    ..default()
}));
```

The helper returns the chosen backend and falls back when the preferred backend cannot create a surface, adapter, or device. It may replace the canvas on fallback, so attach your canvas event listeners after calling it. Both wgpu backends are included by egui-bevy on WASM. For apps using Bevy's own rendering pipelines, enable Bevy's `webgl2` feature (included in its standard presets) and leave its `webgpu` feature disabled to keep those pipelines WebGL2-compatible.

The [WASM 3D overlay example](examples/wasm-3d-overlay) tries WebGPU first. Add `?renderer=webgl2` to the demo URL to try WebGL2 first. The page shows which backend was selected.

In WASM builds, the canvas and egui-bevy's browser text input share the primary viewport's focus. This keeps `TextEdit` carets blinking while the browser input receives text. Other page controls can take focus normally.

With the default `winit` feature, `request_repaint()` and `request_repaint_after()` wake Bevy on WASM. Set the browser's update mode through Bevy's `WinitSettings`.

### File drag and drop

Inspect `input.raw.hovered_files` and `input.raw.dropped_files` in `ui.input()` to accept files in a viewport. On desktop, the receiving window can use the dropped file's `path()` or read its contents with `bytes()`. In a browser, the primary canvas receives file drops. Use `path()` for the file name and `bytes_async()` to read its contents on demand.

### Screenshots

Call `ctx.request_screenshot(callback)` to capture the current viewport with the Bevy scene and egui composited together. The callback receives an `Arc<egui::ColorImage>` when the capture is ready. Embedded viewports capture their containing window. An `EguiCameraUi` captures its camera's render target.

### Clipboard images and links

Pass an `egui::ColorImage` to `ctx.copy_image()` to copy it to the system clipboard. To accept an image pasted with Ctrl+V or Command+V, read `egui::Event::PasteImage` from `input.events`. WASM image copy uses PNG and requires a secure context and browser clipboard permission. Call `copy_image()` from a user action such as a button click. If you capture a screenshot asynchronously, offer the copy button once the image is ready.

Use `ui.hyperlink()` or `ui.hyperlink_to()` to open an HTTP or HTTPS link in the default browser on native platforms. On WASM, `egui::OpenUrl::new_tab` controls whether it opens in a new tab or the current tab. Use `egui::Hyperlink::from_label_and_url(label, url).open_in_new_tab(true)` to open a link in a new tab from a widget.

### App data storage

Use `EguiBevyPlugin::new(draw_ui).with_persistence("my-app")` to save and restore UI state automatically under your app ID. Before the first UI frame, the plugin restores the theme, egui window positions and collapsed states, and other persistent widget state from the primary egui context. This includes any viewports that share that context. Keep widget and viewport IDs stable across runs so egui can find their saved state.

The plugin saves the UI state periodically and on normal app exit. On WASM, it also saves to `localStorage` when the page is hidden or left so changes such as collapsing an egui window survive an immediate reload. Try this in the [multi-viewport example](examples/multi-viewport).

With the default `winit` feature on desktop, the plugin also restores the primary window and library-created Deferred Viewports when they open. It remembers their normal windowed size and, where the window system reports position, keeps them within an available monitor. Minimized windows reopen at their last normal size.

Store app settings and other Serde values under keys you choose with `EzStorage`. Read it as `Res<EzStorage>` in Bevy systems or call `EzStorage::from_context(ctx)` inside an egui callback.

```rust,ignore
let saved_theme = storage.load::<String>("theme")?;
storage.save_async("theme", "dark")?;
```

A missing key returns `Ok(None)`. On desktop, a worker serializes owned values and writes RON files in submission order. Use `flush()` to wait for saves and check write errors. egui-bevy flushes pending writes on normal app exit. In a browser, the same API uses `localStorage` scoped to the app ID and writes synchronously.

### Checked world asset spawning

Checked spawning is available with the default Cargo features for any loader that produces a Bevy `WorldAsset`, including the glTF loader. `egui_bevy::default_plugins()` includes Bevy's `WorldSerializationPlugin` when `world-asset-validation` is enabled.

Use `CheckedWorldAssetRoot` with `EguiBevyPlugin` on roots that need validation. egui-bevy waits for the asset and its dependencies, then checks the component registration data in the app's `AppTypeRegistry`. A valid request becomes `WorldAssetRoot` and Bevy sends its usual `WorldInstanceReady` event. A failed request receives one `WorldAssetSpawnFailed` event on that entity with its asset ID, optional path, and error. The app can show that failure in its UI while other scenes keep loading. Insert `CheckedWorldAssetRoot` again after fixing the registration or reloading the asset to retry.

```rust,ignore
use egui_bevy::{CheckedWorldAssetRoot, WorldAssetSpawnFailed};

commands.spawn(CheckedWorldAssetRoot(scene_handle)).observe(
    |failure: On<WorldAssetSpawnFailed>| {
        warn!("Could not open {:?}: {}", failure.path, failure.error);
    },
);
```

## Development

This project is developed with the assistance of AI.

Contributions are welcome! Feel free to open an issue or submit a pull request.
