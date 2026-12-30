//! The unit tests that take the GPU and build a whole pack (`test_gpu` is the client's).

use sunrise_render_shaderpack::pack_images;
use sunrise_render_shaderpack::pack_textures;
use sunrise_shaders::{BUFFERS, Group};
use wgpu::TextureFormat as T;

use super::*;

/// A pack's pipelines are made together on several threads: each lands in its pass's slot,
/// and one wgpu refuses comes back by name (the pack is then built a program at a time).
#[test]
#[ignore = "daily"]
fn pipelines_compile_together_and_a_refused_one_is_named() {
    let _gpu = crate::gfx::test_gpu::lock();
    let Some((_adapter, device, _queue)) = crate::gfx::test_gpu::optional_device() else {
        return;
    };
    let layout = device.create_pipeline_layout(&Default::default());
    let module = |source: &str| {
        device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(source.into()),
        })
    };
    let job = |label: &str, module: wgpu::ShaderModule| {
        let slot = Slot::default();
        let job = ComputeJob {
            label: label.into(),
            layout: layout.clone(),
            module,
        };
        (slot.clone(), Job::Compute(slot, job))
    };
    let plain = "@compute @workgroup_size(1) fn main() {}";
    let go = std::sync::atomic::AtomicBool::new(false);
    let (slots, jobs): (Vec<_>, Vec<_>) = (0..12)
        .map(|i| job(&format!("composite{i}"), module(plain)))
        .unzip();
    // Cancelled before it starts: nothing is made (`new` then drops the pack).
    assert_eq!(compile(&device, &jobs, &true.into()), None);
    assert!(slots.iter().all(|s| s.get().is_none()));
    assert_eq!(compile(&device, &jobs, &go), None);
    assert!(slots.iter().all(|s| s.get().is_some()));
    // A binding the layout doesn't have: wgpu refuses the pipeline.
    let bound = "@group(0) @binding(0) var<storage, read_write> b: array<u32>;\n\
                 @compute @workgroup_size(1) fn main() { b[0] = 1u; }";
    let (_, bad) = job("deferred3", module(bound));
    let (slots, mut jobs): (Vec<_>, Vec<_>) =
        (0..4).map(|i| job(&format!("c{i}"), module(plain))).unzip();
    jobs.insert(2, bad);
    let (program, _why) = compile(&device, &jobs, &go).expect("the pipeline is refused");
    assert_eq!(program, "deferred3");
    // The refusal stops none of the others: they are all made.
    assert!(slots.iter().all(|s| s.get().is_some()));
}

/// #3525: naga's SPIR-V writer panicked on Photon's gbuffers programs as the pipeline was
/// made. Such a panic skips the pass, as a validation error does, and the device goes on.
#[test]
#[ignore = "daily"]
fn a_shader_compiler_panic_skips_the_pass() {
    let _gpu = crate::gfx::test_gpu::lock();
    let Some((_adapter, device, _queue)) = crate::gfx::test_gpu::optional_device() else {
        return;
    };
    let failed = checked(&device, || -> wgpu::Buffer {
        panic!("internal error: entered unreachable code: Expression [89] is not cached!")
    });
    let error = failed.expect_err("the panic comes back as an error");
    assert!(error.contains("Expression [89] is not cached!"), "{error}");
    let buffer = |usage| {
        checked(&device, || {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: 16,
                usage,
                mapped_at_creation: false,
            })
        })
    };
    // The device still makes things, and its errors still come back.
    assert!(buffer(wgpu::BufferUsages::UNIFORM).is_ok());
    assert!(buffer(wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::MAP_WRITE).is_err());
}

