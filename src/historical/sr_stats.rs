//! S/R Statistics Database
//!
//! Stage 1 of the Historical Intelligence System.
//! Tracks historical bounce/breakdown rates for S/R levels.

use std::collections::HashMap;
use serde::{Deserialize, Serialize};
use crate::historical::{Tick, TradingSession, get_session, pip_value};

/// Statistics for a single S/R price level
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SRStatistics {
    /// Price level (discretized by granularity)
    pub price_level: f64,
    /// Granularity used for this level
    pub granularity: f64,

    // Core statistics
    pub total_touches: u32,
    pub bounce_count: u32,
    pub breakdown_count: u32,

    // Derived metrics
    pub bounce_rate: f64,
    pub breakdown_rate: f64,

    // Move analysis (in pips)
    pub avg_bounce_move: f64,
    pub avg_breakdown_move: f64,
    pub max_bounce_move: f64,
    pub max_breakdown_move: f64,

    // Session breakdown
    pub asian_bounces: u32,
    pub asian_breakdowns: u32,
    pub london_bounces: u32,
    pub london_breakdowns: u32,
    pub ny_bounces: u32,
    pub ny_breakdowns: u32,

    // Recency-weighted stats
    pub weighted_bounce_rate: f64,

    // Confidence score (based on sample size)
    pub confidence: f64,

    // Timestamps
    pub first_touch: i64,
    pub last_touch: i64,
}

impl SRStatistics {
    /// Create new empty statistics for a price level
    pub fn new(price_level: f64, granularity: f64) -> Self {
        Self {
            price_level,
            granularity,
            total_touches: 0,
            bounce_count: 0,
            breakdown_count: 0,
            bounce_rate: 0.0,
            breakdown_rate: 0.0,
            avg_bounce_move: 0.0,
            avg_breakdown_move: 0.0,
            max_bounce_move: 0.0,
            max_breakdown_move: 0.0,
            asian_bounces: 0,
            asian_breakdowns: 0,
            london_bounces: 0,
            london_breakdowns: 0,
            ny_bounces: 0,
            ny_breakdowns: 0,
            weighted_bounce_rate: 0.5,
            confidence: 0.0,
            first_touch: 0,
            last_touch: 0,
        }
    }

    /// Calculate derived statistics from touches
    pub fn finalize(&mut self, touches: &[TouchEvent]) {
        if touches.is_empty() {
            return;
        }

        self.total_touches = touches.len() as u32;

        // Count bounces and breakdowns
        let bounces: Vec<_> = touches.iter().filter(|t| t.was_bounce).collect();
        let breakdowns: Vec<_> = touches.iter().filter(|t| !t.was_bounce).collect();

        self.bounce_count = bounces.len() as u32;
        self.breakdown_count = breakdowns.len() as u32;

        // Rates
        let total = self.total_touches as f64;
        self.bounce_rate = self.bounce_count as f64 / total;
        self.breakdown_rate = self.breakdown_count as f64 / total;

        // Average moves
        if !bounces.is_empty() {
            let sum: f64 = bounces.iter().map(|t| t.move_after_pips).sum();
            self.avg_bounce_move = sum / bounces.len() as f64;
            self.max_bounce_move = bounces
                .iter()
                .map(|t| t.move_after_pips)
                .fold(0.0, f64::max);
        }

        if !breakdowns.is_empty() {
            let sum: f64 = breakdowns.iter().map(|t| t.move_after_pips.abs()).sum();
            self.avg_breakdown_move = sum / breakdowns.len() as f64;
            self.max_breakdown_move = breakdowns
                .iter()
                .map(|t| t.move_after_pips.abs())
                .fold(0.0, f64::max);
        }

        // Session statistics
        for touch in touches {
            match touch.session {
                TradingSession::Asian => {
                    if touch.was_bounce {
                        self.asian_bounces += 1;
                    } else {
                        self.asian_breakdowns += 1;
                    }
                }
                TradingSession::London | TradingSession::Overlap => {
                    if touch.was_bounce {
                        self.london_bounces += 1;
                    } else {
                        self.london_breakdowns += 1;
                    }
                }
                TradingSession::NewYork => {
                    if touch.was_bounce {
                        self.ny_bounces += 1;
                    } else {
                        self.ny_breakdowns += 1;
                    }
                }
            }
        }

        // Recency-weighted bounce rate (last 20 touches get 2x weight)
        self.calculate_weighted_rate(touches);

        // Confidence based on sample size (sigmoid curve)
        self.confidence = 1.0 - (-0.1 * self.total_touches as f64).exp();

        // Timestamps
        if let Some(first) = touches.first() {
            self.first_touch = first.timestamp;
        }
        if let Some(last) = touches.last() {
            self.last_touch = last.timestamp;
        }
    }

