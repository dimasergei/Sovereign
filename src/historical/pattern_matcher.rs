//! Pattern Matching Engine
//!
//! Stage 2 of the Historical Intelligence System.
//! Finds similar historical setups and their outcomes.

use std::collections::HashMap;
use serde::{Deserialize, Serialize};
use crate::historical::{OHLCV, TradingSession, get_session, get_session_from_hour, pip_value};
use crate::historical::session::get_day_of_week;

/// Pattern signature dimension
pub const PATTERN_DIM: usize = 10;

/// Pattern signature extracted from OHLCV data
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PatternSignature {
    /// 24-hour price direction (-1.0 to 1.0)
    pub direction_24h: f64,
    /// Volatility (ATR / price as percentage)
    pub volatility_pct: f64,
    /// Volume profile (current vs 20-period average)
    pub volume_ratio: f64,
    /// Trend strength (ADX-like, 0-100)
    pub trend_strength: f64,
    /// Range position (0=at low, 1=at high of recent range)
    pub range_position: f64,
    /// Session (0=Asian, 1=London, 2=NY)
    pub session_encoded: f64,
    /// Day of week (0-4 for Mon-Fri)
    pub day_of_week: f64,
    /// Regime (0=TrendingUp, 1=TrendingDown, 2=Ranging, 3=Volatile)
    pub regime: f64,
    /// S/R score at current price (normalized -10 to 0)
    pub sr_score_normalized: f64,
    /// Distance to nearest S/R (in ATR units)
    pub sr_distance_atr: f64,
}

impl PatternSignature {
    /// Convert to normalized feature vector
    pub fn to_vector(&self) -> [f64; PATTERN_DIM] {
        [
            self.direction_24h.clamp(-1.0, 1.0),
            (self.volatility_pct / 5.0).clamp(0.0, 1.0),
            ((self.volume_ratio - 1.0) / 2.0).clamp(-1.0, 1.0),
            (self.trend_strength / 100.0).clamp(0.0, 1.0),
            self.range_position.clamp(0.0, 1.0),
            (self.session_encoded / 2.0).clamp(0.0, 1.0),
            (self.day_of_week / 4.0).clamp(0.0, 1.0),
            (self.regime / 3.0).clamp(0.0, 1.0),
            ((self.sr_score_normalized + 10.0) / 10.0).clamp(0.0, 1.0),
            (self.sr_distance_atr / 3.0).clamp(0.0, 1.0),
        ]
    }

    /// Create from normalized vector
    pub fn from_vector(v: &[f64; PATTERN_DIM]) -> Self {
        Self {
            direction_24h: v[0],
            volatility_pct: v[1] * 5.0,
            volume_ratio: v[2] * 2.0 + 1.0,
            trend_strength: v[3] * 100.0,
            range_position: v[4],
            session_encoded: v[5] * 2.0,
            day_of_week: v[6] * 4.0,
            regime: v[7] * 3.0,
            sr_score_normalized: v[8] * 10.0 - 10.0,
            sr_distance_atr: v[9] * 3.0,
        }
    }
}

/// Outcome of a historical pattern
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PatternOutcome {
    /// Whether the trade was profitable
    pub won: bool,
    /// Profit/loss in pips
    pub pnl_pips: f64,
    /// Duration in bars
    pub duration_bars: u32,
    /// Maximum adverse excursion (pips)
    pub mae_pips: f64,
    /// Maximum favorable excursion (pips)
    pub mfe_pips: f64,
}

/// Market context for a pattern
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarketContext {
    pub regime: String,
    pub regime_confidence: f64,
    pub regime_duration_bars: u32,
}

/// Historical pattern record
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoricalPattern {
    pub id: u64,
    pub symbol: String,
    pub timestamp: i64,
    pub signature: PatternSignature,
    pub outcome: PatternOutcome,
    pub market_context: MarketContext,
}

/// Result of pattern match query
#[derive(Debug, Clone)]
pub struct HistoricalMatch {
    pub pattern: HistoricalPattern,
    pub similarity: f64,
}

