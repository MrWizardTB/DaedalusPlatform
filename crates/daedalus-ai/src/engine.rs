//! The model itself, on the CPU: load once, then answer one prompt at a time.

use std::path::Path;

use candle_core::quantized::gguf_file;
use candle_core::{Device, Tensor};
use candle_transformers::generation::{LogitsProcessor, Sampling};
use candle_transformers::models::quantized_llama::ModelWeights;
use tokenizers::Tokenizer;

use crate::model::FILES;

pub struct Engine {
    model: ModelWeights,
    tokens: Tokenizer,
    end: u32,
    device: Device,
}

impl Engine {
    pub fn load(dir: &Path) -> Result<Self, String> {
        let weights = dir.join(FILES[0].name);
        let mut f = std::fs::File::open(&weights).map_err(|e| format!("{}: {e}", weights.display()))?;
        let content = gguf_file::Content::read(&mut f).map_err(|e| e.to_string())?;
        let device = Device::Cpu;
        let model = ModelWeights::from_gguf(content, &mut f, &device).map_err(|e| e.to_string())?;
        let tokens = Tokenizer::from_file(dir.join(FILES[1].name)).map_err(|e| e.to_string())?;
        let end = tokens
            .token_to_id("<|im_end|>")
            .ok_or("the tokenizer has no end of turn")?;
        Ok(Self {
            model,
            tokens,
            end,
            device,
        })
    }

    /// The model's answer to `ask` (one turn), at most `most` tokens. `stop` is asked
    /// between tokens: `true` ends it early with what there is.
    pub fn answer(&mut self, ask: &str, most: usize, stop: &mut dyn FnMut() -> bool) -> Result<String, String> {
        let prompt = format!(
            "<|im_start|>system\nYou are a helpful coding assistant.<|im_end|>\n<|im_start|>user\n{ask}<|im_end|>\n<|im_start|>assistant\n"
        );
        let ids = self
            .tokens
            .encode(prompt, false)
            .map_err(|e| e.to_string())?
            .get_ids()
            .to_vec();
        let e = |e: candle_core::Error| e.to_string();
        // The same words every time: an IDE's suggestion should not change by chance.
        let mut pick = LogitsProcessor::from_sampling(0, Sampling::ArgMax);
        let input = Tensor::new(ids.as_slice(), &self.device)
            .map_err(e)?
            .unsqueeze(0)
            .map_err(e)?;
        let logits = self.model.forward(&input, 0).map_err(e)?.squeeze(0).map_err(e)?;
        let mut next = pick.sample(&logits).map_err(e)?;
        let mut out = Vec::new();
        for i in 0..most {
            if next == self.end || stop() {
                break;
            }
            out.push(next);
            let input = Tensor::new(&[next], &self.device).map_err(e)?.unsqueeze(0).map_err(e)?;
            let logits = self
                .model
                .forward(&input, ids.len() + i)
                .map_err(e)?
                .squeeze(0)
                .map_err(e)?;
            next = pick.sample(&logits).map_err(e)?;
        }
        self.tokens.decode(&out, true).map_err(|e| e.to_string())
    }
}
