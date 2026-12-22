@group(0) @binding(0) var source: texture_2d<f32>;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    let corner = vec2f(f32(index & 1u), f32(index >> 1u));
    return vec4f(corner * 4.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_main(@builtin(position) position: vec4f) -> @location(0) vec4f {
    // Sampling the sRGB source decodes RGB. Restore its stored encoding for egui.
    let linear = textureLoad(source, vec2i(position.xy), 0);
    let rgb = select(
        12.92 * linear.rgb,
        1.055 * pow(linear.rgb, vec3f(1.0 / 2.4)) - 0.055,
        linear.rgb > vec3f(0.0031308),
    );
    return vec4f(rgb, linear.a);
}
