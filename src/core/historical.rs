//! Historical Intelligence Integration
//!
//! Combines all three stages of the Historical Intelligence System:
//! 1. S/R Statistics Database
//! 2. Pattern Matching Engine
//! 3. Time Series Embeddings
//!
//! Provides a unified interface for runtime queries and LLM context generation.

use anyhow::Result;
use crate::historical::{
    HistoricalStats, PatternMatcher, EmbeddingEngine,
    OHLCV, Tick, HistoricalMatch, SimilarState, PatternMatchSummary,
};

/// Unified historical intelligence system
pub struct HistoricalIntelligence {
    sr_stats: HistoricalStats,
    pattern_matcher: PatternMatcher,
    embedding_engine: EmbeddingEngine,
}

impl HistoricalIntelligence {
    /// Load all historical indices from a data directory
    pub fn load(data_dir: &str) -> Result<Self> {
        let sr_stats = HistoricalStats::load(&format!("{}/sovereign_historical_stats.json", data_dir))?;
        let pattern_matcher = PatternMatcher::load(&format!("{}/sovereign_patterns.bin", data_dir))?;
        let embedding_engine = EmbeddingEngine::load(
            &format!("{}/sovereign_encoder.bin", data_dir),
            &format!("{}/sovereign_embeddings.bin", data_dir),
        )?;

        Ok(Self {
            sr_stats,
            pattern_matcher,
            embedding_engine,
        })
    }

    /// Create from existing components
    pub fn from_parts(
        sr_stats: HistoricalStats,
        pattern_matcher: PatternMatcher,
        embedding_engine: EmbeddingEngine,
    ) -> Self {
        Self {
            sr_stats,
            pattern_matcher,
            embedding_engine,
        }
    }

    /// Get comprehensive historical context for LLM
    pub fn get_context(
        &self,
        symbol: &str,
        current_price: f64,
        recent_bars: &[OHLCV],
        recent_ticks: &[Tick],
    ) -> HistoricalContext {
        // Stage 1: S/R statistics
        let sr_context = self.sr_stats.format_for_llm(symbol, current_price);

        // Stage 2: Pattern matching
        let pattern_matches = self.pattern_matcher.find_similar_setups(symbol, recent_bars, 10);
        let pattern_context = self.pattern_matcher.format_for_llm(&pattern_matches);
        let pattern_summary = self.pattern_matcher.get_match_summary(&pattern_matches);

        // Stage 3: Tick embeddings
        let similar_states = self.embedding_engine.get_similar_states(symbol, recent_ticks, 10);
        let embedding_context = self.embedding_engine.format_for_llm(&similar_states);

        // Compute aggregate signal
        let aggregate_signal = self.compute_aggregate_signal(&pattern_summary, &similar_states);

        HistoricalContext {
            sr_context,
            pattern_context,
            embedding_context,
            aggregate_signal,
            pattern_matches,
            similar_states,
        }
    }

    /// Compute aggregate signal from all sources
    fn compute_aggregate_signal(
        &self,
        pattern_summary: &PatternMatchSummary,
        similar_states: &[SimilarState],
    ) -> AggregateSignal {
        // Weight pattern matching higher (more interpretable)
        let pattern_weight = 0.6;
        let embedding_weight = 0.4;

        // Pattern signal
        let pattern_bullish = pattern_summary.win_rate;
        let pattern_confidence = (pattern_summary.total_matches.min(10) as f64 / 10.0);

        // Embedding signal
        let embedding_bullish = if similar_states.is_empty() {
            0.5
        } else {
            similar_states
                .iter()
                .filter(|s| s.embedding.future_outcome.net_change_pips > 0.0)
                .count() as f64
                / similar_states.len() as f64
        };
        let embedding_confidence = (similar_states.len().min(10) as f64 / 10.0);

        // Weighted average
        let total_weight =
            pattern_weight * pattern_confidence + embedding_weight * embedding_confidence;
        let weighted_bullish = if total_weight > 0.0 {
            (pattern_weight * pattern_confidence * pattern_bullish
                + embedding_weight * embedding_confidence * embedding_bullish)
                / total_weight
        } else {
            0.5
        };

        AggregateSignal {
            bullish_probability: weighted_bullish,
            confidence: (pattern_confidence + embedding_confidence) / 2.0,
            pattern_matches: pattern_summary.total_matches,
            similar_states: similar_states.len(),
        }
    }

    /// Get S/R statistics only
    pub fn get_sr_context(&self, symbol: &str, price: f64) -> String {
        self.sr_stats.format_for_llm(symbol, price)
    }

    /// Get pattern matches only
    pub fn get_pattern_matches(&self, symbol: &str, bars: &[OHLCV], k: usize) -> Vec<HistoricalMatch> {
        self.pattern_matcher.find_similar_setups(symbol, bars, k)
    }

    /// Get similar tick states only
    pub fn get_similar_states(&self, symbol: &str, ticks: &[Tick], k: usize) -> Vec<SimilarState> {
        self.embedding_engine.get_similar_states(symbol, ticks, k)
    }

