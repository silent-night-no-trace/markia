pub mod client;

pub use client::{parse_keyword_array, AiConfig, AiError, OpenAiCompatibleClient};
pub use markia_core::QuantizedInt8Vector;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn int8_quantization_preserves_cosine_similarity() {
        let a = QuantizedInt8Vector::from_f32(&[0.8, 0.2, -0.4, 0.5]);
        let b = QuantizedInt8Vector::from_f32(&[0.78, 0.21, -0.39, 0.48]);
        assert!(a.cosine_similarity(&b) > 0.99);
    }
}