/// Aggregated statistics from pattern matches
#[derive(Debug, Clone, Default)]
pub struct PatternMatchSummary {
    pub total_matches: usize,
    pub win_count: u32,
    pub loss_count: u32,
    pub win_rate: f64,
    pub avg_pnl_pips: f64,
    pub avg_winner_pips: f64,
    pub avg_loser_pips: f64,
    pub avg_duration_bars: f64,
    pub regime_distribution: HashMap<String, u32>,
}

/// Pattern index for fast similarity search
#[derive(Debug, Serialize, Deserialize)]
pub struct PatternIndex {
    pub patterns: Vec<HistoricalPattern>,
    pub vectors: Vec<[f64; PATTERN_DIM]>,
    pub symbol_offsets: HashMap<String, (usize, usize)>,
    pub build_timestamp: i64,
}

impl PatternIndex {
    /// Create new empty index
    pub fn new() -> Self {
        Self {
            patterns: Vec::new(),
            vectors: Vec::new(),
            symbol_offsets: HashMap::new(),
            build_timestamp: chrono::Utc::now().timestamp(),
        }
    }

    /// Add patterns for a symbol
    pub fn add_patterns(&mut self, symbol: &str, patterns: Vec<HistoricalPattern>) {
        let start = self.patterns.len();

        for pattern in patterns {
            let vec = pattern.signature.to_vector();
            let normalized = normalize(&vec);
            self.vectors.push(normalized);
            self.patterns.push(pattern);
        }

        let end = self.patterns.len();
        self.symbol_offsets.insert(symbol.to_string(), (start, end));
    }

    /// Get total pattern count
    pub fn len(&self) -> usize {
        self.patterns.len()
    }

    /// Check if empty
    pub fn is_empty(&self) -> bool {
        self.patterns.is_empty()
    }
}

impl Default for PatternIndex {
    fn default() -> Self {
        Self::new()
    }
}

/// Pattern extractor from OHLCV data
pub struct PatternExtractor {
    symbol: String,
    pip_value: f64,
    min_move_pips: f64,
}

impl PatternExtractor {
    /// Create new extractor for a symbol
    pub fn new(symbol: &str) -> Self {
        Self {
            symbol: symbol.to_string(),
            pip_value: pip_value(symbol),
            min_move_pips: 20.0, // Minimum move to be "trade-worthy"
        }
    }

    /// Extract patterns from OHLCV data
    pub fn extract_patterns(
        &self,
        h1_bars: &[OHLCV],
        h4_bars: &[OHLCV],
        d1_bars: &[OHLCV],
    ) -> Vec<HistoricalPattern> {
        let mut patterns = Vec::new();

        // Use H4 as primary timeframe
        // Need at least 24 bars lookback (4 days) and 6 bars forward (1 day)
        if h4_bars.len() < 30 {
            return patterns;
        }

        for i in 24..h4_bars.len().saturating_sub(6) {
            // Check if this bar led to a trade-worthy move
            let outcome = match self.assess_outcome(&h4_bars[i..]) {
                Some(o) => o,
                None => continue,
            };

            // Build pattern signature
            let signature = self.build_signature(h1_bars, &h4_bars[..=i], d1_bars, h4_bars[i].timestamp);

            // Get market context
            let context = self.get_market_context(&h4_bars[..=i]);

            patterns.push(HistoricalPattern {
                id: patterns.len() as u64,
                symbol: self.symbol.clone(),
                timestamp: h4_bars[i].timestamp,
                signature,
                outcome,
                market_context: context,
            });
        }

        patterns
    }