    /// Format complete context for LLM prompt
    pub fn format_for_llm(&self, context: &HistoricalContext) -> String {
        let mut output = String::new();

        output.push_str("=== HISTORICAL INTELLIGENCE ===\n\n");

        output.push_str(&context.sr_context);
        output.push_str("\n");

        output.push_str(&context.pattern_context);
        output.push_str("\n");

        output.push_str(&context.embedding_context);
        output.push_str("\n");

        output.push_str(&format!(
            "AGGREGATE SIGNAL:\n  Bullish probability: {:.1}%\n  Confidence: {:.1}%\n  Based on {} pattern matches and {} similar tick states\n",
            context.aggregate_signal.bullish_probability * 100.0,
            context.aggregate_signal.confidence * 100.0,
            context.aggregate_signal.pattern_matches,
            context.aggregate_signal.similar_states,
        ));

        output
    }

    /// Get references to internal components
    pub fn sr_stats(&self) -> &HistoricalStats {
        &self.sr_stats
    }

    pub fn pattern_matcher(&self) -> &PatternMatcher {
        &self.pattern_matcher
    }

    pub fn embedding_engine(&self) -> &EmbeddingEngine {
        &self.embedding_engine
    }
}

/// Historical context combining all three stages
#[derive(Debug, Clone)]
pub struct HistoricalContext {
    /// Formatted S/R statistics
    pub sr_context: String,
    /// Formatted pattern match analysis
    pub pattern_context: String,
    /// Formatted embedding analysis
    pub embedding_context: String,
    /// Aggregate signal from all sources
    pub aggregate_signal: AggregateSignal,
    /// Raw pattern matches
    pub pattern_matches: Vec<HistoricalMatch>,
    /// Raw similar states
    pub similar_states: Vec<SimilarState>,
}

impl HistoricalContext {
    /// Create empty context (when no historical data available)
    pub fn empty() -> Self {
        Self {
            sr_context: "No S/R data available.\n".to_string(),
            pattern_context: "No pattern data available.\n".to_string(),
            embedding_context: "No embedding data available.\n".to_string(),
            aggregate_signal: AggregateSignal::neutral(),
            pattern_matches: vec![],
            similar_states: vec![],
        }
    }
}

/// Aggregate signal from historical intelligence
#[derive(Debug, Clone)]
pub struct AggregateSignal {
    /// Probability of bullish outcome (0.0-1.0)
    pub bullish_probability: f64,
    /// Confidence in the signal (0.0-1.0)
    pub confidence: f64,
    /// Number of pattern matches contributing
    pub pattern_matches: usize,
    /// Number of similar tick states contributing
    pub similar_states: usize,
}

impl AggregateSignal {
    /// Create neutral signal (no bias)
    pub fn neutral() -> Self {
        Self {
            bullish_probability: 0.5,
            confidence: 0.0,
            pattern_matches: 0,
            similar_states: 0,
        }
    }

    /// Check if signal is bullish (>55% probability with >25% confidence)
    pub fn is_bullish(&self) -> bool {
        self.bullish_probability > 0.55 && self.confidence > 0.25
    }

    /// Check if signal is bearish (<45% probability with >25% confidence)
    pub fn is_bearish(&self) -> bool {
        self.bullish_probability < 0.45 && self.confidence > 0.25
    }

    /// Check if signal is neutral (inconclusive)
    pub fn is_neutral(&self) -> bool {
        !self.is_bullish() && !self.is_bearish()
    }

    /// Get directional bias as a string
    pub fn direction(&self) -> &'static str {
        if self.is_bullish() {
            "BULLISH"
        } else if self.is_bearish() {
            "BEARISH"
        } else {
            "NEUTRAL"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_aggregate_signal_neutral() {
        let signal = AggregateSignal::neutral();
        assert!(signal.is_neutral());
        assert!(!signal.is_bullish());
        assert!(!signal.is_bearish());
    }

    #[test]
    fn test_aggregate_signal_bullish() {
        let signal = AggregateSignal {
            bullish_probability: 0.75,
            confidence: 0.50,
            pattern_matches: 10,
            similar_states: 10,
        };
        assert!(signal.is_bullish());
        assert!(!signal.is_bearish());
        assert!(!signal.is_neutral());
        assert_eq!(signal.direction(), "BULLISH");
    }

    #[test]
    fn test_aggregate_signal_bearish() {
        let signal = AggregateSignal {
            bullish_probability: 0.25,
            confidence: 0.50,
            pattern_matches: 10,
            similar_states: 10,
        };
        assert!(signal.is_bearish());
        assert!(!signal.is_bullish());
        assert!(!signal.is_neutral());
        assert_eq!(signal.direction(), "BEARISH");
    }

    #[test]
    fn test_empty_context() {
        let ctx = HistoricalContext::empty();
        assert!(ctx.aggregate_signal.is_neutral());
        assert!(ctx.pattern_matches.is_empty());
        assert!(ctx.similar_states.is_empty());
    }
}
