# Multi-viewport example

The root viewport lets you open the same three scenes using Image target or Deferred Viewport.

- **Image target** demonstrates an Embedded Viewport in the root viewport. A Bevy camera renders to an image, `egui_bevy::request_image_texture` makes it available to egui, and `egui_bevy::show_window_in_ui` keeps the controls inside the embedded viewport.
- **Deferred Viewport** opens a separate Bevy window on native platforms. Mapped Inspector uses an existing window through `EguiViewport`. The plugin creates windows and cameras for Automatic Preview and Scene Controls. In a browser, the deferred requests display inside the root viewport.

Both views share the scene, controls, and notes. Over the scene outside the control panel, left-drag moves the cube, right-drag orbits the camera, and the mouse wheel resizes the cube. The Image target reads these gestures through `EguiImagePointerInput`, including when a drag that started on the exposed image crosses the control panel.

Press **A** or **D** in the Root Viewport or a native Deferred Viewport to move its cube left or right. Try the same keys while editing the notes field. The text changes and the cube stays in place because the example reads `EguiWindowKeyboardInputs` for that window.

Expand **Camera preview** in a Deferred Viewport to display its Bevy camera texture. The example reads `EguiWindowPointerInputs` so input from egui in one window does not block scene controls in another.

In a native Deferred Viewport, expand **Window controls** to change its title or size, minimize or maximize it, or move it to the X and Y coordinates in egui points. Use **Restore Deferred Viewport** in the Root Viewport to bring back a minimized window. The controls also let you restore a maximized window or request focus for the Root Viewport.

Enable **Confirm before closing a native window** in the Root Viewport, then use the close button on the root or a Deferred Viewport. Choose **Keep open** or **Close viewport** in the confirmation dialog.

Expand **Clipboard and links** in the Root Viewport. Choose **Capture screenshot** and then **Copy screenshot** when the capture is ready. Paste it into an image editor, or press Ctrl+V or Command+V in the Root Viewport to see the pasted image. The GitHub link opens using egui's standard hyperlink widget.

Select **Open Transparent Preview** in the Root Viewport to show the green cube and its controls against the desktop. The example uses `ViewportBuilder::with_transparent(true)`. On Windows, when the window surface offers no alpha compositing, the library presents the same view in a layered window.

## Run natively

Run the example from the repository root.

```sh
cargo run -p multi-viewport
```

Use **Update mode** at the top of the Root Viewport to switch presets while the example runs. The **updates/s** reading counts Bevy app updates over roughly one second. Move the pointer away from the windows and watch the rotating cubes to compare the idle cadence of **Continuous**, **Reactive**, and **LowPower**.

The `--update-mode` command-line argument sets the startup mode. Use `--update-mode=inherit` (the default), `--update-mode=continuous`, `--update-mode=reactive`, or `--update-mode=low-power`. With an explicit preset, minimize the root and all open Deferred Viewports to try the all-minimized low-power behavior. Restore any window to resume the chosen cadence.

Choose a **Graphics backend** in the Root Viewport to restart the example with that backend. You can also select it at startup. The default uses the platform backend and honors `WGPU_BACKEND`.

```sh
cargo run -p multi-viewport -- --backend dx12
cargo run -p multi-viewport -- --backend vulkan
cargo run -p multi-viewport -- --backend gl --update-mode=reactive
```

DX12 is available on Windows. The macOS menu offers Metal. Bevy logs the selected adapter at startup.

## Run in a browser with Trunk

Install the `wasm32-unknown-unknown` target and Trunk if needed. From this directory, run:

```sh
rustup target add wasm32-unknown-unknown
trunk serve
```

On a touch-enabled mobile browser, move and resize the Root Viewport menu or an Embedded Viewport, then rotate the device. Arrange the windows in the other orientation and rotate back to restore the first layout. Both layouts use the example's existing persistence setting and survive a reload.

Open the URL printed by Trunk. The browser must support WebGPU.
