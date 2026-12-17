#[test]
fn shader_parses_and_validates() {
    let m = naga::front::wgsl::parse_str(gpu_brotli::gpu::SHADER).unwrap_or_else(|e| panic!("{}", e.emit_to_string(gpu_brotli::gpu::SHADER)));
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
        .validate(&m)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string(gpu_brotli::gpu::SHADER)));
}
