# Changelog

## [0.6.9]

- Hide egui tooltips, including those from the root UI behind the window, while resizing an Embedded Viewport or `egui::Window` with a mouse or touch. Tooltips resume normally when resizing ends.
- Remember separate portrait and landscape positions and sizes on mobile WASM for Embedded Viewports and windows drawn with `egui_bevy::show_window()`. Restore the matching layout on the first frame at the rotated canvas size. Use `.with_persistence()` to keep both layouts across reloads.

## [0.6.8]

- Copy images and screenshots with `Context::copy_image()` and receive clipboard images as `egui::Event::PasteImage` on native platforms and WASM. Browser image copying writes PNG data through the Clipboard API.
- Deliver close button requests from the root window and native Deferred Viewports through `ViewportInfo::close_requested()`. Apps can keep the window open with `ViewportCommand::CancelClose` and close it after confirmation.
- Open HTTP and HTTPS links from egui widgets in the default browser on desktop. On WASM, `OpenUrl::new_tab` selects the current tab or a new tab.
- Consolidate the examples into three packages that share a Cargo target directory. The [multi-viewport example](examples/multi-viewport) demonstrates screenshot copying, image pasting, close confirmation, and hyperlinks.

## [0.6.7]

- Enable automatic egui UI state restoration with `EguiBevyPlugin::with_persistence(app_id)`. Restore the saved theme, window layout, and persistent widget state before the first UI frame.
- Restore the primary native window and library-created Deferred Viewports at their saved windowed size. Restore their positions where the window system supports it and keep them within an available monitor.
- Save the latest UI state before browser teardown on WASM. The [multi-viewport example](examples/multi-viewport) restores a window's collapsed state after an immediate reload, along with the theme and egui window layout.

## [0.6.6]

- Forward file hover and drop events to egui's `RawInput` for the receiving desktop window or the primary browser canvas. Apps can read dropped files on demand with `bytes()` on desktop or `bytes_async()` on WASM.
- Wake Bevy on WASM for immediate and delayed egui repaint requests with the default `winit` feature. Apps continue to choose their browser update mode through Bevy's `WinitSettings`.
- Support `Context::request_screenshot()` for the composited Bevy scene and egui overlay. Embedded viewports capture their containing window, and `EguiCameraUi` captures its camera's render target.

## [0.6.5]

- Keep the primary WASM viewport focused when browser keyboard focus moves from its canvas to egui-bevy's text input. This keeps `TextEdit` active and its caret blinking during text entry.
- Preserve focus on other page elements when the user selects them. Label the browser text input for assistive technology and keep it out of sequential tab navigation.

## [0.6.4]

- Extend the sRGB camera texture fallback to WebGL2. When the GL adapter lacks alternate texture views, a camera target configured as `Rgba8Unorm` with an `Rgba8UnormSrgb` view uses `Rgba8UnormSrgb` as its base format.
- Pass real elapsed time to egui so `TextEdit` carets blink at the expected rate in `LowPower` mode and with other infrequent updates.

## [0.6.3]

- Add `web_render_plugin()` and `WebRenderBackend` for browser startup. A single WASM build can try WebGPU or WebGL2 first and automatically fall back to the other backend if the preferred backend cannot create a surface, adapter, or device.
- Update the [WASM 3D overlay example](examples/wasm-3d-overlay) to show the selected backend. It tries WebGPU first by default, and `?renderer=webgl2` gives WebGL2 priority.

## [0.6.2]

- Include `EzStorage` in the standard egui-bevy dependency. Use `EguiBevyPlugin::with_persistence(app_id)` to enable app-scoped storage, then save and restore Serde values under keys chosen by the app.
- Serialize and write RON files on a worker on native platforms and flush pending saves on app exit. Browser builds store values in app-scoped `localStorage`.
- Save the chosen Light, Dark, or System theme in the [multi-viewport example](examples/multi-viewport) and restore it on the next run.

## [0.6.1]

