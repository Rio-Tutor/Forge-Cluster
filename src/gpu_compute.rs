//! Reusable GPU compute primitives for FORGE.
//!
//! The first operation is dense f32 matrix multiplication. This module is
//! intentionally desktop-only until the Android wgpu/Vulkan initialization
//! issue is resolved.

#[cfg(not(target_os = "android"))]
mod desktop {
    use std::error::Error;
    use std::sync::mpsc;
    use wgpu::util::DeviceExt;

    const WORKGROUP_X: u32 = 8;
    const WORKGROUP_Y: u32 = 8;

    const MATMUL_SHADER: &str = r#"
        struct MatrixParams {
            rows: u32,
            columns: u32,
            inner: u32,
            _padding: u32,
        };

        @group(0) @binding(0)
        var<storage, read> matrix_a: array<f32>;

        @group(0) @binding(1)
        var<storage, read> matrix_b: array<f32>;

        @group(0) @binding(2)
        var<storage, read_write> matrix_output: array<f32>;

        @group(0) @binding(3)
        var<uniform> params: MatrixParams;

        @compute @workgroup_size(8, 8, 1)
        fn main(@builtin(global_invocation_id) global_id: vec3<u32>) {
            let row = global_id.y;
            let column = global_id.x;

            if (row >= params.rows || column >= params.columns) {
                return;
            }

            var sum = 0.0;
            for (var index = 0u; index < params.inner; index = index + 1u) {
                let a_index = row * params.inner + index;
                let b_index = index * params.columns + column;
                sum = sum + matrix_a[a_index] * matrix_b[b_index];
            }

            let output_index = row * params.columns + column;
            matrix_output[output_index] = sum;
        }
    "#;

    /// Owns a wgpu device, queue, and reusable matrix-multiplication pipeline.
    pub struct GpuComputeEngine {
        device: wgpu::Device,
        queue: wgpu::Queue,
        adapter_name: String,
        bind_group_layout: wgpu::BindGroupLayout,
        matmul_pipeline: wgpu::ComputePipeline,
    }

    impl GpuComputeEngine {
        /// Select a high-performance platform adapter and create the reusable pipeline.
        pub fn new() -> Result<Self, Box<dyn Error + Send + Sync>> {
            pollster::block_on(Self::new_async())
        }

        async fn new_async() -> Result<Self, Box<dyn Error + Send + Sync>> {
            let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
                backends: wgpu::Backends::all(),
                ..Default::default()
            });

            let adapter = instance
                .request_adapter(&wgpu::RequestAdapterOptions {
                    power_preference: wgpu::PowerPreference::HighPerformance,
                    force_fallback_adapter: false,
                    compatible_surface: None,
                })
                .await?;

            let adapter_name = adapter.get_info().name;
            let (device, queue) = adapter
                .request_device(&wgpu::DeviceDescriptor::default())
                .await?;

