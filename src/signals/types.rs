//! Core types for ICT + TJR strategy
//!
//! All types are deterministic and serializable for persistence and replay.

use chrono::{DateTime, Utc, NaiveTime, Weekday, Datelike, Timelike};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

// ============================================================================
// CANDLE DATA
// ============================================================================

/// OHLCV candle data
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Candle {
    pub timestamp: DateTime<Utc>,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
}

impl Candle {
    pub fn is_bullish(&self) -> bool {
        self.close > self.open
    }

    pub fn is_bearish(&self) -> bool {
        self.close < self.open
    }

    pub fn body_size(&self) -> f64 {
        (self.close - self.open).abs()
    }

    pub fn range(&self) -> f64 {
        self.high - self.low
    }

    pub fn upper_wick(&self) -> f64 {
        self.high - self.close.max(self.open)
    }

    pub fn lower_wick(&self) -> f64 {
        self.close.min(self.open) - self.low
    }
}

// ============================================================================
// DIRECTION & SIGNAL TYPES
// ============================================================================

/// Trade direction
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Direction {
    Long,
    Short,
}

impl std::fmt::Display for Direction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Direction::Long => write!(f, "Long"),
            Direction::Short => write!(f, "Short"),
        }
    }
}

/// Entry type for the signal
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EntryType {
    FVG,         // Fair Value Gap
    OrderBlock,  // Order Block (fallback)
}

/// Kill zone identifier
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum KillZone {
    Asian,   // 00:00-05:00 UTC (mark only, no trading)
    London,  // 08:00-10:00 UTC
    NewYork, // 14:30-16:30 UTC
    None,    // Outside kill zones
}

impl std::fmt::Display for KillZone {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            KillZone::Asian => write!(f, "Asian"),
            KillZone::London => write!(f, "London"),
            KillZone::NewYork => write!(f, "NewYork"),
            KillZone::None => write!(f, "None"),
        }
    }
}

// ============================================================================
// ICT SIGNAL OUTPUT
// ============================================================================

/// The primary output signal from the ICT strategy
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ICTSignal {
    /// Symbol being traded
    pub symbol: String,
    /// Trade direction
    pub direction: Direction,
    /// Limit entry price (in the FVG/OB zone)
    pub entry_price: f64,
    /// Stop loss price (beyond swept level)
    pub stop_loss: f64,
    /// Take profit price (opposite liquidity target)
    pub take_profit: f64,
    /// Confidence score (0.0-1.0 based on confluence)
    pub confidence: f64,
    /// Signal generation timestamp
    pub timestamp: DateTime<Utc>,
    /// Risk:Reward ratio
    pub risk_reward: f64,
    /// Kill zone where signal was generated
    pub kill_zone: KillZone,
    /// Entry type (FVG or OrderBlock)
    pub entry_type: EntryType,
    /// Confluence factors present
    pub confluence: Vec<ConfluenceFactor>,
    /// Human-readable reason for the signal
    pub reason: String,
    /// Entry zone boundaries
    pub entry_zone_top: f64,
    pub entry_zone_bottom: f64,
    /// Order expiry time
    pub expires_at: DateTime<Utc>,
}

/// Confluence factors that strengthen a signal
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConfluenceFactor {
    Sweep,          // Liquidity sweep occurred
    MSS,            // Market Structure Shift confirmed
    CHoCH,          // Change of Character
    BOS,            // Break of Structure
    FVG,            // Fair Value Gap entry
    OrderBlock,     // Order Block entry
    Discount,       // Entry in discount zone (for longs)
    Premium,        // Entry in premium zone (for shorts)
    HTFBias,        // Higher timeframe alignment
    Displacement,   // Strong displacement move
}

// ============================================================================
// LIQUIDITY LEVELS
// ============================================================================

/// Type of liquidity level
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LiquidityType {
    BSL, // Buy-Side Liquidity (stops above highs)
    SSL, // Sell-Side Liquidity (stops below lows)
}

/// A liquidity level where stops accumulate
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiquidityLevel {
    pub price: f64,
    pub level_type: LiquidityType,
    pub strength: u32,        // Number of touches/confluences
    pub formed_at: DateTime<Utc>,
    pub swept: bool,          // Whether this level has been swept
    pub swept_at: Option<DateTime<Utc>>,
}