    /// Assess if a bar led to a trade-worthy move
    fn assess_outcome(&self, future_bars: &[OHLCV]) -> Option<PatternOutcome> {
        if future_bars.len() < 6 {
            return None;
        }

        let entry_price = future_bars[0].close;
        let mut max_up = 0.0f64;
        let mut max_down = 0.0f64;
        let mut exit_bar = 0;

        // Look 24 bars ahead (4 days on H4)
        for (i, bar) in future_bars.iter().take(24).enumerate() {
            let up_move = (bar.high - entry_price) / self.pip_value;
            let down_move = (entry_price - bar.low) / self.pip_value;

            max_up = max_up.max(up_move);
            max_down = max_down.max(down_move);

            // Mark exit when 30 pips reached in either direction
            if exit_bar == 0 && (max_up >= 30.0 || max_down >= 30.0) {
                exit_bar = i;
            }
        }

        // Require at least min_move_pips move
        if max_up < self.min_move_pips && max_down < self.min_move_pips {
            return None;
        }

        // Determine outcome based on which direction won
        let won = max_up > max_down;
        let pnl_pips = if won { max_up } else { -max_down };

        Some(PatternOutcome {
            won,
            pnl_pips,
            duration_bars: exit_bar.max(1) as u32,
            mae_pips: if won { max_down } else { max_up },
            mfe_pips: if won { max_up } else { max_down },
        })
    }

    /// Build pattern signature from multi-timeframe data
    fn build_signature(
        &self,
        _h1_bars: &[OHLCV],
        h4_bars: &[OHLCV],
        _d1_bars: &[OHLCV],
        target_ts: i64,
    ) -> PatternSignature {
        // Get last 6 H4 bars for 24h lookback
        let lookback = 6.min(h4_bars.len());
        let recent = &h4_bars[h4_bars.len().saturating_sub(lookback)..];

        if recent.is_empty() {
            return PatternSignature {
                direction_24h: 0.0,
                volatility_pct: 0.0,
                volume_ratio: 1.0,
                trend_strength: 0.0,
                range_position: 0.5,
                session_encoded: 0.0,
                day_of_week: 0.0,
                regime: 2.0, // Ranging
                sr_score_normalized: -5.0,
                sr_distance_atr: 1.0,
            };
        }

        let current_close = recent.last().unwrap().close;
        let first_close = recent.first().unwrap().close;

        // Direction: normalized price change over 24h
        let direction_24h = (current_close - first_close) / first_close;

        // Volatility: ATR as percentage
        let atr = self.calculate_atr(recent);
        let volatility_pct = if current_close > 0.0 {
            atr / current_close * 100.0
        } else {
            0.0
        };

        // Volume ratio
        let current_volume = recent.last().unwrap().volume;
        let avg_volume: f64 = recent.iter().map(|b| b.volume).sum::<f64>() / recent.len() as f64;
        let volume_ratio = if avg_volume > 0.0 {
            current_volume / avg_volume
        } else {
            1.0
        };

        // Trend strength (simplified ADX)
        let trend_strength = self.calculate_trend_strength(recent);

        // Range position
        let high_n = recent.iter().map(|b| b.high).fold(f64::NEG_INFINITY, f64::max);
        let low_n = recent.iter().map(|b| b.low).fold(f64::INFINITY, f64::min);
        let range = high_n - low_n;
        let range_position = if range > 0.0 {
            (current_close - low_n) / range
        } else {
            0.5
        };

        // Session and day
        let session = get_session(target_ts);
        let dow = get_day_of_week(target_ts);

        // Regime detection (simplified)
        let regime = self.detect_regime(recent, direction_24h, volatility_pct);

        // S/R metrics (simplified - would integrate with V4's SRLevels)
        let sr_score_normalized = -5.0; // Default middle value
        let sr_distance_atr = 1.0;

        PatternSignature {
            direction_24h: direction_24h.clamp(-1.0, 1.0),
            volatility_pct,
            volume_ratio,
            trend_strength,
            range_position,
            session_encoded: session.encode(),
            day_of_week: dow as f64,
            regime: regime as f64,
            sr_score_normalized,
            sr_distance_atr,
        }
    }

    /// Calculate ATR from bars
    fn calculate_atr(&self, bars: &[OHLCV]) -> f64 {
        if bars.len() < 2 {
            return 0.0;
        }

        let mut tr_sum = 0.0;
        for i in 1..bars.len() {
            let high = bars[i].high;
            let low = bars[i].low;
            let prev_close = bars[i - 1].close;

            let tr = (high - low)
                .max((high - prev_close).abs())
                .max((low - prev_close).abs());
            tr_sum += tr;
        }

        tr_sum / (bars.len() - 1) as f64
    }

