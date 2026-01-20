//! Time Series Embeddings
//!
//! Stage 3 of the Historical Intelligence System.
//! Neural-encoded market states with nearest-neighbor retrieval.

use std::collections::HashMap;
use serde::{Deserialize, Serialize};
use rand::Rng;
use crate::historical::{Tick, pip_value};

/// Configuration constants
pub const TICK_WINDOW_SIZE: usize = 256;
pub const EMBEDDING_DIM: usize = 128;

/// Tick data for embedding
#[derive(Debug, Clone)]
pub struct TickWindow {
    /// Normalized prices (relative to first price)
    pub prices: [f64; TICK_WINDOW_SIZE],
    /// Normalized volumes
    pub volumes: [f64; TICK_WINDOW_SIZE],
}

impl TickWindow {
    /// Create window from ticks
    pub fn from_ticks(ticks: &[Tick]) -> Option<Self> {
        if ticks.len() < TICK_WINDOW_SIZE {
            return None;
        }

        let start = ticks.len() - TICK_WINDOW_SIZE;
        let window_ticks = &ticks[start..];

        let base_price = window_ticks[0].mid_price();
        if base_price < 0.0001 {
            return None;
        }

        // Calculate volume statistics for normalization
        let vol_mean: f64 = window_ticks.iter().map(|t| t.volume()).sum::<f64>() / TICK_WINDOW_SIZE as f64;
        let vol_variance: f64 = window_ticks
            .iter()
            .map(|t| {
                let diff = t.volume() - vol_mean;
                diff * diff
            })
            .sum::<f64>()
            / TICK_WINDOW_SIZE as f64;
        let vol_std: f64 = vol_variance.sqrt();

        let mut prices = [0.0; TICK_WINDOW_SIZE];
        let mut volumes = [0.0; TICK_WINDOW_SIZE];

        for (i, tick) in window_ticks.iter().enumerate() {
            // Normalize price: percentage change from start
            prices[i] = (tick.mid_price() - base_price) / base_price;
            // Normalize volume: z-score
            volumes[i] = if vol_std > 0.001 {
                (tick.volume() - vol_mean) / vol_std
            } else {
                0.0
            };
        }

        Some(Self { prices, volumes })
    }
}

/// Stored embedding with metadata
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TickEmbedding {
    pub id: u64,
    pub symbol: String,
    pub timestamp: i64,
    pub embedding: Vec<f64>,
    pub future_outcome: FutureOutcome,
}

/// What happened after this tick window
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FutureOutcome {
    /// Net price change (pips)
    pub net_change_pips: f64,
    /// Max up move (pips)
    pub max_up_pips: f64,
    /// Max down move (pips)
    pub max_down_pips: f64,
    /// Volatility (std dev of returns)
    pub volatility: f64,
    /// Regime that followed (0=Up, 1=Down, 2=Range, 3=Volatile)
    pub regime: u8,
}

impl FutureOutcome {
    /// Create from future ticks
    pub fn from_ticks(ticks: &[Tick], pip: f64) -> Self {
        if ticks.len() < 64 {
            return Self::default();
        }

        let base_price = ticks[0].mid_price();
        let mut max_up = 0.0f64;
        let mut max_down = 0.0f64;
        let mut returns = Vec::with_capacity(64);

        for i in 1..64.min(ticks.len()) {
            let price = ticks[i].mid_price();
            let change_pips = (price - base_price) / pip;

            max_up = max_up.max(change_pips);
            max_down = max_down.max(-change_pips);

            if i > 0 {
                let prev_price = ticks[i - 1].mid_price();
                if prev_price > 0.0 {
                    returns.push((price - prev_price) / prev_price);
                }
            }
        }

        let final_price = ticks[63.min(ticks.len() - 1)].mid_price();
        let net_change_pips = (final_price - base_price) / pip;

        // Calculate volatility (std dev of returns)
        let volatility: f64 = if !returns.is_empty() {
            let mean: f64 = returns.iter().sum::<f64>() / returns.len() as f64;
            let variance: f64 = returns.iter().map(|r| {
                let diff = r - mean;
                diff * diff
            }).sum::<f64>() / returns.len() as f64;
            variance.sqrt()
        } else {
            0.0
        };

        // Determine regime
        let regime = if volatility > 0.002 {
            3 // Volatile
        } else if net_change_pips.abs() < 5.0 {
            2 // Ranging
        } else if net_change_pips > 0.0 {
            0 // TrendingUp
        } else {
            1 // TrendingDown
        };

        Self {
            net_change_pips,
            max_up_pips: max_up,
            max_down_pips: max_down,
            volatility,
            regime,
        }
    }
}