- Add an egui collapse arrow to the left of the Embedded Viewport title bar. It hides the body and restores the previous window size when expanded.
- Add a minimize button before the switch and close buttons on library-managed Deferred Viewport title bars, including Windows layered previews. `ViewportBuilder::with_minimize_button(false)` hides the collapse or minimize button for that viewport.
- Make the entire Root Viewport menu scroll horizontally and vertically in the [multi-viewport example](examples/multi-viewport).

## [0.6.0]

- Enable `world-asset-validation` and `winit` by default. A plain egui-bevy dependency provides `CheckedWorldAssetRoot`, `WorldAssetSpawnFailed`, and the native update presets. Checked spawning applies to roots that use `CheckedWorldAssetRoot`, and the native update mode starts at `Inherit`.
- Include X11 support in the Linux defaults. Apps that manage their own window backend or Cargo feature set can use `default-features = false` and enable either feature individually.

## [0.5.21]

- Add the optional `world-asset-validation` feature. `CheckedWorldAssetRoot` waits for a Bevy `WorldAsset` and its dependencies, then checks component registration before passing the scene to Bevy's spawner.
- Send `WorldAssetSpawnFailed` once per failed request with the asset ID, optional path, and load or registration error. Apps can handle the event while other scenes continue loading. Successful requests still receive Bevy's `WorldInstanceReady` event.

## [0.5.20]

- Apply Light and Dark theme changes to egui widgets, including sliders and separators, in the same frame. System mode follows the theme reported by Bevy, and shared Embedded and Deferred Viewports follow the root viewport's theme. The [multi-viewport example](examples/multi-viewport) exposes all three modes.
- Keep unused Bevy image registrations for up to 10 seconds per renderer. When an image returns to view within that window, `request_image_texture()` can reuse its existing `TextureId`. The idle cache evicts the oldest unused registrations first above 256 entries or an estimated 64 MiB.
- Run sRGB fallback copies only for images egui draws, so keeping an image registered while it is offscreen adds no copy work.

## [0.5.19]

- Add `show_switchable_viewport()` with a title-bar button to switch between Embedded and Deferred modes. The switch and close buttons can be enabled independently for each viewport.
- Add thin outlines to Deferred Viewports with library-managed title bars and resize grips on Windows and Linux. Windows layered windows now show a 1-point border and a two-line corner grip, with wider drag targets and a color highlight on hover or resize.
- Honor `ViewportBuilder::with_transparent(true)` in Embedded mode so the parent viewport shows through the background. **Automatic Preview** and **Transparent Preview** demonstrate switching, resizing, and transparency in the [multi-viewport example](examples/multi-viewport).
- Remove the deprecated `image_texture()` alias. Use `request_image_texture()` with the same arguments.

## [0.5.18]

- Show an optional title bar on Windows layered Deferred Viewports with `ViewportBuilder::with_decorations(true)` or `ViewportCommand::Decorations(bool)`. Drag the title bar to move the entire window.
- Support dragging the edges and corners of Windows layered viewports to resize them. Drag resizing now defaults to off for transparent Deferred Viewports. Enable it with `ViewportBuilder::with_resizable(true)` or toggle it at runtime with `ViewportCommand::Resizable(bool)`. `ViewportCommand::InnerSize` continues to set the size programmatically.
- Demonstrate both options independently in the [multi-viewport example](examples/multi-viewport).

## [0.5.17]

- Draw egui after Bevy's upscaling pass in `Core2d` and `Core3d`, keeping the overlay visible on the final camera output when switching from an Embedded Viewport to a Deferred Viewport.

## [0.5.16]

- Extend Windows GL single-threaded rendering to Bevy's `RenderGraph`, `Core2d`, and `Core3d` schedules. This reduces contention for the GL context during GPU resource preparation and camera rendering.

## [0.5.15]

- Add four native app update presets through the optional `winit` feature and `EguiBevyPlugin::with_update_mode()`. `Inherit` uses the app's Bevy settings, and `Continuous` keeps updating while a window is visible. `Reactive` and `LowPower` wake on window input and egui repaint requests, with idle timeouts of 100 ms and 500 ms respectively.
- Use a 500 ms low-power wait for `Continuous`, `Reactive`, and `LowPower` when all displayed native windows are minimized. Restoring any window resumes the selected preset.
- Switch presets at runtime through the `UpdateMode` resource. The Root Viewport displays the update rate next to its mode selector, and the rotating cubes show how each preset looks in the [multi-viewport example](examples/multi-viewport).