    /// Calculate recency-weighted bounce rate
    fn calculate_weighted_rate(&mut self, touches: &[TouchEvent]) {
        if touches.is_empty() {
            self.weighted_bounce_rate = 0.5;
            return;
        }

        let n = touches.len();
        let mut weighted_bounces = 0.0;
        let mut total_weight = 0.0;

        // Sort by timestamp (should already be sorted, but ensure)
        let mut sorted: Vec<_> = touches.to_vec();
        sorted.sort_by_key(|t| t.timestamp);

        for (i, touch) in sorted.iter().enumerate() {
            // Last 20 get weight 2.0, rest get weight 1.0
            let weight = if i >= n.saturating_sub(20) { 2.0 } else { 1.0 };
            total_weight += weight;
            if touch.was_bounce {
                weighted_bounces += weight;
            }
        }

        self.weighted_bounce_rate = weighted_bounces / total_weight;
    }

    /// Format statistics for display
    pub fn format(&self) -> String {
        format!(
            "{:.5}: {} touches, {:.1}% bounce (weighted: {:.1}%), avg bounce +{:.1} pips, avg breakdown -{:.1} pips",
            self.price_level,
            self.total_touches,
            self.bounce_rate * 100.0,
            self.weighted_bounce_rate * 100.0,
            self.avg_bounce_move,
            self.avg_breakdown_move
        )
    }
}

/// Touch event during S/R analysis
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TouchEvent {
    pub timestamp: i64,
    pub price: f64,
    pub was_bounce: bool,
    pub move_after_pips: f64,
    pub session: TradingSession,
}

/// Pending touch waiting for outcome resolution
#[derive(Debug, Clone)]
struct PendingTouch {
    level_idx: i64,
    touch_idx: usize,
    is_support: bool,
    timestamp: i64,
    touch_price: f64,
    session: TradingSession,
}

/// S/R statistics database per symbol
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SymbolSRDatabase {
    pub symbol: String,
    pub granularity: f64,
    pub levels: HashMap<i64, SRStatistics>,
    pub total_ticks_processed: u64,
    pub date_range: (String, String),
}

impl SymbolSRDatabase {
    /// Create new empty database for a symbol
    pub fn new(symbol: &str, granularity: f64) -> Self {
        Self {
            symbol: symbol.to_string(),
            granularity,
            levels: HashMap::new(),
            total_ticks_processed: 0,
            date_range: (String::new(), String::new()),
        }
    }
}

/// Complete historical S/R database
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoricalSRDatabase {
    pub symbols: HashMap<String, SymbolSRDatabase>,
    pub build_timestamp: i64,
    pub version: String,
}

impl HistoricalSRDatabase {
    /// Create new empty database
    pub fn new() -> Self {
        Self {
            symbols: HashMap::new(),
            build_timestamp: chrono::Utc::now().timestamp(),
            version: "1.0.0".to_string(),
        }
    }

    /// Add a symbol database
    pub fn add_symbol(&mut self, db: SymbolSRDatabase) {
        self.symbols.insert(db.symbol.clone(), db);
    }

    /// Get total levels across all symbols
    pub fn total_levels(&self) -> usize {
        self.symbols.values().map(|db| db.levels.len()).sum()
    }
}

impl Default for HistoricalSRDatabase {
    fn default() -> Self {
        Self::new()
    }
}

/// Builder for S/R statistics from tick data
pub struct SRStatsBuilder {
    symbol: String,
    granularity: f64,
    pip_value: f64,

    // S/R tracking (mirrors core/sr.rs logic)
    scores: HashMap<i64, i32>,
    last_price: Option<f64>,

    // Touch tracking
    touches: HashMap<i64, Vec<TouchEvent>>,
    pending_touches: Vec<PendingTouch>,