impl Default for FutureOutcome {
    fn default() -> Self {
        Self {
            net_change_pips: 0.0,
            max_up_pips: 0.0,
            max_down_pips: 0.0,
            volatility: 0.0,
            regime: 2,
        }
    }
}

/// Result of similarity search
#[derive(Debug, Clone)]
pub struct SimilarState {
    pub embedding: TickEmbedding,
    pub similarity: f64,
}

/// 1D CNN Encoder for tick sequences
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TickEncoder {
    /// Conv layer 1: 2 channels -> 32 channels, kernel 8, stride 4
    pub conv1_weights: Vec<Vec<Vec<f64>>>, // [out_ch, in_ch, kernel]
    pub conv1_bias: Vec<f64>,

    /// Conv layer 2: 32 channels -> 64 channels, kernel 4, stride 2
    pub conv2_weights: Vec<Vec<Vec<f64>>>,
    pub conv2_bias: Vec<f64>,

    /// Conv layer 3: 64 channels -> 128 channels, kernel 4, stride 2
    pub conv3_weights: Vec<Vec<Vec<f64>>>,
    pub conv3_bias: Vec<f64>,

    /// FC layer: 128 -> 128
    pub fc_weights: Vec<Vec<f64>>,
    pub fc_bias: Vec<f64>,
}

impl TickEncoder {
    /// Create encoder with Xavier initialization
    pub fn new() -> Self {
        let mut rng = rand::thread_rng();

        // Conv1: 2 -> 32, kernel=8
        let xavier1: f64 = (2.0_f64 / (2.0 * 8.0 + 32.0)).sqrt();
        let conv1_weights: Vec<Vec<Vec<f64>>> = (0..32)
            .map(|_| {
                (0..2)
                    .map(|_| (0..8).map(|_| rng.gen_range(-xavier1..xavier1)).collect())
                    .collect()
            })
            .collect();
        let conv1_bias = vec![0.0; 32];

        // Conv2: 32 -> 64, kernel=4
        let xavier2: f64 = (2.0_f64 / (32.0 * 4.0 + 64.0)).sqrt();
        let conv2_weights: Vec<Vec<Vec<f64>>> = (0..64)
            .map(|_| {
                (0..32)
                    .map(|_| (0..4).map(|_| rng.gen_range(-xavier2..xavier2)).collect())
                    .collect()
            })
            .collect();
        let conv2_bias = vec![0.0; 64];

        // Conv3: 64 -> 128, kernel=4
        let xavier3: f64 = (2.0_f64 / (64.0 * 4.0 + 128.0)).sqrt();
        let conv3_weights: Vec<Vec<Vec<f64>>> = (0..128)
            .map(|_| {
                (0..64)
                    .map(|_| (0..4).map(|_| rng.gen_range(-xavier3..xavier3)).collect())
                    .collect()
            })
            .collect();
        let conv3_bias = vec![0.0; 128];

        // FC: 128 -> 128
        let xavier_fc: f64 = (2.0_f64 / 256.0).sqrt();
        let fc_weights: Vec<Vec<f64>> = (0..EMBEDDING_DIM)
            .map(|_| (0..128).map(|_| rng.gen_range(-xavier_fc..xavier_fc)).collect())
            .collect();
        let fc_bias = vec![0.0; EMBEDDING_DIM];

        Self {
            conv1_weights,
            conv1_bias,
            conv2_weights,
            conv2_bias,
            conv3_weights,
            conv3_bias,
            fc_weights,
            fc_bias,
        }
    }