    /// Calculate trend strength (simplified ADX)
    fn calculate_trend_strength(&self, bars: &[OHLCV]) -> f64 {
        if bars.len() < 3 {
            return 0.0;
        }

        // Simple directional movement indicator
        let mut up_moves = 0.0;
        let mut down_moves = 0.0;

        for i in 1..bars.len() {
            let up = bars[i].high - bars[i - 1].high;
            let down = bars[i - 1].low - bars[i].low;

            if up > down && up > 0.0 {
                up_moves += up;
            }
            if down > up && down > 0.0 {
                down_moves += down;
            }
        }

        let total = up_moves + down_moves;
        if total < 0.0001 {
            return 0.0;
        }

        // DI difference as percentage
        let di_diff = (up_moves - down_moves).abs() / total;
        (di_diff * 100.0).min(100.0)
    }

    /// Detect regime (simplified)
    fn detect_regime(&self, bars: &[OHLCV], direction: f64, volatility_pct: f64) -> u8 {
        // 0=TrendingUp, 1=TrendingDown, 2=Ranging, 3=Volatile
        if volatility_pct > 3.0 {
            return 3; // Volatile
        }

        if direction.abs() < 0.005 {
            return 2; // Ranging
        }

        if direction > 0.0 {
            0 // TrendingUp
        } else {
            1 // TrendingDown
        }
    }

    /// Get market context
    fn get_market_context(&self, bars: &[OHLCV]) -> MarketContext {
        let recent = &bars[bars.len().saturating_sub(6)..];

        if recent.is_empty() {
            return MarketContext {
                regime: "Unknown".to_string(),
                regime_confidence: 0.5,
                regime_duration_bars: 0,
            };
        }

        let first_close = recent.first().unwrap().close;
        let last_close = recent.last().unwrap().close;
        let direction = (last_close - first_close) / first_close;

        let atr = self.calculate_atr(recent);
        let volatility = if last_close > 0.0 { atr / last_close * 100.0 } else { 0.0 };

        let regime = if volatility > 3.0 {
            "Volatile"
        } else if direction.abs() < 0.005 {
            "Ranging"
        } else if direction > 0.0 {
            "TrendingUp"
        } else {
            "TrendingDown"
        };

        MarketContext {
            regime: regime.to_string(),
            regime_confidence: 0.7,
            regime_duration_bars: recent.len() as u32,
        }
    }
}

/// Runtime pattern matcher
pub struct PatternMatcher {
    index: PatternIndex,
}

impl PatternMatcher {
    /// Load from binary file
    pub fn load(path: &str) -> anyhow::Result<Self> {
        let data = std::fs::read(path)?;
        let index: PatternIndex = bincode::deserialize(&data)?;
        Ok(Self { index })
    }

    /// Create from existing index
    pub fn from_index(index: PatternIndex) -> Self {
        Self { index }
    }

