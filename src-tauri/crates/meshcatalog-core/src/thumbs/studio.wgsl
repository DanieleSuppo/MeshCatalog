struct Settings {
    scale: f32,
};
@group(0) @binding(0) var<uniform> settings: Settings;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) normal: vec3<f32>,
};

fn camera(v: vec3<f32>, frame: u32) -> vec3<f32> {
    var p = v;
    switch frame {
        case 1u: { p = vec3<f32>(-v.z, v.y, v.x); }
        case 2u: { p = vec3<f32>(-v.x, v.y, -v.z); }
        case 3u: { p = vec3<f32>(v.z, v.y, -v.x); }
        default: {}
    }
    return vec3<f32>(p.x, p.y * 0.9063 - p.z * 0.4226, p.y * 0.4226 + p.z * 0.9063);
}

@vertex
fn vertex_main(@location(0) p: vec3<f32>, @location(1) normal: vec3<f32>, @builtin(instance_index) frame: u32) -> VertexOut {
    let q = camera(p, frame) * settings.scale;
    var out: VertexOut;
    out.position = vec4<f32>(q.xy, 0.5 - 0.5 * q.z, 1.0);
    out.normal = camera(normal, frame);
    return out;
}

@fragment
fn fragment_main(input: VertexOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let normal = normalize(select(-input.normal, input.normal, front));
    let key = max(0.0, dot(normal, normalize(vec3<f32>(-0.35, 0.55, 0.75))));
    let fill = max(0.0, dot(normal, normalize(vec3<f32>(0.8, 0.2, 0.4))));
    let rim = pow(1.0 - abs(normal.z), 2.0);
    return vec4<f32>(vec3<f32>(0.722, 0.741, 0.769) * (0.48 + 0.42 * key + 0.16 * fill + 0.10 * rim), 1.0);
}