    /// Encode a tick window to embedding
    pub fn encode(&self, window: &TickWindow) -> Vec<f64> {
        // Input: [2, 256] (price and volume channels)
        let input = vec![window.prices.to_vec(), window.volumes.to_vec()];

        // Conv1: [2, 256] -> [32, 62] (stride 4, kernel 8)
        let conv1_out = self.conv1d(&input, &self.conv1_weights, &self.conv1_bias, 8, 4);
        let relu1 = self.relu(&conv1_out);

        // Conv2: [32, 62] -> [64, 29] (stride 2, kernel 4)
        let conv2_out = self.conv1d(&relu1, &self.conv2_weights, &self.conv2_bias, 4, 2);
        let relu2 = self.relu(&conv2_out);

        // Conv3: [64, 29] -> [128, 13] (stride 2, kernel 4)
        let conv3_out = self.conv1d(&relu2, &self.conv3_weights, &self.conv3_bias, 4, 2);
        let relu3 = self.relu(&conv3_out);

        // Global average pooling: [128, 13] -> [128]
        let pooled = self.global_avg_pool(&relu3);

        // FC layer: [128] -> [128]
        let fc_out = self.linear(&pooled, &self.fc_weights, &self.fc_bias);

        // L2 normalize
        self.normalize(&fc_out)
    }

    /// 1D convolution
    fn conv1d(
        &self,
        input: &[Vec<f64>],
        weights: &[Vec<Vec<f64>>],
        bias: &[f64],
        kernel_size: usize,
        stride: usize,
    ) -> Vec<Vec<f64>> {
        let in_channels = input.len();
        let in_len = input[0].len();
        let out_channels = weights.len();

        if in_len < kernel_size {
            return vec![vec![0.0]; out_channels];
        }

        let out_len = (in_len - kernel_size) / stride + 1;
        let mut output = vec![vec![0.0; out_len]; out_channels];

        for oc in 0..out_channels {
            for i in 0..out_len {
                let mut sum = bias[oc];
                for ic in 0..in_channels.min(weights[oc].len()) {
                    for k in 0..kernel_size.min(weights[oc][ic].len()) {
                        let idx = i * stride + k;
                        if idx < in_len {
                            sum += input[ic][idx] * weights[oc][ic][k];
                        }
                    }
                }
                output[oc][i] = sum;
            }
        }

        output
    }

    /// ReLU activation
    fn relu(&self, input: &[Vec<f64>]) -> Vec<Vec<f64>> {
        input
            .iter()
            .map(|channel| channel.iter().map(|&x| x.max(0.0)).collect())
            .collect()
    }

    /// Global average pooling
    fn global_avg_pool(&self, input: &[Vec<f64>]) -> Vec<f64> {
        input
            .iter()
            .map(|channel| {
                if channel.is_empty() {
                    0.0
                } else {
                    channel.iter().sum::<f64>() / channel.len() as f64
                }
            })
            .collect()
    }

    /// Linear layer
    fn linear(&self, input: &[f64], weights: &[Vec<f64>], bias: &[f64]) -> Vec<f64> {
        let mut output = vec![0.0; weights.len()];
        for (i, (w, b)) in weights.iter().zip(bias.iter()).enumerate() {
            let mut sum = *b;
            for (j, &x) in input.iter().enumerate() {
                if j < w.len() {
                    sum += x * w[j];
                }
            }
            output[i] = sum;
        }
        output
    }

    /// L2 normalize
    fn normalize(&self, input: &[f64]) -> Vec<f64> {
        let mag: f64 = input.iter().map(|x| x * x).sum::<f64>().sqrt();
        if mag < 1e-10 {
            return input.to_vec();
        }
        input.iter().map(|x| x / mag).collect()
    }

