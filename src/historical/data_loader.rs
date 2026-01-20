//! Data Loading Utilities
//!
//! Streaming CSV parsers for Dukascopy tick and OHLCV data.
//! Designed for memory-efficient processing of 320M+ ticks.

use std::fs::File;
use std::io::{BufReader, BufRead};
use std::path::Path;
use anyhow::{Result, Context};
use serde::{Deserialize, Serialize};
use chrono::NaiveDateTime;

/// Raw tick data from Dukascopy CSV
/// Format: time,ask,bid,ask_vol,bid_vol
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tick {
    /// Timestamp in milliseconds since epoch
    pub timestamp: i64,
    /// Ask price
    pub ask: f64,
    /// Bid price
    pub bid: f64,
    /// Ask volume
    pub ask_vol: f64,
    /// Bid volume
    pub bid_vol: f64,
}

impl Tick {
    /// Get mid price (average of bid and ask)
    pub fn mid_price(&self) -> f64 {
        (self.ask + self.bid) / 2.0
    }

    /// Get spread in price units
    pub fn spread(&self) -> f64 {
        self.ask - self.bid
    }

    /// Get total volume
    pub fn volume(&self) -> f64 {
        self.ask_vol + self.bid_vol
    }

    /// Parse from CSV line (Dukascopy format)
    /// Format: "2015-01-02 04:00:00.455,1.20578,1.20574,1.0,1.25"
    pub fn from_csv_line(line: &str) -> Option<Self> {
        let parts: Vec<&str> = line.split(',').collect();
        if parts.len() < 5 {
            return None;
        }

        // Parse timestamp: "2015-01-02 04:00:00.455"
        let timestamp = parse_dukascopy_timestamp(parts[0])?;

        Some(Tick {
            timestamp,
            ask: parts[1].parse().ok()?,
            bid: parts[2].parse().ok()?,
            ask_vol: parts[3].parse().ok()?,
            bid_vol: parts[4].parse().ok()?,
        })
    }
}

/// OHLCV candle data
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OHLCV {
    /// Timestamp in milliseconds since epoch
    pub timestamp: i64,
    /// Open price
    pub open: f64,
    /// High price
    pub high: f64,
    /// Low price
    pub low: f64,
    /// Close price
    pub close: f64,
    /// Volume
    pub volume: f64,
}

impl OHLCV {
    /// Parse from CSV line (Dukascopy OHLCV format)
    /// Format: "2015-01-02 04:00:00,1.2057600000000002,1.2057600000000002,1.205525,1.2056,145.83"
    pub fn from_csv_line(line: &str) -> Option<Self> {
        let parts: Vec<&str> = line.split(',').collect();
        if parts.len() < 6 {
            return None;
        }

        // Parse timestamp (no milliseconds for OHLCV)
        let timestamp = parse_dukascopy_timestamp(parts[0])?;

        Some(OHLCV {
            timestamp,
            open: parts[1].parse().ok()?,
            high: parts[2].parse().ok()?,
            low: parts[3].parse().ok()?,
            close: parts[4].parse().ok()?,
            volume: parts[5].parse().ok()?,
        })
    }

    /// Get candle range (high - low)
    pub fn range(&self) -> f64 {
        self.high - self.low
    }

    /// Check if bullish (close > open)
    pub fn is_bullish(&self) -> bool {
        self.close > self.open
    }

    /// Get candle body size
    pub fn body(&self) -> f64 {
        (self.close - self.open).abs()
    }
}

/// Parse Dukascopy timestamp format to Unix milliseconds
/// Handles both "2015-01-02 04:00:00.455" and "2015-01-02 04:00:00"
fn parse_dukascopy_timestamp(s: &str) -> Option<i64> {
    // Try with milliseconds first
    if let Ok(dt) = NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S%.3f") {
        return Some(dt.and_utc().timestamp_millis());
    }

    // Try without milliseconds
    if let Ok(dt) = NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S") {
        return Some(dt.and_utc().timestamp_millis());
    }

    None
}

/// Streaming tick reader for memory-efficient processing
pub struct TickStreamer {
    reader: BufReader<File>,
    buffer: String,
    ticks_read: u64,
    symbol: String,
}

impl TickStreamer {
    /// Create a new tick streamer from file path
    pub fn new(path: &str, symbol: &str) -> Result<Self> {
        let file = File::open(path)
            .with_context(|| format!("Failed to open tick file: {}", path))?;
        let mut reader = BufReader::new(file);

        // Skip header line
        let mut header = String::new();
        reader.read_line(&mut header)?;

        Ok(Self {
            reader,
            buffer: String::new(),
            ticks_read: 0,
            symbol: symbol.to_string(),
        })
    }

    /// Read next tick
    pub fn next_tick(&mut self) -> Option<Tick> {
        self.buffer.clear();
        match self.reader.read_line(&mut self.buffer) {
            Ok(0) => None, // EOF
            Ok(_) => {
                let tick = Tick::from_csv_line(self.buffer.trim());
                if tick.is_some() {
                    self.ticks_read += 1;
                }
                tick
            }
            Err(_) => None,
        }
    }

