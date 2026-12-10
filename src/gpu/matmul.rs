//! GPU-backed dense f32 matrix multiplication smoke test.
//!
//! This is the first AI-relevant GPU primitive in FORGE. It deliberately uses
//! fixed, small matrices so the result can be checked against a CPU reference.

use std::error::Error;

#[cfg(not(target_os = "android"))]
pub fn run_smoke_test() -> Result<(), Box<dyn Error + Send + Sync>> {
    pollster::block_on(run_smoke_test_async())
}

#[cfg(not(target_os = "android"))]
async fn run_smoke_test_async() -> Result<(), Box<dyn Error + Send + Sync>> {
    use std::sync::mpsc;
    use wgpu::util::DeviceExt;

    const M: u32 = 32;
    const K: u32 = 32;
    const N: u32 = 32;
    const TILE: u32 = 8;

    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..Default::default()
    });

    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: None,
        })
        .await?;

    let info = adapter.get_info();
    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor::default())
        .await?;

    let a: Vec<f32> = (0..M * K)
        .map(|index| ((index / K + index % K) % 7) as f32)
        .collect();
    let b: Vec<f32> = (0..K * N)
        .map(|index| (((index / N) * 2 + index % N) % 5) as f32)
        .collect();

    let a_bytes: Vec<u8> = a.iter().flat_map(|value| value.to_le_bytes()).collect();
    let b_bytes: Vec<u8> = b.iter().flat_map(|value| value.to_le_bytes()).collect();

    let a_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("FORGE matmul A"),
        contents: &a_bytes,
        usage: wgpu::BufferUsages::STORAGE,
    });
    let b_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("FORGE matmul B"),
        contents: &b_bytes,
        usage: wgpu::BufferUsages::STORAGE,
    });

    let output_bytes = (M * N * std::mem::size_of::<f32>() as u32) as u64;
    let output_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("FORGE matmul output"),
        size: output_bytes,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let readback_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("FORGE matmul readback"),
        size: output_bytes,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });

    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("FORGE f32 matrix multiplication WGSL"),
        source: wgpu::ShaderSource::Wgsl(
            format!(
                r#"
                const M: u32 = {M}u;
                const K: u32 = {K}u;
                const N: u32 = {N}u;

                @group(0) @binding(0)
                var<storage, read> matrix_a: array<f32>;

                @group(0) @binding(1)
                var<storage, read> matrix_b: array<f32>;

                @group(0) @binding(2)
                var<storage, read_write> matrix_out: array<f32>;

                @compute @workgroup_size(8, 8, 1)
                fn main(@builtin(global_invocation_id) gid: vec3<u32>) {{
                    let row = gid.y;
                    let column = gid.x;

                    if (row >= M || column >= N) {{
                        return;
                    }}

                    var sum = 0.0;
                    for (var index = 0u; index < K; index = index + 1u) {{
                        sum = sum
                            + matrix_a[row * K + index]
                            * matrix_b[index * N + column];
                    }}

                    matrix_out[row * N + column] = sum;
                }}
                "#
            )
            .into(),
        ),
    });

    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("FORGE matmul bind-group layout"),
        entries: &[
            storage_entry(0, true),
            storage_entry(1, true),
            storage_entry(2, false),
        ],
    });

    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("FORGE matmul bind group"),
        layout: &layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: a_buffer.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: b_buffer.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 2, resource: output_buffer.as_entire_binding() },
        ],
    });

    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("FORGE matmul pipeline layout"),
        bind_group_layouts: &[&layout],
        push_constant_ranges: &[],
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("FORGE f32 matrix multiplication pipeline"),
        layout: Some(&pipeline_layout),
        module: &shader,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });

    let started = std::time::Instant::now();
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("FORGE matmul command encoder"),
    });
    {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("FORGE matmul compute pass"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.dispatch_workgroups(N.div_ceil(TILE), M.div_ceil(TILE), 1);
    }
    encoder.copy_buffer_to_buffer(&output_buffer, 0, &readback_buffer, 0, output_bytes);
    queue.submit([encoder.finish()]);

    let slice = readback_buffer.slice(..);
    let (sender, receiver) = mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| {
        let _ = sender.send(result);
    });
    device.poll(wgpu::PollType::wait_indefinitely())?;
    receiver.recv()??;
    let elapsed = started.elapsed();

    let mapped = slice.get_mapped_range();
    let actual: Vec<f32> = mapped
        .chunks_exact(4)
        .map(|bytes| f32::from_le_bytes(bytes.try_into().expect("four-byte float")))
        .collect();
    drop(mapped);
    readback_buffer.unmap();

    // Independent CPU reference verifies every GPU output element.
    let mut mismatches = 0usize;
    let mut max_error = 0.0_f32;
    for row in 0..M as usize {
        for column in 0..N as usize {
            let mut expected = 0.0_f32;
            for index in 0..K as usize {
                expected += a[row * K as usize + index]
                    * b[index * N as usize + column];
            }
            let observed = actual[row * N as usize + column];
            let error = (expected - observed).abs();
            max_error = max_error.max(error);
            if !observed.is_finite() || error > 0.0001 {
                mismatches += 1;
            }
        }
    }

    println!("FORGE GPU MATRIX MULTIPLICATION TEST");
    println!("Adapter       : {}", info.name);
    println!("Backend       : {:?}", info.backend);
    println!("Operation     : [{M} x {K}] * [{K} x {N}]");
    println!("Precision     : f32");
    println!("Shader        : WGSL compute");
    println!("GPU round-trip: {:.3} ms", elapsed.as_secs_f64() * 1000.0);
    println!("Max abs error : {max_error:.6}");
    if mismatches != 0 {
        return Err(format!("GPU matrix multiplication had {mismatches} mismatched values").into());
    }
    println!("Result        : all {} values verified", M * N);
    Ok(())
}

#[cfg(target_os = "android")]
pub fn run_smoke_test() -> Result<(), Box<dyn Error + Send + Sync>> {
    Err("FORGE GPU matrix multiplication is not enabled on Android yet.".into())
}

#[cfg(not(target_os = "android"))]
fn storage_entry(binding: u32, read_only: bool) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}
