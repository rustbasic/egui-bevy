# egui-bevy

A small integration between egui and Bevy.

## Live Demo

[Open the WebGPU demo](https://rustbasic.github.io/egui-bevy/)

![Screenshot of the Windows 3D overlay example](egui-bevy-v022.png)

## Showcase

[IQPush](https://rustbasic.github.io/iqpush/) is a Sokoban-style game built with egui-bevy. [Play the live demo](https://rustbasic.github.io/iqpush/) | [GitHub project](https://github.com/rustbasic/iqpush).

## What's new in 0.5.1

- Use `EguiWindowPointerInputs` to read mouse and touch input filtered by egui for each Bevy window. Multi-window apps that relied on filtering Bevy's global pointer input should switch to this resource.
- Display Bevy images in native deferred viewports with `request_image_texture()`.
- Set a native viewport's title or size and request focus using egui's viewport commands.
- Fixed a rendering error when resizing a native viewport to a smaller size.

## What's new in 0.5.0

- Use `show_viewport_deferred_with_mode()` to choose an embedded viewport inside its parent or a deferred viewport in a native Bevy window. On WebAssembly, deferred viewports are embedded.
- Use `show_window_in_ui()` to keep an egui window inside its parent UI and `request_image_texture()` to display a Bevy image in egui. Existing `image_texture()` calls remain supported.
- The [multi-viewport example](examples/multi-viewport) shows the same 3D scenes in deferred viewports and Image target embedded viewports. Both views share the scene controls, and camera images preserve sRGB colors.

## Dependencies

| egui-bevy | [egui](https://github.com/emilk/egui) | [Bevy](https://github.com/bevyengine/bevy) |
| --- | --- | --- |
| 0.5.1 | 0.38.1 | ^0.20.0 |
| 0.5.0 | 0.38.1 | ^0.20.0 |
| 0.4.0–0.4.3 | 0.38.0 | ^0.20.0 or later |
| 0.3.2 and earlier | 0.37.0 | ^0.20.0 or later |

## Motivation

I started this library because CJK text input worked for me in egui directly, but I couldn't get it working with `bevy_egui`. This project explores a separate integration path for using egui with Bevy.

I haven't yet evaluated the relative advantages and disadvantages of `bevy_egui` and `egui_bevy`, so this project does not claim that one is better than the other.

## Current status

The library provides `EguiBevyPlugin` for displaying egui over Core2d or Core3d output in each Bevy window. Add it after Bevy's renderer plugins and provide a callback that builds each egui frame:

The graphics backend is configured when Bevy's `RenderPlugin` is initialized, before adding `EguiBevyPlugin`; this integration plugin does not change an already initialized renderer. Use `DefaultPlugins.set(egui_bevy::render_plugin_with_backend(egui_bevy::RenderBackend::Default))` for platform defaults: `WGPU_BACKEND` is honored when set, otherwise Windows uses DX12, Apple platforms use Metal, and other native platforms use Vulkan. Explicit `RenderBackend` variants override `WGPU_BACKEND`. The existing `default_render_plugin()` helper remains available to prefer DX12 on Windows Native while retaining Bevy defaults elsewhere. Enable the corresponding Bevy render features; native GL may require `bevy_render/gles` and a compatible ANGLE setup.

```rust,ignore
app.add_plugins(EguiBevyPlugin::new(|ctx| {
    egui::Window::new("Hello").show(ctx, |ui| ui.label("Hello from egui"));
}));
```

By default, each Bevy window gets an independent egui context and UI frame. The callback runs on Bevy's main thread. The plugin forwards window-specific pointer, keyboard, DPI, and IME input, as well as clipboard copy, cut, and paste, then composites egui over the window's Core2d or Core3d view. Shared egui state across windows is also available through shared deferred viewports, described below. Each Bevy window supports one egui overlay; multiple camera views in one window are not supported. On WebAssembly, browser DOM text input is connected to the primary window only. The integration has been tested on Windows and WebAssembly; other platforms have not yet been tested.

Read `EguiWindowPointerInputs::get(window_entity)` after `EguiBevySet::RunUi` to receive the mouse buttons, mouse motion, wheel events, and touch events that egui did not capture in that window. A drag or touch that starts in the scene keeps receiving movement and release when it crosses an egui panel. Use `with_pointer_button_input_blocking(false)`, `with_scroll_input_blocking(false)`, or `with_touch_input_blocking(false)` to disable the corresponding filter.

For a single Bevy window, the plugin also filters Bevy's global `ButtonInput<MouseButton>`, `AccumulatedMouseScroll`, and `Touches`. It clears the raw wheel and touch queues after egui reads them. With multiple Bevy windows, those global inputs and raw queues remain available. Use `EguiWindowPointerInputs` for filtering by window.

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

Use `show_viewport_deferred_with_mode` with `ViewportDisplayMode::Embedded` to display a viewport inside its parent. Native windows handle egui's `ViewportCommand::Title`, `InnerSize`, and `Focus`. Use `ctx.send_viewport_cmd()` for the current window or `ctx.send_viewport_cmd_to()` with a viewport ID to address another window.

Call `request_image_texture` inside any viewport that displays a Bevy image. Each native viewport registers its own texture ID. The multi-viewport example displays the same camera image in an embedded Image target and in the Deferred Viewport's **Camera preview**.

`examples/windows-overlay` demonstrates a 2D scene with egui. `examples/multi-window` demonstrates independent egui contexts in multiple native Bevy windows (the browser version uses one canvas). `examples/multi-viewport` demonstrates an existing Bevy window mapped with `EguiViewport`, deferred windows created by the plugin, and interactive Image targets embedded in the root viewport. `examples/split-screen` compares one rotating 3D scene through two adjustable camera viewports in one Bevy window. Its left and right camera-control windows can be moved freely and are not confined to their corresponding viewports. Both windows share a single egui context and input; they are not independent camera-specific UIs. `examples/windows-3d-overlay` demonstrates a rotating 3D cube with interactive egui controls on Windows.
`examples/wasm-3d-overlay` is the WebGPU-only browser version. It is intended for GitHub Pages and requires a browser with WebGPU support; it does not include a WebGL2 fallback.

## Development

This project is developed with the assistance of AI.

Contributions are welcome! Feel free to open an issue or submit a pull request.