    /// Read next batch of ticks
    pub fn next_batch(&mut self, batch_size: usize) -> Vec<Tick> {
        let mut batch = Vec::with_capacity(batch_size);
        for _ in 0..batch_size {
            match self.next_tick() {
                Some(tick) => batch.push(tick),
                None => break,
            }
        }
        batch
    }

    /// Get number of ticks read so far
    pub fn ticks_read(&self) -> u64 {
        self.ticks_read
    }

    /// Get symbol
    pub fn symbol(&self) -> &str {
        &self.symbol
    }
}

/// OHLCV data loader (can load entire file for smaller datasets)
pub struct OHLCVLoader;

impl OHLCVLoader {
    /// Load all OHLCV data from file
    pub fn load(path: &str) -> Result<Vec<OHLCV>> {
        let file = File::open(path)
            .with_context(|| format!("Failed to open OHLCV file: {}", path))?;
        let reader = BufReader::new(file);

        let mut bars = Vec::new();
        let mut lines = reader.lines();

        // Skip header
        lines.next();

        for line in lines {
            if let Ok(line) = line {
                if let Some(bar) = OHLCV::from_csv_line(&line) {
                    bars.push(bar);
                }
            }
        }

        Ok(bars)
    }

    /// Load OHLCV data within time range
    pub fn load_range(path: &str, start_ms: i64, end_ms: i64) -> Result<Vec<OHLCV>> {
        let all_bars = Self::load(path)?;
        Ok(all_bars
            .into_iter()
            .filter(|b| b.timestamp >= start_ms && b.timestamp <= end_ms)
            .collect())
    }
}

/// Get pip value for a currency pair
pub fn pip_value(symbol: &str) -> f64 {
    let upper = symbol.to_uppercase();

    // JPY pairs have 0.01 pip
    if upper.contains("JPY") {
        0.01
    }
    // Gold/Silver have different pip values
    else if upper.contains("XAU") {
        0.1 // Gold: $0.10 per pip
    } else if upper.contains("XAG") {
        0.01 // Silver: $0.01 per pip
    }
    // Standard forex: 0.0001
    else {
        0.0001
    }
}

/// Get granularity for a currency pair (for S/R levels)
/// Based on typical pip movement - about 10 pips
pub fn granularity(symbol: &str) -> f64 {
    pip_value(symbol) * 10.0
}

/// Get list of supported forex symbols
pub fn supported_symbols() -> Vec<&'static str> {
    vec![
        "EURUSD", "GBPUSD", "USDJPY", "AUDUSD",
        "USDCAD", "USDCHF", "EURJPY", "GBPJPY",
    ]
}

/// Build path to tick data file
pub fn tick_data_path(data_dir: &str, symbol: &str) -> String {
    format!("{}/{}_ticks.csv", data_dir, symbol)
}

/// Build path to OHLCV data file
pub fn ohlcv_data_path(data_dir: &str, symbol: &str, timeframe: &str) -> String {
    format!("{}/ohlcv/{}_{}.csv", data_dir, symbol, timeframe)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tick_from_csv() {
        let line = "2015-01-02 04:00:00.455,1.20578,1.20574,1.0,1.25";
        let tick = Tick::from_csv_line(line).unwrap();

        assert!((tick.ask - 1.20578).abs() < 0.00001);
        assert!((tick.bid - 1.20574).abs() < 0.00001);
        assert!((tick.ask_vol - 1.0).abs() < 0.001);
        assert!((tick.bid_vol - 1.25).abs() < 0.001);
        assert!(tick.timestamp > 0);
    }

    #[test]
    fn test_tick_mid_price() {
        let tick = Tick {
            timestamp: 0,
            ask: 1.20,
            bid: 1.10,
            ask_vol: 1.0,
            bid_vol: 1.0,
        };
        assert!((tick.mid_price() - 1.15).abs() < 0.0001);
    }

    #[test]
    fn test_ohlcv_from_csv() {
        let line = "2015-01-02 04:00:00,1.2058,1.2060,1.2050,1.2055,145.83";
        let bar = OHLCV::from_csv_line(line).unwrap();

        assert!((bar.open - 1.2058).abs() < 0.00001);
        assert!((bar.high - 1.2060).abs() < 0.00001);
        assert!((bar.low - 1.2050).abs() < 0.00001);
        assert!((bar.close - 1.2055).abs() < 0.00001);
        assert!((bar.volume - 145.83).abs() < 0.01);
    }

    #[test]
    fn test_pip_value() {
        assert!((pip_value("EURUSD") - 0.0001).abs() < 0.00001);
        assert!((pip_value("USDJPY") - 0.01).abs() < 0.001);
        assert!((pip_value("EURJPY") - 0.01).abs() < 0.001);
        assert!((pip_value("GBPUSD") - 0.0001).abs() < 0.00001);
    }

    #[test]
    fn test_parse_timestamp() {
        let ts1 = parse_dukascopy_timestamp("2015-01-02 04:00:00.455").unwrap();
        let ts2 = parse_dukascopy_timestamp("2015-01-02 04:00:00").unwrap();

        assert!(ts1 > 0);
        assert!(ts2 > 0);
        // ts1 should be 455ms after ts2
        assert_eq!(ts1 - ts2, 455);
    }
}