            let bind_group_layout =
                device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("FORGE f32 matmul bind-group layout"),
                    entries: &[
                        storage_entry(0, true),
                        storage_entry(1, true),
                        storage_entry(2, false),
                        wgpu::BindGroupLayoutEntry {
                            binding: 3,
                            visibility: wgpu::ShaderStages::COMPUTE,
                            ty: wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Uniform,
                                has_dynamic_offset: false,
                                min_binding_size: None,
                            },
                            count: None,
                        },
                    ],
                });

            let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("FORGE f32 matmul WGSL"),
                source: wgpu::ShaderSource::Wgsl(MATMUL_SHADER.into()),
            });

            let pipeline_layout =
                device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("FORGE f32 matmul pipeline layout"),
                    bind_group_layouts: &[&bind_group_layout],
                    push_constant_ranges: &[],
                });

            let matmul_pipeline =
                device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some("FORGE f32 matmul pipeline"),
                    layout: Some(&pipeline_layout),
                    module: &shader,
                    entry_point: Some("main"),
                    compilation_options: Default::default(),
                    cache: None,
                });

            Ok(Self {
                device,
                queue,
                adapter_name,
                bind_group_layout,
                matmul_pipeline,
            })
        }

        /// Name of the selected physical adapter.
        pub fn adapter_name(&self) -> &str {
            &self.adapter_name
        }

        /// Multiply row-major A [rows, inner] by B [inner, columns] on the GPU.
        ///
        /// The returned vector is row-major with shape [rows, columns].
        pub fn matmul_f32(
            &self,
            a: &[f32],
            b: &[f32],
            rows: u32,
            inner: u32,
            columns: u32,
        ) -> Result<Vec<f32>, Box<dyn Error + Send + Sync>> {
            if rows == 0 || inner == 0 || columns == 0 {
                return Err("Matrix dimensions must all be greater than zero".into());
            }

            let a_count = (rows as usize)
                .checked_mul(inner as usize)
                .ok_or("Matrix A element count overflow")?;
            let b_count = (inner as usize)
                .checked_mul(columns as usize)
                .ok_or("Matrix B element count overflow")?;
            let output_count = (rows as usize)
                .checked_mul(columns as usize)
                .ok_or("Output element count overflow")?;

            if a.len() != a_count {
                return Err(format!(
                    "Matrix A requires {a_count} values, received {}",
                    a.len()
                ).into());
            }
            if b.len() != b_count {
                return Err(format!(
                    "Matrix B requires {b_count} values, received {}",
                    b.len()
                ).into());
            }

            let a_bytes = a_count
                .checked_mul(std::mem::size_of::<f32>())
                .ok_or("Matrix A buffer size overflow")? as u64;
            let b_bytes = b_count
                .checked_mul(std::mem::size_of::<f32>())
                .ok_or("Matrix B buffer size overflow")? as u64;
            let output_bytes = output_count
                .checked_mul(std::mem::size_of::<f32>())
                .ok_or("Output buffer size overflow")? as u64;

            // Reject workloads that exceed the selected adapter's limits before
            // asking wgpu to allocate buffers or dispatch workgroups.
            let limits = self.device.limits();
            let max_buffer_size = limits.max_buffer_size;
            let max_storage_size = u64::from(limits.max_storage_buffer_binding_size);
            for (name, bytes) in [
                ("matrix A", a_bytes),
                ("matrix B", b_bytes),
                ("matrix output", output_bytes),
            ] {
                if bytes > max_buffer_size {
                    return Err(format!(
                        "{name} requires {bytes} bytes, exceeding the adapter's maximum buffer size of {max_buffer_size} bytes"
                    ).into());
                }
                if bytes > max_storage_size {
                    return Err(format!(
                        "{name} requires {bytes} bytes, exceeding the adapter's maximum storage binding size of {max_storage_size} bytes"
                    ).into());
                }
            }
            if output_bytes > max_buffer_size {
                return Err("Matrix readback exceeds the adapter's maximum buffer size".into());
            }

            let workgroups_x = columns.div_ceil(WORKGROUP_X);
            let workgroups_y = rows.div_ceil(WORKGROUP_Y);
            let max_workgroups = limits.max_compute_workgroups_per_dimension;
            if workgroups_x > max_workgroups || workgroups_y > max_workgroups {
                return Err(format!(
                    "Matrix dispatch requires workgroups [{workgroups_x}, {workgroups_y}], exceeding the adapter limit of {max_workgroups} per dimension"
                ).into());
            }

            let a_buffer = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("FORGE matmul matrix A"),
                contents: bytemuck_f32_bytes(a),
                usage: wgpu::BufferUsages::STORAGE,
            });
            let b_buffer = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("FORGE matmul matrix B"),
                contents: bytemuck_f32_bytes(b),
                usage: wgpu::BufferUsages::STORAGE,
            });
            let output_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("FORGE matmul output"),
                size: output_bytes,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            });
            let readback_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("FORGE matmul readback"),
                size: output_bytes,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });

            let params = [rows, columns, inner, 0_u32];
            let params_bytes = u32_slice_as_bytes(&params);
            let params_buffer = self.device.create_buffer_init(
                &wgpu::util::BufferInitDescriptor {
                    label: Some("FORGE matmul dimensions"),
                    contents: params_bytes,
                    usage: wgpu::BufferUsages::UNIFORM,
                },
            );

            let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("FORGE matmul bind group"),
                layout: &self.bind_group_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: a_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: b_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: output_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: params_buffer.as_entire_binding(),
                    },
                ],
            });

            let mut encoder = self.device.create_command_encoder(
                &wgpu::CommandEncoderDescriptor {
                    label: Some("FORGE matmul command encoder"),
                },
            );

            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("FORGE matmul compute pass"),
                    timestamp_writes: None,
                });
                pass.set_pipeline(&self.matmul_pipeline);
                pass.set_bind_group(0, &bind_group, &[]);
                pass.dispatch_workgroups(workgroups_x, workgroups_y, 1);
            }

            encoder.copy_buffer_to_buffer(
                &output_buffer,
                0,
                &readback_buffer,
                0,
                output_bytes,
            );
            self.queue.submit([encoder.finish()]);

            let slice = readback_buffer.slice(..);
            let (sender, receiver) = mpsc::channel();
            slice.map_async(wgpu::MapMode::Read, move |result| {
                let _ = sender.send(result);
            });
            self.device.poll(wgpu::PollType::wait_indefinitely())?;
            receiver.recv()??;

            let mapped = slice.get_mapped_range();
            let mut output = Vec::with_capacity(output_count);
            for bytes in mapped.chunks_exact(4) {
                output.push(f32::from_le_bytes(
                    bytes.try_into().expect("four-byte f32 value"),
                ));
            }
            drop(mapped);
            readback_buffer.unmap();

            Ok(output)
        }
    }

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

    fn bytemuck_f32_bytes(values: &[f32]) -> &[u8] {
        // f32 has no padding and every bit pattern is valid. The slice remains
        // borrowed for the duration of create_buffer_init.
        unsafe {
            std::slice::from_raw_parts(
                values.as_ptr().cast::<u8>(),
                std::mem::size_of_val(values),
            )
        }
    }

    fn u32_slice_as_bytes(values: &[u32]) -> &[u8] {
        // u32 has no padding and every bit pattern is valid.
        unsafe {
            std::slice::from_raw_parts(
                values.as_ptr().cast::<u8>(),
                std::mem::size_of_val(values),
            )
        }
    }

    pub fn run_matmul_smoke_test() -> Result<(), Box<dyn Error + Send + Sync>> {
        const SIZE: u32 = 64;
        let engine = GpuComputeEngine::new()?;

        let a: Vec<f32> = (0..SIZE * SIZE)
            .map(|index| (index % 17) as f32 / 17.0 - 0.5)
            .collect();
        let b: Vec<f32> = (0..SIZE * SIZE)
            .map(|index| (index % 13) as f32 / 13.0 - 0.25)
            .collect();

        let started = std::time::Instant::now();
        let gpu_result = engine.matmul_f32(&a, &b, SIZE, SIZE, SIZE)?;
        let gpu_elapsed = started.elapsed();

        let cpu_started = std::time::Instant::now();
        let mut cpu_result = vec![0.0_f32; (SIZE * SIZE) as usize];
        for row in 0..SIZE as usize {
            for column in 0..SIZE as usize {
                let mut sum = 0.0_f32;
                for index in 0..SIZE as usize {
                    sum += a[row * SIZE as usize + index]
                        * b[index * SIZE as usize + column];
                }
                cpu_result[row * SIZE as usize + column] = sum;
            }
        }
        let cpu_elapsed = cpu_started.elapsed();

        let max_error = gpu_result
            .iter()
            .zip(&cpu_result)
            .map(|(gpu, cpu)| (gpu - cpu).abs())
            .fold(0.0_f32, f32::max);

        if max_error > 0.001 {
            return Err(format!(
                "GPU matmul verification failed: maximum absolute error {max_error}"
            ).into());
        }

        println!("FORGE GPU MATRIX MULTIPLICATION TEST");
        println!("Adapter       : {}", engine.adapter_name());
        println!("Operation     : f32 matrix multiplication");
        println!("Shapes        : [{SIZE}, {SIZE}] x [{SIZE}, {SIZE}]");
        println!("Output values : {}", gpu_result.len());
        println!("GPU time      : {:.3} ms (includes upload and readback)", gpu_elapsed.as_secs_f64() * 1000.0);
        println!("CPU reference : {:.3} ms", cpu_elapsed.as_secs_f64() * 1000.0);
        println!("Max abs error : {max_error:.7}");
        println!("Result        : verified against CPU reference");
        Ok(())
    }
}

#[cfg(not(target_os = "android"))]
pub use desktop::{GpuComputeEngine, run_matmul_smoke_test};

#[cfg(target_os = "android")]
pub struct GpuComputeEngine;

#[cfg(target_os = "android")]
impl GpuComputeEngine {
    pub fn new() -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        Err("FORGE wgpu compute is not enabled on Android yet".into())
    }
}

#[cfg(target_os = "android")]
pub fn run_matmul_smoke_test() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    Err("FORGE GPU matrix multiplication is not enabled on Android yet".into())
}