    /// Find similar historical setups
    pub fn find_similar_setups(
        &self,
        symbol: &str,
        current_bars: &[OHLCV],
        k: usize,
    ) -> Vec<HistoricalMatch> {
        // Build signature from current market state
        let extractor = PatternExtractor::new(symbol);
        let signature = extractor.build_signature(&[], current_bars, &[],
            current_bars.last().map(|b| b.timestamp).unwrap_or(0));

        let query_vec = signature.to_vector();
        let query_norm = normalize(&query_vec);

        // Get symbol range
        let (start, end) = match self.index.symbol_offsets.get(symbol) {
            Some(range) => *range,
            None => return vec![],
        };

        // Compute cosine similarities
        let mut similarities: Vec<(usize, f64)> = (start..end)
            .map(|i| {
                let sim = cosine_similarity(&query_norm, &self.index.vectors[i]);
                (i, sim)
            })
            .collect();

        // Sort by similarity descending
        similarities.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));

        // Return top k
        similarities
            .iter()
            .take(k)
            .map(|(idx, sim)| HistoricalMatch {
                pattern: self.index.patterns[*idx].clone(),
                similarity: *sim,
            })
            .collect()
    }

    /// Get aggregate statistics from matches
    pub fn get_match_summary(&self, matches: &[HistoricalMatch]) -> PatternMatchSummary {
        if matches.is_empty() {
            return PatternMatchSummary::default();
        }

        let mut wins = 0u32;
        let mut losses = 0u32;
        let mut total_pnl = 0.0;
        let mut winner_pnl = 0.0;
        let mut loser_pnl = 0.0;
        let mut total_duration = 0u32;
        let mut regime_counts: HashMap<String, u32> = HashMap::new();

        for m in matches {
            if m.pattern.outcome.won {
                wins += 1;
                winner_pnl += m.pattern.outcome.pnl_pips;
            } else {
                losses += 1;
                loser_pnl += m.pattern.outcome.pnl_pips.abs();
            }
            total_pnl += m.pattern.outcome.pnl_pips;
            total_duration += m.pattern.outcome.duration_bars;
            *regime_counts
                .entry(m.pattern.market_context.regime.clone())
                .or_insert(0) += 1;
        }

        let n = matches.len();
        PatternMatchSummary {
            total_matches: n,
            win_count: wins,
            loss_count: losses,
            win_rate: wins as f64 / n as f64,
            avg_pnl_pips: total_pnl / n as f64,
            avg_winner_pips: if wins > 0 {
                winner_pnl / wins as f64
            } else {
                0.0
            },
            avg_loser_pips: if losses > 0 {
                loser_pnl / losses as f64
            } else {
                0.0
            },
            avg_duration_bars: total_duration as f64 / n as f64,
            regime_distribution: regime_counts,
        }
    }

    /// Format for LLM context
    pub fn format_for_llm(&self, matches: &[HistoricalMatch]) -> String {
        if matches.is_empty() {
            return "No similar historical patterns found.\n".to_string();
        }

        let summary = self.get_match_summary(matches);

        let mut output = String::new();
        output.push_str(&format!(
            "Pattern Match Analysis ({} similar setups found):\n",
            summary.total_matches
        ));
        output.push_str(&format!(
            "  Win Rate: {:.1}% ({} wins, {} losses)\n",
            summary.win_rate * 100.0,
            summary.win_count,
            summary.loss_count
        ));
        output.push_str(&format!(
            "  Avg P&L: {:.1} pips (Winners: +{:.1}, Losers: -{:.1})\n",
            summary.avg_pnl_pips, summary.avg_winner_pips, summary.avg_loser_pips
        ));
        output.push_str(&format!(
            "  Avg Duration: {:.1} bars\n",
            summary.avg_duration_bars
        ));

        output.push_str("\nTop 3 Similar Historical Setups:\n");
        for (i, m) in matches.iter().take(3).enumerate() {
            let date = chrono::DateTime::from_timestamp_millis(m.pattern.timestamp)
                .map(|dt| dt.format("%Y-%m-%d").to_string())
                .unwrap_or_else(|| "Unknown".to_string());

            output.push_str(&format!(
                "  {}. {} (Similarity: {:.1}%): {} @ {:.1} pips in {} bars\n",
                i + 1,
                date,
                m.similarity * 100.0,
                if m.pattern.outcome.won { "WON" } else { "LOST" },
                m.pattern.outcome.pnl_pips,
                m.pattern.outcome.duration_bars
            ));
        }

        output
    }

    /// Get index reference
    pub fn index(&self) -> &PatternIndex {
        &self.index
    }
}

/// Normalize a vector to unit length
fn normalize(v: &[f64; PATTERN_DIM]) -> [f64; PATTERN_DIM] {
    let mag: f64 = v.iter().map(|x| x * x).sum::<f64>().sqrt();
    if mag < 1e-10 {
        return *v;
    }
    let mut normalized = [0.0; PATTERN_DIM];
    for i in 0..PATTERN_DIM {
        normalized[i] = v[i] / mag;
    }
    normalized
}