## [0.5.14]

- Bring an Embedded Viewport to the front of the root window stack when the user presses a visible child window created with `show_window_in_ui()`. The parent viewport and its child windows move forward together.

## [0.5.13]

- Run Bevy's `Render` schedule on a single thread when Windows uses the GL backend. This reduces contention on the shared GL context while preparing GPU resources. Use Bevy's default executor if device recovery selects a different backend.

## [0.5.12]

- Limit Windows layered viewports to one pending GPU readback per window. Keep the last presented frame while the GPU is busy and wait for an active readback to finish before replacing the image on resize. Stop starting new readbacks when the window is minimized or closed.

## [0.5.11]

- Apply egui's cursor icons to each Bevy window. Resize edges and corners show directional cursors, text fields show the text cursor, and egui's default icon restores the application's cursor.

## [0.5.10]

- Add opt-in transparent native Deferred Viewports with `ViewportBuilder::with_transparent(true)`. The library creates the window and a camera with a transparent background.
- Use a borderless Windows layered window when the native surface lacks alpha compositing. Present the Bevy scene and egui overlay together with per-pixel transparency and preserve the UI layout when minimizing and restoring the window.
- Add **Transparent Preview** to the [multi-viewport example](examples/multi-viewport) to demonstrate transparency and window controls.

## [0.5.9]

- Add `EguiImagePointerInput` for interactive camera images in egui. It reports drag motion, wheel events, and normalized image coordinates while respecting overlay controls.
- Use the public input API in the [multi-viewport example](examples/multi-viewport) to share scene controls between Image targets and Deferred Viewports.
- Add `EguiWindowKeyboardInputs` for filtered physical keys per Bevy window. Release held keys when egui takes keyboard focus or the window loses focus.
- Handle egui's `Minimized`, `Maximized`, and `OuterPosition` viewport commands for native windows.
- Demonstrate scene shortcuts that pause while editing notes, native window controls, and restoring a minimized Deferred Viewport from the root in the [multi-viewport example](examples/multi-viewport).

## [0.5.8]

- Add `default_plugins()` to install Bevy's default plugin group with egui-bevy's native console log filter.

## [0.5.7]

- Report egui's sRGB framebuffer warnings once per format with the new `render_log_layer` for Bevy's `LogPlugin`. Existing `gl_shadow_view_log_layer` configurations use the same filter.

## [0.5.6]

- Fix crashes when opening an embedded sRGB camera preview on native GL devices without alternate texture view formats. Preserve the preview's sRGB colors when displaying it in egui.
- Add `gl_shadow_view_log_layer` for Bevy's `LogPlugin` to deduplicate the two recurring wgpu GL shadow texture view diagnostics in the console.

## [0.5.5]

- Apply Bevy PBR compatibility automatically on native GL when using `EguiBevyPlugin`. Check point-light shadow sampling and SSAO depth gathering separately and fall back for unsupported effects. This fixes SSAO startup failures on affected adapters.

## [0.5.4]

- Add optional native GL compatibility for Bevy PBR. `EguiBevyGlPbrPlugin` checks shader support and disables point-light shadows and SSAO independently when required.
- Compile render pipelines synchronously on Windows when GL is the selected backend to reduce contention on the shared WGL context.
- Speed up the first frame of the 3D examples with a simple diffuse material. Keep MSAA and use hardware-filtered point-light shadows in scenes that use shadow maps.
- Show an interactive 3D cube in the `graphics-backend` example. Pass `--pbr` to compare Bevy's standard PBR path.

## [0.5.3]

- Preserve egui window sizes when minimizing and restoring native viewports.
- Updated the dependency lockfiles to `pin-project-lite` 0.2.19 and `serde`, `serde_core`, and `serde_derive` 1.0.230.

## [0.5.2]

- Fixed a crash when minimizing the root window or a deferred viewport on Windows with DX12.

## [0.5.1]

