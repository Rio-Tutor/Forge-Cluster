//! A small, validated, row-major CPU tensor foundation for FORGE AI workloads.
//!
//! This module intentionally starts with dense f32 tensors and rank-2 matrix
//! multiplication. GPU storage and distributed tensor placement will build on
//! this API later.

#[derive(Debug, Clone, PartialEq)]
pub struct Tensor {
    shape: Vec<usize>,
    data: Vec<f32>,
}

impl Tensor {
    /// Construct a tensor after validating its dimensions and element count.
    pub fn new(shape: Vec<usize>, data: Vec<f32>) -> Result<Self, String> {
        let expected = element_count(&shape)?;
        if data.len() != expected {
            return Err(format!(
                "Tensor data length mismatch: shape requires {expected} values, received {}",
                data.len()
            ));
        }
        Ok(Self { shape, data })
    }

    /// Construct a zero-filled tensor with the requested shape.
    pub fn zeros(shape: Vec<usize>) -> Result<Self, String> {
        let count = element_count(&shape)?;
        Self::new(shape, vec![0.0; count])
    }

    pub fn shape(&self) -> &[usize] { &self.shape }
    pub fn data(&self) -> &[f32] { &self.data }
    pub fn rank(&self) -> usize { self.shape.len() }
    pub fn element_count(&self) -> usize { self.data.len() }

    /// Element-wise addition. Broadcasting is deliberately not implicit.
    pub fn add(&self, other: &Self) -> Result<Self, String> {
        if self.shape != other.shape {
            return Err(format!(
                "Tensor shape mismatch for addition: {:?} versus {:?}",
                self.shape, other.shape
            ));
        }
        let data = self.data.iter()
            .zip(&other.data)
            .map(|(left, right)| left + right)
            .collect();
        Self::new(self.shape.clone(), data)
    }

    /// Rectified Linear Unit activation: max(0, x), preserving NaN values.
    pub fn relu(&self) -> Self {
        let data = self.data.iter().map(|value| {
            if value.is_nan() { *value } else { value.max(0.0) }
        }).collect();
        Self { shape: self.shape.clone(), data }
    }

    /// Numerically stable sigmoid activation.
    pub fn sigmoid(&self) -> Self {
        let data = self.data.iter().map(|&value| {
            if value >= 0.0 {
                1.0 / (1.0 + (-value).exp())
            } else {
                let exp = value.exp();
                exp / (1.0 + exp)
            }
        }).collect();
        Self { shape: self.shape.clone(), data }
    }

    /// Matrix multiplication using FORGE's Vulkan GPU backend.
    /// The tensor API remains the same as matmul; only the execution device
    /// changes. Android currently returns an explicit unsupported error.
    pub fn matmul_gpu(&self, other: &Self) -> Result<Self, String> {
        if self.rank() != 2 || other.rank() != 2 {
            return Err("GPU matrix multiplication requires two rank-2 tensors".into());
        }

        let rows = self.shape[0];
        let inner = self.shape[1];
        let other_inner = other.shape[0];
        let columns = other.shape[1];
        if inner != other_inner {
            return Err(format!("Matrix dimensions do not align: {:?} x {:?}", self.shape, other.shape));
        }

        let rows_u32 = u32::try_from(rows).map_err(|_| "GPU matrix row count exceeds u32".to_string())?;
        let inner_u32 = u32::try_from(inner).map_err(|_| "GPU matrix inner dimension exceeds u32".to_string())?;
        let columns_u32 = u32::try_from(columns).map_err(|_| "GPU matrix column count exceeds u32".to_string())?;

        let output = crate::gpu::matmul::matmul_f32(
            &self.data, &other.data, rows_u32, inner_u32, columns_u32,
        ).map_err(|error| error.to_string())?;

        Self::new(vec![rows, columns], output)
    }

    /// Matrix multiplication for two rank-2 row-major tensors: [m, k] x [k, n].
    pub fn matmul(&self, other: &Self) -> Result<Self, String> {
        if self.rank() != 2 || other.rank() != 2 {
            return Err("Matrix multiplication requires two rank-2 tensors".into());
        }

        let rows = self.shape[0];
        let inner = self.shape[1];
        let other_inner = other.shape[0];
        let columns = other.shape[1];
        if inner != other_inner {
            return Err(format!(
                "Matrix dimensions do not align: {:?} x {:?}",
                self.shape, other.shape
            ));
        }

        // Validate the output size before allocating its backing storage.
        let output_count = element_count(&[rows, columns])?;
        let mut output = vec![0.0_f32; output_count];
        for row in 0..rows {
            for column in 0..columns {
                let mut sum = 0.0_f32;
                for index in 0..inner {
                    sum += self.data[row * inner + index]
                        * other.data[index * columns + column];
                }
                output[row * columns + column] = sum;
            }
        }

        Self::new(vec![rows, columns], output)
    }
}

fn element_count(shape: &[usize]) -> Result<usize, String> {
    if shape.is_empty() {
        return Err("Tensor shape must contain at least one dimension".into());
    }
    if shape.iter().any(|&dimension| dimension == 0) {
        return Err("Tensor dimensions must be greater than zero".into());
    }
    shape.iter().try_fold(1_usize, |count, &dimension| {
        count.checked_mul(dimension)
            .ok_or_else(|| "Tensor shape exceeds addressable memory size".to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::Tensor;

    #[test]
    fn constructs_tensor_with_valid_shape() {
        let tensor = Tensor::new(vec![2, 2], vec![1.0, 2.0, 3.0, 4.0]).unwrap();
        assert_eq!(tensor.shape(), &[2, 2]);
        assert_eq!(tensor.element_count(), 4);
    }

    #[test]
    fn rejects_data_shape_mismatch() {
        assert!(Tensor::new(vec![2, 2], vec![1.0, 2.0]).is_err());
    }

    #[test]
    fn adds_elementwise() {
        let left = Tensor::new(vec![2], vec![1.0, 2.0]).unwrap();
        let right = Tensor::new(vec![2], vec![3.0, 4.0]).unwrap();
        assert_eq!(left.add(&right).unwrap().data(), &[4.0, 6.0]);
    }

    #[test]
    fn multiplies_matrices() {
        let left = Tensor::new(vec![2, 3], vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0]).unwrap();
        let right = Tensor::new(vec![3, 2], vec![7.0, 8.0, 9.0, 10.0, 11.0, 12.0]).unwrap();
        let result = left.matmul(&right).unwrap();
        assert_eq!(result.shape(), &[2, 2]);
        assert_eq!(result.data(), &[58.0, 64.0, 139.0, 154.0]);
    }

    #[test]
    fn rejects_incompatible_matrix_dimensions() {
        let left = Tensor::zeros(vec![2, 3]).unwrap();
        let right = Tensor::zeros(vec![2, 2]).unwrap();
        assert!(left.matmul(&right).is_err());
    }

    #[test]
    fn applies_relu_and_sigmoid() {
        let input = Tensor::new(vec![3], vec![-2.0, 0.0, 2.0]).unwrap();
        assert_eq!(input.relu().data(), &[0.0, 0.0, 2.0]);
        let sigmoid = input.sigmoid();
        assert!((sigmoid.data()[0] - 0.11920292).abs() < 0.00001);
        assert!((sigmoid.data()[1] - 0.5).abs() < 0.00001);
        assert!((sigmoid.data()[2] - 0.8807971).abs() < 0.00001);
    }

    #[test]
    fn relu_preserves_nan() {
        let input = Tensor::new(vec![1], vec![f32::NAN]).unwrap();
        assert!(input.relu().data()[0].is_nan());
    }
}
