//! GPU-backed dense row-major f32 matrix multiplication.
//! Computes A[M,K] * B[K,N] on a Vulkan compute adapter.

use std::error::Error;

/// Multiply two row-major matrices on the Vulkan GPU.
/// Inputs must contain m*k and k*n values respectively.
#[cfg(not(target_os = "android"))]
pub fn matmul_f32(a: &[f32], b: &[f32], m: u32, k: u32, n: u32)
    -> Result<Vec<f32>, Box<dyn Error + Send + Sync>>
{
    let a_len = (m as usize).checked_mul(k as usize).ok_or("A dimensions overflow")?;
    let b_len = (k as usize).checked_mul(n as usize).ok_or("B dimensions overflow")?;
    let out_len = (m as usize).checked_mul(n as usize).ok_or("Output dimensions overflow")?;
    if m == 0 || k == 0 || n == 0 {
        return Err("Matrix dimensions must be greater than zero".into());
    }
    if a.len() != a_len || b.len() != b_len {
        return Err(format!("Matrix data length mismatch: expected {a_len} and {b_len}, received {} and {}", a.len(), b.len()).into());
    }
    pollster::block_on(matmul_f32_async(a, b, m, k, n, out_len))
}

#[cfg(target_os = "android")]
pub fn matmul_f32(_a: &[f32], _b: &[f32], _m: u32, _k: u32, _n: u32)
    -> Result<Vec<f32>, Box<dyn Error + Send + Sync>>
{
    Err("FORGE GPU matrix multiplication is not enabled on Android yet.".into())
}

#[cfg(not(target_os = "android"))]
async fn matmul_f32_async(
    a: &[f32], b: &[f32], m: u32, k: u32, n: u32, output_len: usize,
) -> Result<Vec<f32>, Box<dyn Error + Send + Sync>> {
    use std::sync::mpsc;
    use wgpu::util::DeviceExt;
    const TILE: u32 = 8;

    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN, ..Default::default()
    });
    let adapter = instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        force_fallback_adapter: false,
        compatible_surface: None,
    }).await?;
    let (device, queue) = adapter.request_device(&wgpu::DeviceDescriptor::default()).await?;

    let a_bytes: Vec<u8> = a.iter().flat_map(|v| v.to_le_bytes()).collect();
    let b_bytes: Vec<u8> = b.iter().flat_map(|v| v.to_le_bytes()).collect();
    let a_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("FORGE matmul A"), contents: &a_bytes, usage: wgpu::BufferUsages::STORAGE,
    });
    let b_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("FORGE matmul B"), contents: &b_bytes, usage: wgpu::BufferUsages::STORAGE,
    });
    let output_bytes = (output_len * std::mem::size_of::<f32>()) as u64;
    let output_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("FORGE matmul output"), size: output_bytes,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let readback_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("FORGE matmul readback"), size: output_bytes,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });

    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("FORGE f32 matrix multiplication WGSL"),
        source: wgpu::ShaderSource::Wgsl(format!(r#"
            const M: u32 = {m}u;
            const K: u32 = {k}u;
            const N: u32 = {n}u;
            @group(0) @binding(0) var<storage, read> matrix_a: array<f32>;
            @group(0) @binding(1) var<storage, read> matrix_b: array<f32>;
            @group(0) @binding(2) var<storage, read_write> matrix_out: array<f32>;

            @compute @workgroup_size(8, 8, 1)
            fn main(@builtin(global_invocation_id) gid: vec3<u32>) {{
                let row = gid.y;
                let column = gid.x;
                if (row >= M || column >= N) {{ return; }}
                var sum = 0.0;
                for (var index = 0u; index < K; index = index + 1u) {{
                    sum = sum + matrix_a[row * K + index] * matrix_b[index * N + column];
                }}
                matrix_out[row * N + column] = sum;
            }}
        "#).into()),
    });

    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("FORGE matmul layout"),
        entries: &[storage_entry(0, true), storage_entry(1, true), storage_entry(2, false)],
    });
    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("FORGE matmul bind group"), layout: &layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: a_buffer.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: b_buffer.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 2, resource: output_buffer.as_entire_binding() },
        ],
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("FORGE matmul pipeline layout"),
        bind_group_layouts: &[&layout], push_constant_ranges: &[],
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("FORGE f32 matmul pipeline"), layout: Some(&pipeline_layout),
        module: &shader, entry_point: Some("main"),
        compilation_options: Default::default(), cache: None,
    });

    let started = std::time::Instant::now();
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("FORGE matmul encoder"),
    });
    {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("FORGE matmul pass"), timestamp_writes: None,
        });
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.dispatch_workgroups(n.div_ceil(TILE), m.div_ceil(TILE), 1);
    }
    encoder.copy_buffer_to_buffer(&output_buffer, 0, &readback_buffer, 0, output_bytes);
    queue.submit([encoder.finish()]);
    let slice = readback_buffer.slice(..);
    let (sender, receiver) = mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| { let _ = sender.send(result); });
    device.poll(wgpu::PollType::wait_indefinitely())?;
    receiver.recv()??;
    let elapsed = started.elapsed();

    let mapped = slice.get_mapped_range();
    let result: Vec<f32> = mapped.chunks_exact(4)
        .map(|bytes| f32::from_le_bytes(bytes.try_into().expect("four-byte float")))
        .collect();
    drop(mapped);
    readback_buffer.unmap();
    println!("GPU matmul [{m}x{k}] * [{k}x{n}] dispatch + readback: {:.3} ms",
        elapsed.as_secs_f64() * 1000.0);
    Ok(result)
}

/// Run a deterministic 32x32 test and compare every result with a CPU reference.
pub fn run_smoke_test() -> Result<(), Box<dyn Error + Send + Sync>> {
    const M: u32 = 32;
    const K: u32 = 32;
    const N: u32 = 32;
    let a: Vec<f32> = (0..M*K).map(|i| ((i/K + i%K)%7) as f32).collect();
    let b: Vec<f32> = (0..K*N).map(|i| (((i/N)*2 + i%N)%5) as f32).collect();
    let actual = matmul_f32(&a, &b, M, K, N)?;
    let mut max_error = 0.0_f32;
    for row in 0..M as usize {
        for column in 0..N as usize {
            let mut expected = 0.0_f32;
            for index in 0..K as usize {
                expected += a[row*K as usize + index] * b[index*N as usize + column];
            }
            let observed = actual[row*N as usize + column];
            let error = (expected-observed).abs();
            max_error = max_error.max(error);
            if !observed.is_finite() || error > 0.0001 {
                return Err(format!("GPU verification failed at [{row}, {column}]: expected {expected}, got {observed}").into());
            }
        }
    }
    println!("FORGE GPU MATRIX MULTIPLICATION TEST");
    println!("Operation: [{M}x{K}] * [{K}x{N}], f32");
    println!("Maximum absolute error: {max_error:.6}");
    println!("Result: all {} values verified", M*N);
    Ok(())
}

#[cfg(not(target_os = "android"))]
fn storage_entry(binding: u32, read_only: bool) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding, visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false, min_binding_size: None,
        },
        count: None,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn rejects_invalid_dimensions_before_gpu_setup() {
        #[cfg(not(target_os = "android"))]
        assert!(super::matmul_f32(&[], &[], 0, 2, 2).is_err());
    }
    #[test]
    fn rejects_wrong_input_lengths_before_gpu_setup() {
        #[cfg(not(target_os = "android"))]
        assert!(super::matmul_f32(&[1.0], &[1.0], 2, 2, 2).is_err());
    }
}