- Use `EguiWindowPointerInputs` to read mouse and touch input filtered by egui for each Bevy window. Multi-window apps that relied on filtering Bevy's global pointer input should switch to this resource.
- Display Bevy images in native deferred viewports with `request_image_texture()`.
- Set a native viewport's title or size and request focus using egui's viewport commands.
- Fixed a rendering error when resizing a native viewport to a smaller size.

## [0.5.0]

- Use `show_viewport_deferred_with_mode()` to choose an embedded viewport inside its parent or a deferred viewport in a native Bevy window. On WebAssembly, deferred viewports are embedded.
- Use `show_window_in_ui()` to keep an egui window inside its parent UI and `request_image_texture()` to display a Bevy image in egui. Existing `image_texture()` calls remain supported.
- The [multi-viewport example](examples/multi-viewport) shows the same 3D scenes in deferred viewports and Image target embedded viewports. Both views share the scene controls, and camera images preserve sRGB colors.

[0.6.9]: https://github.com/rustbasic/egui-bevy/releases/tag/v0.6.9
[0.6.8]: https://github.com/rustbasic/egui-bevy/releases/tag/v0.6.8
[0.6.7]: https://github.com/rustbasic/egui-bevy/releases/tag/v0.6.7
[0.6.6]: https://github.com/rustbasic/egui-bevy/releases/tag/v0.6.6
[0.6.5]: https://github.com/rustbasic/egui-bevy/releases/tag/v0.6.5
[0.6.4]: https://github.com/rustbasic/egui-bevy/releases/tag/v0.6.4
[0.6.3]: https://github.com/rustbasic/egui-bevy/releases/tag/v0.6.3
[0.6.2]: https://github.com/rustbasic/egui-bevy/releases/tag/v0.6.2
[0.6.1]: https://github.com/rustbasic/egui-bevy/releases/tag/v0.6.1
[0.6.0]: https://github.com/rustbasic/egui-bevy/releases/tag/v0.6.0
[0.5.21]: https://github.com/rustbasic/egui-bevy/releases/tag/v0.5.21
[0.5.20]: https://github.com/rustbasic/egui-bevy/releases/tag/v0.5.20
[0.5.19]: https://github.com/rustbasic/egui-bevy/releases/tag/v0.5.19
[0.5.18]: https://github.com/rustbasic/egui-bevy/releases/tag/v0.5.18
[0.5.17]: https://github.com/rustbasic/egui-bevy/releases/tag/v0.5.17
[0.5.16]: https://github.com/rustbasic/egui-bevy/releases/tag/v0.5.16
[0.5.15]: https://github.com/rustbasic/egui-bevy/releases/tag/v0.5.15
[0.5.14]: https://github.com/rustbasic/egui-bevy/releases/tag/v0.5.14
[0.5.13]: https://github.com/rustbasic/egui-bevy/releases/tag/v0.5.13
[0.5.12]: https://github.com/rustbasic/egui-bevy/releases/tag/v0.5.12
[0.5.11]: https://github.com/rustbasic/egui-bevy/releases/tag/v0.5.11
[0.5.10]: https://github.com/rustbasic/egui-bevy/releases/tag/v0.5.10
[0.5.9]: https://github.com/rustbasic/egui-bevy/releases/tag/v0.5.9
[0.5.8]: https://github.com/rustbasic/egui-bevy/releases/tag/v0.5.8
[0.5.7]: https://github.com/rustbasic/egui-bevy/releases/tag/v0.5.7
[0.5.6]: https://github.com/rustbasic/egui-bevy/releases/tag/v0.5.6
[0.5.5]: https://github.com/rustbasic/egui-bevy/releases/tag/v0.5.5
[0.5.4]: https://github.com/rustbasic/egui-bevy/releases/tag/v0.5.4
[0.5.3]: https://github.com/rustbasic/egui-bevy/releases/tag/v0.5.3
[0.5.2]: https://github.com/rustbasic/egui-bevy/releases/tag/v0.5.2
[0.5.1]: https://github.com/rustbasic/egui-bevy/releases/tag/v0.5.1
[0.5.0]: https://github.com/rustbasic/egui-bevy/releases/tag/v0.5.0
