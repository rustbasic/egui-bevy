import bevy_pbr::render::forward_io::VertexOutput;

@if(SCENE_POINT_SHADOWS)
import bevy_pbr::render::{
    mesh_view_bindings::clustered_lights,
    mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT,
    shadow_sampling::sample_shadow_cubemap_hardware,
};

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> color: vec4<f32>;

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let normal = normalize(in.world_normal);
    var light = normalize(vec3<f32>(0.5, 0.65, 1.0));
    var shadow = 1.0;
    @if(SCENE_POINT_SHADOWS) {
        // The shadow scenes each have one point light.
        let point = clustered_lights.data[0u];
        let offset = in.world_position.xyz - point.position_radius.xyz;
        light = normalize(-offset);
        if ((point.flags & POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u) {
            // For a cube shadow map, the largest axis gives the depth from the face camera.
            let radius = max(max(abs(offset.x), abs(offset.y)), abs(offset.z));
            let ray = offset + normal * (point.shadow_normal_bias * radius) + light * point.shadow_depth_bias;
            let face_depth = max(max(abs(ray.x), abs(ray.y)), abs(ray.z));
            let projected = point.light_custom_data.zw - face_depth * point.light_custom_data.xy;
            // A single hardware-filtered lookup keeps the fragment shader small.
            shadow = sample_shadow_cubemap_hardware(ray * vec3<f32>(1.0, 1.0, -1.0), projected.x / projected.y, 0u);
        }
    }
    let diffuse = 0.45 + 0.55 * shadow * max(dot(normal, light), 0.0);
    return vec4<f32>(color.rgb * diffuse, color.a);
}