impl LiquidityLevel {
    pub fn new(price: f64, level_type: LiquidityType, formed_at: DateTime<Utc>) -> Self {
        Self {
            price,
            level_type,
            strength: 1,
            formed_at,
            swept: false,
            swept_at: None,
        }
    }

    pub fn mark_swept(&mut self, timestamp: DateTime<Utc>) {
        self.swept = true;
        self.swept_at = Some(timestamp);
    }
}

// ============================================================================
// SWING POINTS
// ============================================================================

/// Type of swing point
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SwingType {
    High,
    Low,
}

/// A swing high or low point
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SwingPoint {
    pub price: f64,
    pub swing_type: SwingType,
    pub timestamp: DateTime<Utc>,
    pub index: usize, // Index in candle array when formed
}

// ============================================================================
// MARKET STRUCTURE
// ============================================================================

/// Type of structure break
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StructureType {
    BOS,   // Break of Structure (continuation)
    CHoCH, // Change of Character (early reversal)
    MSS,   // Market Structure Shift (confirmed reversal)
}

/// A market structure event
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StructureEvent {
    pub structure_type: StructureType,
    pub direction: Direction, // Resulting bias after the break
    pub break_price: f64,
    pub timestamp: DateTime<Utc>,
    pub has_displacement: bool,
}

// ============================================================================
// FAIR VALUE GAP
// ============================================================================

/// A Fair Value Gap (3-candle imbalance)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FairValueGap {
    pub top: f64,
    pub bottom: f64,
    pub direction: Direction,
    pub timestamp: DateTime<Utc>,
    pub filled: bool,
    pub size_pips: f64,
}

impl FairValueGap {
    pub fn mid(&self) -> f64 {
        (self.top + self.bottom) / 2.0
    }

    pub fn contains(&self, price: f64) -> bool {
        price >= self.bottom && price <= self.top
    }
}

// ============================================================================
// ORDER BLOCK
// ============================================================================

/// An Order Block (last opposite candle before displacement)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrderBlock {
    pub top: f64,    // Candle high
    pub bottom: f64, // Candle low
    pub direction: Direction,
    pub timestamp: DateTime<Utc>,
    pub mitigated: bool,
}

impl OrderBlock {
    pub fn mid(&self) -> f64 {
        (self.top + self.bottom) / 2.0
    }
}

// ============================================================================
// ASIAN RANGE
// ============================================================================

/// The Asian session range (00:00-05:00 UTC)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AsianRange {
    pub high: f64,
    pub low: f64,
    pub date: chrono::NaiveDate,
    pub valid: bool, // Whether range is within acceptable size
}

impl AsianRange {
    pub fn range(&self) -> f64 {
        self.high - self.low
    }

    pub fn equilibrium(&self) -> f64 {
        (self.high + self.low) / 2.0
    }

    pub fn is_in_discount(&self, price: f64) -> bool {
        price < self.equilibrium()
    }

    pub fn is_in_premium(&self, price: f64) -> bool {
        price > self.equilibrium()
    }
}

// ============================================================================
// SWEEP EVENT
// ============================================================================

/// A liquidity sweep event
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SweepEvent {
    pub level: LiquidityLevel,
    pub sweep_price: f64,
    pub direction: Direction, // Resulting bias (bearish after BSL sweep, bullish after SSL sweep)
    pub timestamp: DateTime<Utc>,
}

// ============================================================================
// SYMBOL CONFIGURATION
// ============================================================================

/// Symbol-specific configuration for ICT strategy
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SymbolConfig {
    pub symbol: String,
    pub pip_value: f64,           // e.g., 0.0001 for EURUSD, 0.1 for XAUUSD
    pub spread_pips: f64,         // Typical spread
    pub sweep_buffer_pips: f64,   // Buffer for sweep detection
    pub fvg_min_size_pips: f64,   // Minimum FVG size
    pub displacement_min_pips: f64, // Minimum displacement
    pub min_asian_range_pips: f64,  // Min valid Asian range
    pub max_asian_range_pips: f64,  // Max valid Asian range
    pub equal_hl_tolerance_pips: f64, // Tolerance for equal highs/lows
}