    // Statistics
    ticks_processed: u64,
    first_timestamp: i64,
    last_timestamp: i64,
}

impl SRStatsBuilder {
    /// Create new builder for a symbol
    pub fn new(symbol: &str, granularity: f64) -> Self {
        Self {
            symbol: symbol.to_string(),
            granularity,
            pip_value: pip_value(symbol),
            scores: HashMap::new(),
            last_price: None,
            touches: HashMap::new(),
            pending_touches: Vec::new(),
            ticks_processed: 0,
            first_timestamp: 0,
            last_timestamp: 0,
        }
    }

    /// Convert price to range index
    fn price_to_index(&self, price: f64) -> i64 {
        (price / self.granularity).round() as i64
    }

    /// Convert range index to price
    fn index_to_price(&self, index: i64) -> f64 {
        index as f64 * self.granularity
    }

    /// Process a batch of ticks
    pub fn process_ticks(&mut self, ticks: &[Tick]) {
        for tick in ticks {
            self.process_tick(tick);
        }
    }

    /// Process a single tick
    pub fn process_tick(&mut self, tick: &Tick) {
        let price = tick.mid_price();
        let timestamp = tick.timestamp;

        // Track date range
        if self.first_timestamp == 0 {
            self.first_timestamp = timestamp;
        }
        self.last_timestamp = timestamp;
        self.ticks_processed += 1;

        // Update S/R scores (lossless counting)
        if let Some(last) = self.last_price {
            let last_idx = self.price_to_index(last);
            let curr_idx = self.price_to_index(price);

            if curr_idx != last_idx {
                let (start, end) = if curr_idx > last_idx {
                    (last_idx, curr_idx)
                } else {
                    (curr_idx, last_idx)
                };

                for idx in start..=end {
                    *self.scores.entry(idx).or_insert(0) -= 1;
                }
            }
        }

        // Detect touches at S/R levels
        self.detect_touches(tick);

        // Resolve pending touches
        self.resolve_pending_touches(tick);

        self.last_price = Some(price);
    }

    /// Detect touches at S/R levels
    fn detect_touches(&mut self, tick: &Tick) {
        let price = tick.mid_price();
        let curr_idx = self.price_to_index(price);

        // Look for strong S/R levels (score >= -5, never crossed more than 5 times)
        // Check levels within 2 granularity units
        for offset in -2i64..=2 {
            let level_idx = curr_idx + offset;
            let score = *self.scores.get(&level_idx).unwrap_or(&0);

            // Only track meaningful S/R levels
            if score > -10 {
                let level_price = self.index_to_price(level_idx);

                // Check if this is a touch (within half granularity)
                if self.is_touch(price, level_price) {
                    // Check if we already have a pending touch at this level
                    let already_pending = self.pending_touches.iter()
                        .any(|p| p.level_idx == level_idx);

                    if !already_pending {
                        // Determine if support or resistance
                        let is_support = if let Some(last) = self.last_price {
                            price < last // Approaching from above = support
                        } else {
                            true
                        };

                        self.pending_touches.push(PendingTouch {
                            level_idx,
                            touch_idx: self.ticks_processed as usize,
                            is_support,
                            timestamp: tick.timestamp,
                            touch_price: price,
                            session: get_session(tick.timestamp),
                        });
                    }
                }
            }
        }
    }

    /// Check if price is touching a level
    fn is_touch(&self, price: f64, level: f64) -> bool {
        (price - level).abs() <= self.granularity * 0.5
    }