    /// Train using contrastive loss (triplet)
    pub fn train_contrastive(
        &mut self,
        anchor: &TickWindow,
        positive: &TickWindow,
        negative: &TickWindow,
        learning_rate: f64,
    ) {
        let anchor_emb = self.encode(anchor);
        let positive_emb = self.encode(positive);
        let negative_emb = self.encode(negative);

        // Triplet loss: max(0, d(a,p) - d(a,n) + margin)
        let d_ap = euclidean_distance(&anchor_emb, &positive_emb);
        let d_an = euclidean_distance(&anchor_emb, &negative_emb);
        let margin = 0.5;

        let loss = (d_ap - d_an + margin).max(0.0);

        if loss > 0.0 {
            // Simplified gradient update (would need full backprop in production)
            // For now, just nudge weights slightly in the right direction
            let lr = learning_rate * loss * 0.01;

            // Update FC layer weights (simplified)
            for i in 0..self.fc_weights.len().min(EMBEDDING_DIM) {
                for j in 0..self.fc_weights[i].len() {
                    // Move toward positive, away from negative
                    let grad = (positive_emb[i % positive_emb.len()] - negative_emb[i % negative_emb.len()])
                        * anchor_emb[j % anchor_emb.len()];
                    self.fc_weights[i][j] += lr * grad;
                }
            }
        }
    }
}

impl Default for TickEncoder {
    fn default() -> Self {
        Self::new()
    }
}

/// Vector index for tick embeddings
#[derive(Debug, Serialize, Deserialize)]
pub struct TickEmbeddingIndex {
    pub embeddings: Vec<TickEmbedding>,
    pub symbol_offsets: HashMap<String, (usize, usize)>,
    pub build_timestamp: i64,
}

impl TickEmbeddingIndex {
    /// Create new empty index
    pub fn new() -> Self {
        Self {
            embeddings: Vec::new(),
            symbol_offsets: HashMap::new(),
            build_timestamp: chrono::Utc::now().timestamp(),
        }
    }

    /// Add embeddings for a symbol
    pub fn add_embeddings(&mut self, symbol: &str, embeddings: Vec<TickEmbedding>) {
        let start = self.embeddings.len();
        self.embeddings.extend(embeddings);
        let end = self.embeddings.len();
        self.symbol_offsets.insert(symbol.to_string(), (start, end));
    }

    /// Get total embedding count
    pub fn len(&self) -> usize {
        self.embeddings.len()
    }

    /// Check if empty
    pub fn is_empty(&self) -> bool {
        self.embeddings.is_empty()
    }
}

impl Default for TickEmbeddingIndex {
    fn default() -> Self {
        Self::new()
    }
}

/// Runtime embedding engine
pub struct EmbeddingEngine {
    encoder: TickEncoder,
    index: TickEmbeddingIndex,
}

impl EmbeddingEngine {
    /// Load from binary files
    pub fn load(encoder_path: &str, index_path: &str) -> anyhow::Result<Self> {
        let encoder_data = std::fs::read(encoder_path)?;
        let encoder: TickEncoder = bincode::deserialize(&encoder_data)?;

        let index_data = std::fs::read(index_path)?;
        let index: TickEmbeddingIndex = bincode::deserialize(&index_data)?;

        Ok(Self { encoder, index })
    }

    /// Create from existing components
    pub fn from_parts(encoder: TickEncoder, index: TickEmbeddingIndex) -> Self {
        Self { encoder, index }
    }