impl SymbolConfig {
    /// Default configuration for forex majors (EURUSD-like)
    pub fn default_forex() -> Self {
        Self {
            symbol: "EURUSD".to_string(),
            pip_value: 0.0001,
            spread_pips: 1.0,
            sweep_buffer_pips: 3.0,
            fvg_min_size_pips: 2.0,
            displacement_min_pips: 10.0,
            min_asian_range_pips: 10.0,
            max_asian_range_pips: 50.0,
            equal_hl_tolerance_pips: 3.0,
        }
    }

    /// Configuration for EURUSD
    pub fn eurusd() -> Self {
        Self {
            symbol: "EURUSD".to_string(),
            pip_value: 0.0001,
            spread_pips: 1.0,
            sweep_buffer_pips: 3.0,
            fvg_min_size_pips: 2.0,
            displacement_min_pips: 10.0,
            min_asian_range_pips: 10.0,
            max_asian_range_pips: 50.0,
            equal_hl_tolerance_pips: 3.0,
        }
    }

    /// Configuration for GBPUSD
    pub fn gbpusd() -> Self {
        Self {
            symbol: "GBPUSD".to_string(),
            pip_value: 0.0001,
            spread_pips: 1.5,
            sweep_buffer_pips: 4.0,
            fvg_min_size_pips: 2.0,
            displacement_min_pips: 12.0,
            min_asian_range_pips: 12.0,
            max_asian_range_pips: 60.0,
            equal_hl_tolerance_pips: 3.0,
        }
    }

    /// Configuration for XAUUSD (Gold)
    pub fn xauusd() -> Self {
        Self {
            symbol: "XAUUSD".to_string(),
            pip_value: 0.1,
            spread_pips: 3.0,
            sweep_buffer_pips: 10.0,
            fvg_min_size_pips: 10.0,
            displacement_min_pips: 30.0,
            min_asian_range_pips: 50.0,
            max_asian_range_pips: 300.0,
            equal_hl_tolerance_pips: 5.0,
        }
    }

    /// Get config for a symbol name
    pub fn for_symbol(symbol: &str) -> Self {
        let base = symbol.to_uppercase();
        let base = base.split('.').next().unwrap_or(&base);

        match base {
            "EURUSD" => Self::eurusd(),
            "GBPUSD" => Self::gbpusd(),
            "XAUUSD" | "GOLD" => Self::xauusd(),
            _ => Self::default_forex(),
        }
    }

    /// Convert price difference to pips
    pub fn price_to_pips(&self, price_diff: f64) -> f64 {
        price_diff.abs() / self.pip_value
    }

    /// Convert pips to price difference
    pub fn pips_to_price(&self, pips: f64) -> f64 {
        pips * self.pip_value
    }

    /// Get sweep buffer in price terms
    pub fn sweep_buffer(&self) -> f64 {
        self.pips_to_price(self.sweep_buffer_pips)
    }
}

// ============================================================================
// STRATEGY STATE
// ============================================================================

/// Tracking state for the ICT strategy per symbol
/// Serializable for state persistence across restarts
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ICTState {
    pub asian_range: Option<AsianRange>,
    pub liquidity_levels: Vec<LiquidityLevel>,
    pub swing_points: Vec<SwingPoint>,
    pub recent_sweeps: Vec<SweepEvent>,
    pub session_trades: HashMap<KillZone, bool>,
    pub last_reset_date: Option<chrono::NaiveDate>,
}

impl ICTState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Reset daily state (called at 00:00 UTC)
    pub fn reset_daily(&mut self, date: chrono::NaiveDate) {
        self.asian_range = None;
        self.recent_sweeps.clear();
        self.session_trades.clear();
        self.last_reset_date = Some(date);
        // Keep liquidity levels but mark as stale
    }

    /// Check if we've already traded this kill zone
    pub fn has_traded_session(&self, kill_zone: KillZone) -> bool {
        *self.session_trades.get(&kill_zone).unwrap_or(&false)
    }

    /// Mark a kill zone as traded
    pub fn mark_session_traded(&mut self, kill_zone: KillZone) {
        self.session_trades.insert(kill_zone, true);
    }
}

