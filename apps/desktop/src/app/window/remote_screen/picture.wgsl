// A decoded BT.601 picture (16 to 235, colour at half the size) as RGB. picture.rs runs it.

@group(0) @binding(0) var brightness: texture_2d<f32>;
@group(0) @binding(1) var blue_and_red: texture_2d<f32>;
@group(0) @binding(2) var smooth_colour: sampler;

struct Corner {
    @builtin(position) position: vec4<f32>,
    @location(0) at: vec2<f32>,
}

// One triangle that covers the whole picture.
@vertex
fn corner(@builtin(vertex_index) index: u32) -> Corner {
    let at = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return Corner(vec4<f32>(at.x * 2.0 - 1.0, 1.0 - at.y * 2.0, 0.0, 1.0), at);
}

@fragment
fn pixel(in: Corner) -> @location(0) vec4<f32> {
    let y = 1.164383 * (textureLoad(brightness, vec2<i32>(in.position.xy), 0).r - 16.0 / 255.0);
    let c = textureSample(blue_and_red, smooth_colour, in.at).rg - 128.0 / 255.0;
    return vec4<f32>(
        y + 1.596027 * c.y,
        y - 0.391762 * c.x - 0.812968 * c.y,
        y + 2.017232 * c.x,
        1.0,
    );
}