    /// Get similar historical states
    pub fn get_similar_states(
        &self,
        symbol: &str,
        recent_ticks: &[Tick],
        k: usize,
    ) -> Vec<SimilarState> {
        // Build window from recent ticks
        let window = match TickWindow::from_ticks(recent_ticks) {
            Some(w) => w,
            None => return vec![],
        };

        // Encode current state
        let query_emb = self.encoder.encode(&window);

        // Get symbol range
        let (start, end) = match self.index.symbol_offsets.get(symbol) {
            Some(range) => *range,
            None => return vec![],
        };

        // Compute similarities
        let mut scores: Vec<(usize, f64)> = (start..end)
            .map(|i| {
                let sim = cosine_similarity(&query_emb, &self.index.embeddings[i].embedding);
                (i, sim)
            })
            .collect();

        // Sort by similarity descending
        scores.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));

        // Return top k
        scores
            .iter()
            .take(k)
            .map(|(idx, sim)| SimilarState {
                embedding: self.index.embeddings[*idx].clone(),
                similarity: *sim,
            })
            .collect()
    }

    /// Format for LLM context
    pub fn format_for_llm(&self, similar: &[SimilarState]) -> String {
        if similar.is_empty() {
            return "No similar historical tick states found.\n".to_string();
        }

        let mut output = String::new();
        output.push_str(&format!(
            "Similar Historical Tick States ({} found):\n",
            similar.len()
        ));

        // Aggregate outcomes
        let mut up_moves = Vec::new();
        let mut down_moves = Vec::new();
        let mut net_changes = Vec::new();

        for s in similar {
            up_moves.push(s.embedding.future_outcome.max_up_pips);
            down_moves.push(s.embedding.future_outcome.max_down_pips);
            net_changes.push(s.embedding.future_outcome.net_change_pips);
        }

        let avg_up: f64 = up_moves.iter().sum::<f64>() / up_moves.len() as f64;
        let avg_down: f64 = down_moves.iter().sum::<f64>() / down_moves.len() as f64;
        let avg_net: f64 = net_changes.iter().sum::<f64>() / net_changes.len() as f64;
        let bullish_pct =
            net_changes.iter().filter(|&&x| x > 0.0).count() as f64 / net_changes.len() as f64;

        output.push_str("  After similar states:\n");
        output.push_str(&format!(
            "    Avg upside: +{:.1} pips, Avg downside: -{:.1} pips\n",
            avg_up, avg_down
        ));
        output.push_str(&format!(
            "    Net direction: {:+.1} pips ({:.1}% bullish)\n",
            avg_net,
            bullish_pct * 100.0
        ));

        output.push_str("\nTop 3 Most Similar Historical States:\n");
        for (i, s) in similar.iter().take(3).enumerate() {
            let date = chrono::DateTime::from_timestamp_millis(s.embedding.timestamp)
                .map(|dt| dt.format("%Y-%m-%d %H:%M").to_string())
                .unwrap_or_else(|| "Unknown".to_string());

            output.push_str(&format!(
                "  {}. {} (Similarity: {:.1}%): {:+.1} pips (up {:.1}, down {:.1})\n",
                i + 1,
                date,
                s.similarity * 100.0,
                s.embedding.future_outcome.net_change_pips,
                s.embedding.future_outcome.max_up_pips,
                s.embedding.future_outcome.max_down_pips,
            ));
        }

        output
    }

    /// Get encoder reference
    pub fn encoder(&self) -> &TickEncoder {
        &self.encoder
    }

    /// Get index reference
    pub fn index(&self) -> &TickEmbeddingIndex {
        &self.index
    }
}

/// Euclidean distance between vectors
fn euclidean_distance(a: &[f64], b: &[f64]) -> f64 {
    a.iter()
        .zip(b.iter())
        .map(|(x, y)| (x - y).powi(2))
        .sum::<f64>()
        .sqrt()
}

/// Cosine similarity between vectors
fn cosine_similarity(a: &[f64], b: &[f64]) -> f64 {
    let dot: f64 = a.iter().zip(b.iter()).map(|(x, y)| x * y).sum();
    let mag_a: f64 = a.iter().map(|x| x * x).sum::<f64>().sqrt();
    let mag_b: f64 = b.iter().map(|x| x * x).sum::<f64>().sqrt();

    if mag_a < 1e-10 || mag_b < 1e-10 {
        return 0.0;
    }

    dot / (mag_a * mag_b)
}

