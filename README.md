# egui-bevy

A small integration between egui and Bevy.

## Live Demo

[Open the WebGPU demo](https://rustbasic.github.io/egui-bevy/)

![Screenshot of the Windows 3D overlay example](egui-bevy-v022.png)

## Showcase

[IQPush](https://rustbasic.github.io/iqpush/) is a Sokoban-style game built with egui-bevy. [Play the live demo](https://rustbasic.github.io/iqpush/) | [GitHub project](https://github.com/rustbasic/iqpush).

## What's new in 0.5.0

- Use `show_viewport_deferred_with_mode()` to choose an embedded viewport inside its parent or a deferred viewport in a native Bevy window. On WebAssembly, deferred viewports are embedded.
- Use `show_window_in_ui()` to keep an egui window inside its parent UI and `request_image_texture()` to display a Bevy image in egui. Existing `image_texture()` calls remain supported.
- The [multi-viewport example](examples/multi-viewport) shows the same 3D scenes in deferred viewports and Image target embedded viewports. Both views share the scene controls, and camera images preserve sRGB colors.

## Dependencies

| egui-bevy | [egui](https://github.com/emilk/egui) | [Bevy](https://github.com/bevyengine/bevy) |
| --- | --- | --- |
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

Pointer button, scroll, and touch blocking are enabled by default and can be controlled independently with `.with_pointer_button_input_blocking(false)`, `.with_scroll_input_blocking(false)`, and `.with_touch_input_blocking(false)`. While egui is using the pointer, the plugin clears Bevy's `ButtonInput<MouseButton>` in `EguiBevySet::RunUi`; button blocking does not filter raw mouse messages. When the pointer is over egui, scroll blocking resets `AccumulatedMouseScroll` after Bevy's `InputSystems` in `PreUpdate`, before the fixed main loop, and clears the `MouseWheel` queue after egui reads it. Touch blocking resets Bevy's `Touches` state after `InputSystems` and clears the `TouchInput` queue after egui reads it. The pointer-over test uses the most recently processed egui frame, so input may pass through on the first frame entering an egui area. Clearing message queues affects every Bevy reader of that message type; readers that run before `EguiBevySet::RunUi` may already have consumed the messages.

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

Use `show_viewport_deferred_with_mode` with `ViewportDisplayMode::Embedded` to display a viewport inside its parent. The multi-viewport example shows the same scene in both display modes. Its Image target option displays a Bevy camera image in an embedded viewport through `request_image_texture` and draws a contained egui window with `show_window_in_ui`.

`examples/windows-overlay` demonstrates a 2D scene with egui. `examples/multi-window` demonstrates independent egui contexts in multiple native Bevy windows (the browser version uses one canvas). `examples/multi-viewport` demonstrates an existing Bevy window mapped with `EguiViewport`, deferred windows created by the plugin, and interactive Image targets embedded in the root viewport. `examples/split-screen` compares one rotating 3D scene through two adjustable camera viewports in one Bevy window. Its left and right camera-control windows can be moved freely and are not confined to their corresponding viewports. Both windows share a single egui context and input; they are not independent camera-specific UIs. `examples/windows-3d-overlay` demonstrates a rotating 3D cube with interactive egui controls on Windows.
`examples/wasm-3d-overlay` is the WebGPU-only browser version. It is intended for GitHub Pages and requires a browser with WebGPU support; it does not include a WebGL2 fallback.

## Development

This project is developed with the assistance of AI.

Contributions are welcome! Feel free to open an issue or submit a pull request.