/// `texture.composite.colortex0` stands in for buffer 0 in composite programs until one of
/// them flips that buffer; later ones, and `final`, read the buffer (Super Duper Vanilla,
/// Bliss, SEUS PTGI HRR). Another stage's flips don't release it.
#[test]
#[ignore = "daily"]
fn a_custom_texture_over_a_buffer_ends_when_its_stage_flips_it() {
    let _gpu = crate::gfx::test_gpu::lock();
    let Some((adapter, device, _queue)) = crate::gfx::test_gpu::optional_device() else {
        return;
    };
    let textures = [pack_textures::PackTexture {
        stage: "composite".into(),
        name: "colortex0".into(),
        dimension: wgpu::TextureViewDimension::D2,
        sample_type: wgpu::TextureSampleType::Float { filterable: true },
        blur: false,
        clamp: false,
        png: false,
        image: pack_textures::Image::Atlas,
    }];
    let interface = sunrise_shaders::Interface {
        uniform_size: 48,
        initial_values: vec![0; 48],
        uniforms: Vec::new(),
        samplers: vec![sunrise_shaders::Sampler {
            name: "colortex0".into(),
            ty: "sampler2D".into(),
            binding: 1,
        }],
        outputs: vec![0],
        draw: false,
        images: Vec::new(),
        buffers: Vec::new(),
    };
    let buffers = pack_images::Buffers::new(
        &device,
        Default::default(),
        Default::default(),
        wgpu::ShaderStages::FRAGMENT,
    );
    let stand_ins = std::cell::RefCell::new(Vec::new());
    let mod_uniform_mismatches = std::cell::RefCell::new(std::collections::HashSet::new());
    let pack = Resources {
        textures: &textures,
        images: &[],
        left_out: &[],
        buffers: &buffers,
        indices: None,
        gpu: Gpu::of(&adapter, device.features()),
        storable: 0,
        rgb: 0,
        packed: [None; BUFFERS],
        released: std::cell::Cell::new(("", 0)),
        stand_ins: &stand_ins,
        shadow_linear: 0,
        jobs: None,
        mod_depth_targets: &[],
        mod_uniforms: &[],
        display_uniforms: false,
        mod_uniform_mismatches: &mod_uniform_mismatches,
        mod_depth_target: std::cell::Cell::new(None),
        depth_compare: std::cell::Cell::new(wgpu::CompareFunction::LessEqual),
        mod_depth_bias: Default::default(),
        mod_vertex: Default::default(),
    };
    let reads = |group: Group| {
        let (_, samplers, ..) = bindings(
            device.features(),
            &interface,
            "composite",
            group,
            &[1],
            None,
            &[T::Rgba8Unorm; BUFFERS],
            None,
            &mut Vec::new(),
            &pack,
        )
        .expect("the pass is kept");
        samplers[0].source
    };
    assert!(reads(Group::Composite) == Source::Atlas);
    pack.released.set(("deferred", 1));
    assert!(reads(Group::Composite) == Source::Atlas);
    pack.released.set(("composite", 1));
    assert!(reads(Group::Composite) == Source::Color(0));
    assert!(reads(Group::Final) == Source::Color(0));
}

/// Iris 1.11.7 (a probe pack of ours, #9064) didn't bind a PNG under
/// `texture.<stage>.<name>` when `name` was a name of the pack's own, no sampler of the
/// game's; a raw texture there, a PNG over `gaux2` or `noisetex`, and a `customTexture` PNG
/// were bound.
#[test]
#[ignore = "daily"]
fn a_png_under_a_name_of_its_own_is_not_bound() {
    let _gpu = crate::gfx::test_gpu::lock();
    let Some((adapter, device, _queue)) = crate::gfx::test_gpu::optional_device() else {
        return;
    };
    let texture = |stage: &str, name: &str, png: bool| pack_textures::PackTexture {
        stage: stage.into(),
        name: name.into(),
        dimension: wgpu::TextureViewDimension::D2,
        sample_type: wgpu::TextureSampleType::Float { filterable: true },
        blur: !png,
        clamp: !png,
        png,
        image: pack_textures::Image::Atlas,
    };
    let textures = [
        texture("composite", "tp", true),
        texture("composite", "tr", false),
        texture("composite", "gaux2", true),
        texture("composite", "noisetex", true),
        texture(sunrise_shaders::EVERY_STAGE, "cp", true),
    ];
    let names = ["tp", "tr", "gaux2", "noisetex", "cp"];
    let interface = sunrise_shaders::Interface {
        uniform_size: 48,
        uniforms: Vec::new(),
        samplers: names
            .iter()
            .zip(1..)
            .map(|(name, k)| sunrise_shaders::Sampler {
                name: (*name).into(),
                ty: "sampler2D".into(),
                binding: 2 * k - 1,
            })
            .collect(),
        outputs: vec![0],
        draw: false,
        images: Vec::new(),
        buffers: Vec::new(),
        initial_values: vec![0; 48],
    };
    let buffers = pack_images::Buffers::new(
        &device,
        Default::default(),
        Default::default(),
        wgpu::ShaderStages::FRAGMENT,
    );
    let stand_ins = std::cell::RefCell::new(Vec::new());
    let mod_uniform_mismatches = std::cell::RefCell::new(std::collections::HashSet::new());
    let pack = Resources {
        textures: &textures,
        images: &[],
        left_out: &[],
        buffers: &buffers,
        indices: None,
        gpu: Gpu::of(&adapter, device.features()),
        storable: 0,
        rgb: 0,
        released: std::cell::Cell::new(("", 0)),
        stand_ins: &stand_ins,
        shadow_linear: 0,
        jobs: None,
        packed: [None; BUFFERS],
        mod_depth_targets: &[],
        mod_uniforms: &[],
        display_uniforms: false,
        mod_uniform_mismatches: &mod_uniform_mismatches,
        mod_depth_target: std::cell::Cell::new(None),
        depth_compare: std::cell::Cell::new(wgpu::CompareFunction::LessEqual),
        mod_depth_bias: Default::default(),
        mod_vertex: Default::default(),
    };
    let (_, samplers, ..) = bindings(
        device.features(),
        &interface,
        "final",
        Group::Final,
        &[0],
        None,
        &[T::Rgba8Unorm; BUFFERS],
        None,
        &mut Vec::new(),
        &pack,
    )
    .expect("the pass is kept");
    let read: Vec<Source> = samplers.iter().map(|b| b.source).collect();
    assert!(
        read == [
            Source::Dummy,
            Source::Atlas,
            Source::Atlas,
            Source::Atlas,
            Source::Atlas
        ]
    );
}