/// Embedding builder for processing tick data
pub struct EmbeddingBuilder {
    symbol: String,
    encoder: TickEncoder,
    embeddings: Vec<TickEmbedding>,
    pip_value: f64,
    sample_interval: usize,
}

impl EmbeddingBuilder {
    /// Create new builder
    pub fn new(symbol: &str, encoder: TickEncoder, sample_interval: usize) -> Self {
        Self {
            symbol: symbol.to_string(),
            encoder,
            embeddings: Vec::new(),
            pip_value: pip_value(symbol),
            sample_interval,
        }
    }

    /// Process ticks and build embeddings
    pub fn process_ticks(&mut self, ticks: &[Tick]) {
        if ticks.len() < TICK_WINDOW_SIZE + 64 {
            return;
        }

        // Sample every N ticks to avoid too many embeddings
        let mut i = TICK_WINDOW_SIZE;
        while i + 64 < ticks.len() {
            let window = match TickWindow::from_ticks(&ticks[..i]) {
                Some(w) => w,
                None => {
                    i += self.sample_interval;
                    continue;
                }
            };

            let embedding = self.encoder.encode(&window);
            let future_outcome = FutureOutcome::from_ticks(&ticks[i..], self.pip_value);

            self.embeddings.push(TickEmbedding {
                id: self.embeddings.len() as u64,
                symbol: self.symbol.clone(),
                timestamp: ticks[i - 1].timestamp,
                embedding,
                future_outcome,
            });

            i += self.sample_interval;
        }
    }

    /// Build final embeddings
    pub fn build(self) -> Vec<TickEmbedding> {
        self.embeddings
    }

    /// Get progress
    pub fn progress(&self) -> usize {
        self.embeddings.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tick_window_creation() {
        let ticks: Vec<Tick> = (0..TICK_WINDOW_SIZE)
            .map(|i| Tick {
                timestamp: i as i64 * 1000,
                ask: 1.10000 + (i as f64) * 0.00001,
                bid: 1.09990 + (i as f64) * 0.00001,
                ask_vol: 1.0,
                bid_vol: 1.0,
            })
            .collect();

        let window = TickWindow::from_ticks(&ticks).unwrap();

        // First price should be ~0 (normalized)
        assert!(window.prices[0].abs() < 0.001);
        // Last price should be positive (price increased)
        assert!(window.prices[TICK_WINDOW_SIZE - 1] > 0.0);
    }

    #[test]
    fn test_encoder_output_shape() {
        let encoder = TickEncoder::new();

        let window = TickWindow {
            prices: [0.0; TICK_WINDOW_SIZE],
            volumes: [0.0; TICK_WINDOW_SIZE],
        };

        let embedding = encoder.encode(&window);
        assert_eq!(embedding.len(), EMBEDDING_DIM);

        // Embedding should be normalized (magnitude ~1)
        let mag: f64 = embedding.iter().map(|x| x * x).sum::<f64>().sqrt();
        assert!((mag - 1.0).abs() < 0.01);
    }

    #[test]
    fn test_cosine_similarity() {
        let a = vec![1.0, 0.0, 0.0];
        let b = vec![1.0, 0.0, 0.0];
        assert!((cosine_similarity(&a, &b) - 1.0).abs() < 0.0001);

        let c = vec![0.0, 1.0, 0.0];
        assert!((cosine_similarity(&a, &c) - 0.0).abs() < 0.0001);
    }

    #[test]
    fn test_future_outcome() {
        let ticks: Vec<Tick> = (0..100)
            .map(|i| Tick {
                timestamp: i as i64 * 1000,
                ask: 1.10000 + (i as f64) * 0.0001, // Going up
                bid: 1.09990 + (i as f64) * 0.0001,
                ask_vol: 1.0,
                bid_vol: 1.0,
            })
            .collect();

        let outcome = FutureOutcome::from_ticks(&ticks, 0.0001);

        // Should be trending up
        assert!(outcome.net_change_pips > 0.0);
        assert!(outcome.max_up_pips > outcome.max_down_pips);
    }
}