    /// Resolve pending touches by checking outcomes
    fn resolve_pending_touches(&mut self, tick: &Tick) {
        let price = tick.mid_price();
        let check_pips = 20.0; // 20 pip move threshold

        let pip = self.pip_value;

        self.pending_touches.retain(|touch| {
            let ticks_since = self.ticks_processed as usize - touch.touch_idx;

            // Need at least 100 ticks to assess
            if ticks_since < 100 {
                return true;
            }

            let move_pips = (price - touch.touch_price) / pip;

            // For support: bounce = price went up, breakdown = price went down
            // For resistance: bounce = price went down, breakdown = price went up
            let (favorable_move, adverse_move) = if touch.is_support {
                (move_pips, -move_pips) // Support: up is good, down is bad
            } else {
                (-move_pips, move_pips) // Resistance: down is good, up is bad
            };

            // Check if resolved
            let bounced = favorable_move >= check_pips && adverse_move < check_pips;
            let broke = adverse_move >= check_pips;

            if bounced || broke {
                let event = TouchEvent {
                    timestamp: touch.timestamp,
                    price: touch.touch_price,
                    was_bounce: bounced,
                    move_after_pips: if bounced { favorable_move } else { -adverse_move },
                    session: touch.session,
                };

                self.touches
                    .entry(touch.level_idx)
                    .or_insert_with(Vec::new)
                    .push(event);

                false // Remove from pending
            } else if ticks_since > 1000 {
                // Timeout - treat as inconclusive, don't record
                false
            } else {
                true // Keep pending
            }
        });
    }

    /// Build final database
    pub fn build(self) -> SymbolSRDatabase {
        let mut db = SymbolSRDatabase::new(&self.symbol, self.granularity);
        db.total_ticks_processed = self.ticks_processed;

        // Convert timestamps to date strings
        if self.first_timestamp > 0 {
            let first = chrono::DateTime::from_timestamp_millis(self.first_timestamp)
                .map(|dt| dt.format("%Y-%m-%d").to_string())
                .unwrap_or_default();
            let last = chrono::DateTime::from_timestamp_millis(self.last_timestamp)
                .map(|dt| dt.format("%Y-%m-%d").to_string())
                .unwrap_or_default();
            db.date_range = (first, last);
        }

        // Build statistics for each level
        let granularity = self.granularity;
        for (level_idx, touches) in self.touches {
            let price_level = level_idx as f64 * granularity;
            let mut stats = SRStatistics::new(price_level, granularity);
            stats.finalize(&touches);

            // Only include levels with meaningful data
            if stats.total_touches >= 3 && stats.confidence >= 0.25 {
                db.levels.insert(level_idx, stats);
            }
        }

        db
    }

    /// Get progress info
    pub fn progress(&self) -> (u64, usize) {
        (self.ticks_processed, self.touches.len())
    }
}

/// Runtime query interface for S/R statistics
pub struct HistoricalStats {
    db: HistoricalSRDatabase,
}

impl HistoricalStats {
    /// Load from JSON file
    pub fn load(path: &str) -> anyhow::Result<Self> {
        let json = std::fs::read_to_string(path)?;
        let db: HistoricalSRDatabase = serde_json::from_str(&json)?;
        Ok(Self { db })
    }

    /// Create from existing database
    pub fn from_db(db: HistoricalSRDatabase) -> Self {
        Self { db }
    }

    /// Get statistics for an S/R level
    pub fn get_sr_stats(&self, symbol: &str, price: f64) -> Option<&SRStatistics> {
        let symbol_db = self.db.symbols.get(symbol)?;
        let price_idx = (price / symbol_db.granularity).round() as i64;
        symbol_db.levels.get(&price_idx)
    }

    /// Get nearby S/R levels with statistics
    pub fn get_nearby_levels(
        &self,
        symbol: &str,
        price: f64,
        range_pips: f64,
    ) -> Vec<&SRStatistics> {
        let symbol_db = match self.db.symbols.get(symbol) {
            Some(db) => db,
            None => return vec![],
        };

        let pip = pip_value(symbol);
        let range = range_pips * pip;

        let mut levels: Vec<_> = symbol_db
            .levels
            .values()
            .filter(|stats| (stats.price_level - price).abs() <= range)
            .filter(|stats| stats.confidence >= 0.5)
            .collect();

        // Sort by distance from current price
        levels.sort_by(|a, b| {
            let da = (a.price_level - price).abs();
            let db = (b.price_level - price).abs();
            da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
        });

        levels
    }

