use std::env;
use std::error::Error;

use forge::{ai, gpu, gpu_compute, network, tensor, worker};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error + Send + Sync>> {
    let arguments: Vec<String> = env::args().collect();

    match arguments.get(1).map(String::as_str) {
        Some("ai") => {
            match arguments.get(2).map(String::as_str) {
                Some("run") => {
                    let (endpoint, model_index, prompt_index) =
                        match arguments.get(3).map(String::as_str) {
                            Some(value)
                                if value.starts_with("http://")
                                    || value.starts_with("https://") =>
                            {
                                (value, 4, 5)
                            }
                            _ => ("http://127.0.0.1:8080", 3, 4),
                        };
                    let model = arguments
                        .get(model_index)
                        .map(String::as_str)
                        .ok_or("Usage: forge ai run [endpoint] <model-id> <prompt>")?;
                    let prompt = arguments
                        .get(prompt_index..)
                        .ok_or("A prompt is required")?
                        .join(" ");
                    if prompt.trim().is_empty() {
                        return Err("A prompt is required".into());
                    }

                    let client =
                        ai::AiClient::new(endpoint, env::var("FORGE_AI_API_KEY").ok())?;
                    println!("Connecting to AI runtime at {endpoint}...");
                    let result = client
                        .generate(model, &prompt, ai::default_max_tokens(), 0.7)
                        .await?;
                    println!("\n{}", result.text);
                    if let Some(tokens) = result.total_tokens {
                        println!("\nTokens used: {tokens}");
                    }
                }
                _ => {
                    println!("AI commands:");
                    println!("  forge ai run [endpoint] <model-id> <prompt>");
                }
            }
        }

        Some("worker") => {
            let bind_address = arguments
                .get(2)
                .map(String::as_str)
                .unwrap_or("0.0.0.0:7878");
            let master_address = arguments.get(3).map(String::as_str);
            let advertised_address = arguments.get(4).map(String::as_str);

            if master_address.is_some() != advertised_address.is_some() {
                return Err(
                    "Worker registration requires both <master-ip:port> and <advertised-worker-ip:port>"
                        .into()
                );
            }

            worker::run_worker(
                bind_address,
                master_address,
                advertised_address,
            ).await?;
        }

        Some("gpu-info") => {
            gpu::print_vulkan_adapters()?;
        }

        Some("gpu-test") => {
            gpu::run_compute_smoke_test()?;
        }

        Some("gpu-matmul-test") => {
            gpu::matmul::run_smoke_test()?;
        }

        Some("gpu-engine-test") => {
            gpu_compute::run_matmul_smoke_test()?;
        }

        Some("tensor-gpu-demo") => {
            let left = tensor::Tensor::new(
                vec![2, 3],
                vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0],
            )?;
            let right = tensor::Tensor::new(
                vec![3, 2],
                vec![7.0, 8.0, 9.0, 10.0, 11.0, 12.0],
            )?;
            let product = left.matmul_gpu(&right)?;
            println!("FORGE GPU TENSOR DEMO");
            println!("A x B shape:  {:?}", product.shape());
            println!("A x B values: {:?}", product.data());
        }

        Some("tensor-demo") => {
            let left = tensor::Tensor::new(
                vec![2, 3],
                vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0],
            )?;
            let right = tensor::Tensor::new(
                vec![3, 2],
                vec![7.0, 8.0, 9.0, 10.0, 11.0, 12.0],
            )?;
            let product = left.matmul(&right)?;
            let activated = product.relu();

            println!("FORGE TENSOR ENGINE DEMO");
            println!("Matrix A shape: {:?}", left.shape());
            println!("Matrix B shape: {:?}", right.shape());
            println!("A × B shape:   {:?}", product.shape());
            println!("A × B values:  {:?}", product.data());
            println!("After ReLU:    {:?}", activated.data());
        }

        Some("master") => {
            let registration_bind = arguments
                .get(2)
                .map(String::as_str)
                .unwrap_or("0.0.0.0:7879");
            let config = network::MasterConfig::new(registration_bind);
            let config = match arguments.get(3).map(String::as_str) {
                Some(task_bind) => config.with_task_bind(task_bind),
                None => config,
            };

            network::run_master_with_config(config).await?;
        }

        _ => {
            println!("FORGE v0.1.0 - distributed computing prototype");
            println!();
            println!("Usage:");
            println!("  forge ai run [endpoint] <model-id> <prompt>");
            println!("  forge gpu-info");
            println!("    Detect available platform GPU adapters (Vulkan / Direct3D 12).");
            println!("  forge gpu-test");
            println!("    Run and verify a small platform GPU compute shader.");
            println!("  forge gpu-matmul-test");
            println!("    Run and verify f32 matrix multiplication on the platform GPU.");
            println!("  forge gpu-engine-test");
            println!("    Test the reusable GPU compute engine and its matrix pipeline.");
            println!("  forge tensor-gpu-demo");
            println!("    Multiply two tensors using the Vulkan GPU backend.");
            println!("  forge tensor-demo");
            println!("    Run a small CPU tensor and matrix multiplication demo.");
            println!("  forge master [registration-bind-ip:port] [master-task-bind-ip:port]");
            println!("    Master commands: list | sum-squares <limit> <chunk-size> | quit");
            println!("  forge worker [bind-ip:port] [master-ip:port advertised-worker-ip:port]");
            println!("    Omit master and advertised addresses to use automatic LAN discovery.");
            println!();
            println!("Example:");
            println!("  forge master 0.0.0.0:7879");
            println!("  forge worker 0.0.0.0:7878");
            println!("  (Manual mode is also available by supplying both addresses.)");
        }
    }

    Ok(())
}
