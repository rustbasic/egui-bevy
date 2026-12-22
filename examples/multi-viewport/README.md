# Multi-viewport example

The root viewport lets you open the same three scenes using Image target or Deferred Viewport.

- **Image target** demonstrates an Embedded Viewport in the root viewport. A Bevy camera renders to an image, `egui_bevy::request_image_texture` makes it available to egui, and `egui_bevy::show_window_in_ui` keeps the controls inside the embedded viewport.
- **Deferred Viewport** opens a separate Bevy window on native platforms. Mapped Inspector uses an existing window through `EguiViewport`. The plugin creates windows and cameras for Automatic Preview and Scene Controls. In a browser, the deferred requests display inside the root viewport.

Both views share the scene, controls, and notes. Over the scene outside the control panel, left-drag moves the cube, right-drag orbits the camera, and the mouse wheel resizes the cube. The Image target reads these gestures through `EguiImagePointerInput`, including when a drag that started on the exposed image crosses the control panel.

Expand **Camera preview** in a Deferred Viewport to display its Bevy camera texture. On native platforms, expand **Window controls** to change that window's title or size, or request focus for the Root Viewport. The example reads `EguiWindowPointerInputs` so input from egui in one window does not block scene controls in another.

## Run natively

From this directory, run:

```sh
cargo run
```

## Run in a browser with Trunk

Install the `wasm32-unknown-unknown` target and Trunk if needed. From this directory, run:

```sh
rustup target add wasm32-unknown-unknown
trunk serve
```

Open the URL printed by Trunk. The browser must support WebGPU.