    /// Format for LLM context
    pub fn format_for_llm(&self, symbol: &str, price: f64) -> String {
        let nearby = self.get_nearby_levels(symbol, price, 50.0);

        if nearby.is_empty() {
            return format!("No historical S/R data available for {} near {:.5}\n", symbol, price);
        }

        let mut output = String::new();
        output.push_str("Historical S/R Analysis:\n");

        for stats in nearby.iter().take(5) {
            output.push_str(&format!(
                "  {:.5}: {} touches, {:.1}% bounce rate (weighted: {:.1}%)\n",
                stats.price_level,
                stats.total_touches,
                stats.bounce_rate * 100.0,
                stats.weighted_bounce_rate * 100.0,
            ));
            output.push_str(&format!(
                "    Avg bounce: +{:.1} pips, Avg breakdown: -{:.1} pips\n",
                stats.avg_bounce_move, stats.avg_breakdown_move,
            ));

            // Session statistics
            let london_total = stats.london_bounces + stats.london_breakdowns;
            let ny_total = stats.ny_bounces + stats.ny_breakdowns;

            if london_total > 0 || ny_total > 0 {
                let london_bounce_pct = if london_total > 0 {
                    stats.london_bounces as f64 / london_total as f64 * 100.0
                } else {
                    50.0
                };
                let ny_bounce_pct = if ny_total > 0 {
                    stats.ny_bounces as f64 / ny_total as f64 * 100.0
                } else {
                    50.0
                };

                output.push_str(&format!(
                    "    Session: London {:.0}% bounce | NY {:.0}% bounce\n",
                    london_bounce_pct, ny_bounce_pct,
                ));
            }
        }

        output
    }

    /// Get database reference
    pub fn database(&self) -> &HistoricalSRDatabase {
        &self.db
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sr_statistics_finalize() {
        let mut stats = SRStatistics::new(1.10000, 0.0010);

        let touches = vec![
            TouchEvent {
                timestamp: 1000,
                price: 1.10000,
                was_bounce: true,
                move_after_pips: 25.0,
                session: TradingSession::London,
            },
            TouchEvent {
                timestamp: 2000,
                price: 1.10000,
                was_bounce: true,
                move_after_pips: 30.0,
                session: TradingSession::NewYork,
            },
            TouchEvent {
                timestamp: 3000,
                price: 1.10000,
                was_bounce: false,
                move_after_pips: -20.0,
                session: TradingSession::Asian,
            },
        ];

        stats.finalize(&touches);

        assert_eq!(stats.total_touches, 3);
        assert_eq!(stats.bounce_count, 2);
        assert_eq!(stats.breakdown_count, 1);
        assert!((stats.bounce_rate - 0.6667).abs() < 0.01);
        assert!((stats.avg_bounce_move - 27.5).abs() < 0.1);
    }

    #[test]
    fn test_weighted_bounce_rate() {
        let mut stats = SRStatistics::new(1.10000, 0.0010);

        // Create 25 touches: first 5 are breakdowns, last 20 are bounces
        let mut touches = Vec::new();
        for i in 0..5 {
            touches.push(TouchEvent {
                timestamp: i as i64 * 1000,
                price: 1.10000,
                was_bounce: false,
                move_after_pips: -20.0,
                session: TradingSession::London,
            });
        }
        for i in 5..25 {
            touches.push(TouchEvent {
                timestamp: i as i64 * 1000,
                price: 1.10000,
                was_bounce: true,
                move_after_pips: 25.0,
                session: TradingSession::London,
            });
        }

        stats.finalize(&touches);

        // Regular bounce rate: 20/25 = 80%
        assert!((stats.bounce_rate - 0.80).abs() < 0.01);

        // Weighted rate should be higher because recent 20 are all bounces
        // Weight: 5 breakdowns * 1.0 + 20 bounces * 2.0 = 45 total weight
        // Weighted bounces: 20 * 2.0 = 40
        // Weighted rate: 40/45 = 88.9%
        assert!(stats.weighted_bounce_rate > stats.bounce_rate);
    }

    #[test]
    fn test_builder_basic() {
        let mut builder = SRStatsBuilder::new("EURUSD", 0.0010);

        // Process some ticks
        let ticks = vec![
            Tick { timestamp: 1000, ask: 1.10010, bid: 1.10000, ask_vol: 1.0, bid_vol: 1.0 },
            Tick { timestamp: 2000, ask: 1.10110, bid: 1.10100, ask_vol: 1.0, bid_vol: 1.0 },
            Tick { timestamp: 3000, ask: 1.10010, bid: 1.10000, ask_vol: 1.0, bid_vol: 1.0 },
        ];

        builder.process_ticks(&ticks);

        let (processed, levels) = builder.progress();
        assert_eq!(processed, 3);
    }
}