/// Cosine similarity between two normalized vectors
fn cosine_similarity(a: &[f64; PATTERN_DIM], b: &[f64; PATTERN_DIM]) -> f64 {
    a.iter().zip(b.iter()).map(|(x, y)| x * y).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pattern_signature_roundtrip() {
        let sig = PatternSignature {
            direction_24h: 0.5,
            volatility_pct: 2.0,
            volume_ratio: 1.5,
            trend_strength: 60.0,
            range_position: 0.7,
            session_encoded: 1.0,
            day_of_week: 2.0,
            regime: 0.0,
            sr_score_normalized: -3.0,
            sr_distance_atr: 1.5,
        };

        let vec = sig.to_vector();
        assert_eq!(vec.len(), PATTERN_DIM);

        // All values should be roughly in [0, 1] range
        for v in &vec {
            assert!(*v >= -1.0 && *v <= 1.0, "Value {} out of range", v);
        }
    }

    #[test]
    fn test_normalize() {
        let v = [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        let n = normalize(&v);
        assert!((n[0] - 1.0).abs() < 0.0001);

        let v2 = [1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        let n2 = normalize(&v2);
        let expected = 1.0 / 2.0f64.sqrt();
        assert!((n2[0] - expected).abs() < 0.0001);
        assert!((n2[1] - expected).abs() < 0.0001);
    }

    #[test]
    fn test_cosine_similarity() {
        let a = [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        let b = [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        assert!((cosine_similarity(&a, &b) - 1.0).abs() < 0.0001);

        let c = [0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        assert!((cosine_similarity(&a, &c) - 0.0).abs() < 0.0001);
    }

    #[test]
    fn test_pattern_match_summary() {
        let matches = vec![
            HistoricalMatch {
                pattern: HistoricalPattern {
                    id: 0,
                    symbol: "EURUSD".to_string(),
                    timestamp: 0,
                    signature: PatternSignature {
                        direction_24h: 0.0,
                        volatility_pct: 0.0,
                        volume_ratio: 1.0,
                        trend_strength: 0.0,
                        range_position: 0.5,
                        session_encoded: 0.0,
                        day_of_week: 0.0,
                        regime: 0.0,
                        sr_score_normalized: 0.0,
                        sr_distance_atr: 0.0,
                    },
                    outcome: PatternOutcome {
                        won: true,
                        pnl_pips: 50.0,
                        duration_bars: 5,
                        mae_pips: 10.0,
                        mfe_pips: 50.0,
                    },
                    market_context: MarketContext {
                        regime: "TrendingUp".to_string(),
                        regime_confidence: 0.8,
                        regime_duration_bars: 10,
                    },
                },
                similarity: 0.95,
            },
            HistoricalMatch {
                pattern: HistoricalPattern {
                    id: 1,
                    symbol: "EURUSD".to_string(),
                    timestamp: 0,
                    signature: PatternSignature {
                        direction_24h: 0.0,
                        volatility_pct: 0.0,
                        volume_ratio: 1.0,
                        trend_strength: 0.0,
                        range_position: 0.5,
                        session_encoded: 0.0,
                        day_of_week: 0.0,
                        regime: 0.0,
                        sr_score_normalized: 0.0,
                        sr_distance_atr: 0.0,
                    },
                    outcome: PatternOutcome {
                        won: false,
                        pnl_pips: -30.0,
                        duration_bars: 3,
                        mae_pips: 30.0,
                        mfe_pips: 5.0,
                    },
                    market_context: MarketContext {
                        regime: "Ranging".to_string(),
                        regime_confidence: 0.6,
                        regime_duration_bars: 5,
                    },
                },
                similarity: 0.85,
            },
        ];

        let matcher = PatternMatcher::from_index(PatternIndex::new());
        let summary = matcher.get_match_summary(&matches);

        assert_eq!(summary.total_matches, 2);
        assert_eq!(summary.win_count, 1);
        assert_eq!(summary.loss_count, 1);
        assert!((summary.win_rate - 0.5).abs() < 0.01);
    }
}