/// Iris 1.11.7 runs a program whose image no `image.*` gives, and its loads read zero
/// (observed with a probe pack). Its pass is kept, the image bound to a stand-in of its
/// declared format, zero again before each pass even after one stored into it.
#[test]
#[ignore = "daily"]
fn an_image_without_an_entry_reads_zero() {
    let _gpu = crate::gfx::test_gpu::lock();
    use wgpu::TextureViewDimension as D;
    let Some((adapter, device, queue)) = crate::gfx::test_gpu::optional_device() else {
        return;
    };
    let image = |name: &str, ty: &str, format: &str, binding| sunrise_shaders::Image {
        name: name.into(),
        ty: ty.into(),
        format: format.into(),
        access: String::new(),
        binding,
        before: None,
    };
    let interface = sunrise_shaders::Interface {
        uniform_size: 48,
        initial_values: vec![0; 48],
        uniforms: Vec::new(),
        samplers: Vec::new(),
        outputs: vec![0],
        draw: false,
        images: vec![
            image("mask", "uimage3D", "r32ui", 1),
            image("other", "uimage3D", "r32ui", 2),
            image("flat", "image2D", "rgba8", 3),
        ],
        buffers: Vec::new(),
    };
    let buffers = pack_images::Buffers::new(
        &device,
        Default::default(),
        Default::default(),
        wgpu::ShaderStages::FRAGMENT,
    );
    let stand_ins = std::cell::RefCell::new(Vec::new());
    let mod_uniform_mismatches = std::cell::RefCell::new(std::collections::HashSet::new());
    let pack = Resources {
        textures: &[],
        images: &[],
        left_out: &[],
        buffers: &buffers,
        indices: None,
        gpu: Gpu::of(&adapter, device.features()),
        storable: 0,
        rgb: 0,
        packed: [None; BUFFERS],
        released: std::cell::Cell::new(("", 0)),
        stand_ins: &stand_ins,
        shadow_linear: 0,
        jobs: None,
        mod_depth_targets: &[],
        mod_uniforms: &[],
        display_uniforms: false,
        mod_uniform_mismatches: &mod_uniform_mismatches,
        mod_depth_target: std::cell::Cell::new(None),
        depth_compare: std::cell::Cell::new(wgpu::CompareFunction::LessEqual),
        mod_depth_bias: Default::default(),
        mod_vertex: Default::default(),
    };
    let mut notes = Vec::new();
    let (.., images) = bindings(
        device.features(),
        &interface,
        "composite",
        Group::Composite,
        &[0],
        None,
        &[T::Rgba8Unorm; BUFFERS],
        None,
        &mut notes,
        &pack,
    )
    .expect("the pass is kept");
    assert!(
        images
            == [
                (1, Image::StandIn(T::R32Uint, D::D3)),
                (2, Image::StandIn(T::R32Uint, D::D3)),
                (3, Image::StandIn(T::Rgba8Unorm, D::D2)),
            ]
    );
    assert_eq!(notes.len(), 3, "{notes:?}");
    // One stand-in for each format and dimension.
    let made = pack_images::stand_ins(&device, stand_ins.take());
    assert_eq!(made.len(), 2);
    let mask = pack_images::stand_in(&made, T::R32Uint, D::D3).expect("made");
    let texture = mask.view.texture();
    queue.write_texture(
        texture.as_image_copy(),
        &7u32.to_le_bytes(),
        wgpu::TexelCopyBufferLayout::default(),
        texture.size(),
    );
    let read = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 4,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    mask.clear(&mut encoder);
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &read,
            layout: wgpu::TexelCopyBufferLayout::default(),
        },
        texture.size(),
    );
    queue.submit([encoder.finish()]);
    read.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    assert_eq!(&read.slice(..).get_mapped_range().unwrap()[..], &[0; 4]);
}