// ============================================================================
// KILL ZONE UTILITIES
// ============================================================================

/// Kill zone time boundaries (UTC)
pub struct KillZoneSchedule;

impl KillZoneSchedule {
    // Asian Session: 00:00 - 06:00 UTC (mark only)
    pub const ASIAN_START: NaiveTime = NaiveTime::from_hms_opt(0, 0, 0).unwrap();
    pub const ASIAN_END: NaiveTime = NaiveTime::from_hms_opt(6, 0, 0).unwrap();

    // London Kill Zone: 07:00 - 12:00 UTC (EXTENDED from 08:00-10:00)
    // V5 Python uses 08:00-10:00 but also allows extended hours for indices
    pub const LONDON_START: NaiveTime = NaiveTime::from_hms_opt(7, 0, 0).unwrap();
    pub const LONDON_END: NaiveTime = NaiveTime::from_hms_opt(12, 0, 0).unwrap();

    // New York Kill Zone: 13:00 - 18:00 UTC (EXTENDED from 14:30-16:30)
    // V5 Python uses 14:30-16:30 but has extended hours until 21:00 for indices
    pub const NY_START: NaiveTime = NaiveTime::from_hms_opt(13, 0, 0).unwrap();
    pub const NY_END: NaiveTime = NaiveTime::from_hms_opt(18, 0, 0).unwrap();

    /// Determine current kill zone from timestamp
    pub fn get_kill_zone(timestamp: &DateTime<Utc>) -> KillZone {
        let time = timestamp.time();
        let weekday = timestamp.weekday();

        // No trading on weekends
        if weekday == Weekday::Sat || weekday == Weekday::Sun {
            return KillZone::None;
        }

        if time >= Self::ASIAN_START && time < Self::ASIAN_END {
            KillZone::Asian
        } else if time >= Self::LONDON_START && time < Self::LONDON_END {
            KillZone::London
        } else if time >= Self::NY_START && time < Self::NY_END {
            KillZone::NewYork
        } else {
            KillZone::None
        }
    }

    /// Check if we can trade in the current kill zone
    pub fn can_trade(timestamp: &DateTime<Utc>) -> (bool, KillZone) {
        let kill_zone = Self::get_kill_zone(timestamp);
        let weekday = timestamp.weekday();

        // No trading on weekends
        if weekday == Weekday::Sat || weekday == Weekday::Sun {
            return (false, KillZone::None);
        }

        match kill_zone {
            KillZone::Asian => (false, kill_zone), // Mark only, no trading
            KillZone::London => (true, kill_zone), // Allow all London sessions
            KillZone::NewYork => (true, kill_zone), // Allow all NY sessions
            KillZone::None => (false, kill_zone),
        }
    }

    /// Get remaining minutes in current kill zone
    pub fn remaining_minutes(timestamp: &DateTime<Utc>) -> i64 {
        let time = timestamp.time();
        let kill_zone = Self::get_kill_zone(timestamp);

        let end_time = match kill_zone {
            KillZone::London => Self::LONDON_END,
            KillZone::NewYork => Self::NY_END,
            _ => return 0,
        };

        let end_secs = end_time.num_seconds_from_midnight() as i64;
        let curr_secs = time.num_seconds_from_midnight() as i64;

        (end_secs - curr_secs) / 60
    }
}

// ============================================================================
// CONSTANTS
// ============================================================================

/// Strategy constants
pub mod constants {
    /// Minimum Risk:Reward ratio required
    pub const MIN_RR_RATIO: f64 = 2.0;

    /// Swing lookback for swing point detection
    pub const SWING_LOOKBACK: usize = 5;

    /// Minimum candles for displacement
    pub const DISPLACEMENT_MIN_CANDLES: usize = 2;

    /// FVG lookback window
    pub const FVG_LOOKBACK: usize = 15;

    /// Order Block lookback window
    pub const OB_LOOKBACK: usize = 10;

    /// Maximum spread multiplier (vs average)
    pub const SPREAD_VOLATILITY_THRESHOLD: f64 = 2.0;

    /// Rolling spread history length
    pub const SPREAD_HISTORY_LEN: usize = 100;
}
