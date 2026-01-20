//! ICT + TJR Strategy Implementation
//!
//! This module implements the complete ICT Smart Money Concepts strategy.
//! It is purely deterministic with no LLM involvement.
//!
//! # Trade Flow
//!
//! 1. Check Kill Zone (London 08:00-10:00 or NY 14:30-16:30 UTC)
//! 2. Mark Asian Range (00:00-05:00 UTC)
//! 3. Find Liquidity Levels (swing highs/lows)
//! 4. Detect Liquidity Sweep (wick through, close back)
//! 5. Confirm Structure (MSS or CHoCH)
//! 6. Find Entry Zone (FVG or Order Block)
//! 7. Validate Premium/Discount
//! 8. Calculate Entry/SL/TP
//! 9. Check R:R >= 2.0
//! 10. Generate Signal

use chrono::{DateTime, Utc, Datelike, Timelike, Duration};
use tracing::{debug, info, warn};

use super::types::*;
use super::types::constants::*;

/// The main ICT Strategy engine
pub struct ICTStrategy {
    /// Symbol being analyzed
    symbol: String,
    /// Symbol-specific configuration
    config: SymbolConfig,
    /// Current strategy state
    state: ICTState,
}

impl ICTStrategy {
    /// Create a new ICT strategy instance for a symbol
    pub fn new(symbol: &str, config: SymbolConfig) -> Self {
        Self {
            symbol: symbol.to_string(),
            config,
            state: ICTState::new(),
        }
    }

    /// Create with default config for symbol
    pub fn for_symbol(symbol: &str) -> Self {
        let config = SymbolConfig::for_symbol(symbol);
        Self::new(symbol, config)
    }

    /// Get current state (for inspection)
    pub fn state(&self) -> &ICTState {
        &self.state
    }

    /// Get mutable state
    pub fn state_mut(&mut self) -> &mut ICTState {
        &mut self.state
    }

    /// Restore state from persisted data
    pub fn restore_state(&mut self, state: ICTState) {
        self.state = state;
    }

    // ========================================================================
    // MAIN SIGNAL GENERATION
    // ========================================================================

    /// Generate an ICT signal from candle data
    ///
    /// # Arguments
    /// * `candles` - Historical candles (oldest first), minimum 50 required
    /// * `current_time` - Current timestamp for the signal check
    ///
    /// # Returns
    /// * `Some(ICTSignal)` if a valid setup is found
    /// * `None` if no setup or conditions not met
    pub fn generate_signal(
        &mut self,
        candles: &[Candle],
        current_time: DateTime<Utc>,
    ) -> Option<ICTSignal> {
        if candles.len() < 50 {
            debug!("Insufficient candles: {} < 50", candles.len());
            return None;
        }

        // Step 1: Check daily reset
        self.check_daily_reset(current_time);

        // Step 2: Check kill zone
        let (can_trade, kill_zone) = KillZoneSchedule::can_trade(&current_time);
        if !can_trade {
            debug!("Outside tradeable kill zone: {:?}", kill_zone);
            return None;
        }

        // Step 3: Check if already traded this session
        if self.state.has_traded_session(kill_zone) {
            debug!("Already traded {} session", kill_zone);
            return None;
        }

        // Step 4: Mark Asian range if needed
        self.update_asian_range(candles, current_time);

        // Step 5: Update liquidity levels (always, for state tracking)
        self.update_liquidity_levels(candles);

        // Step 6: Validate Asian range (clone to avoid borrow issues)
        let asian_range = self.state.asian_range.clone()?;
        if !asian_range.valid {
            debug!("Asian range invalid");
            return None;
        }

        // Step 7: Detect liquidity sweep
        let sweep = self.detect_liquidity_sweep(candles)?;
        debug!(
            "Sweep detected: {:?} at {:.5}",
            sweep.level.level_type, sweep.sweep_price
        );

        // Step 8: Confirm with market structure
        let structure = self.detect_structure_confirmation(candles, &sweep)?;
        debug!(
            "Structure confirmed: {:?} {:?}",
            structure.structure_type, structure.direction
        );

        // Step 9: Find entry zone (FVG or OB)
        let (entry_zone, entry_type) = self.find_entry_zone(candles, &sweep)?;
        debug!(
            "Entry zone found: {:?} {:.5}-{:.5}",
            entry_type, entry_zone.0, entry_zone.1
        );

        // Step 10: Check premium/discount (OPTIONAL - V5 Python doesn't require this)
        // This adds to confluence but doesn't block the trade
        let in_optimal_zone = self.validate_premium_discount(&entry_zone, &sweep, &asian_range);
        debug!("Premium/Discount zone: {} (optional)", if in_optimal_zone { "optimal" } else { "suboptimal" });

        // Step 11: Calculate entry price
        let entry_price = self.calculate_entry_price(&entry_zone, entry_type, &sweep);

        // Step 12: Calculate stop loss (must be on correct side of entry)
        let stop_loss = self.calculate_stop_loss(&sweep, entry_price);

        // Step 13: Calculate take profit
        let take_profit = self.calculate_take_profit(&sweep, &asian_range, entry_price)?;

        // Step 14: Calculate and validate R:R
        let risk = (entry_price - stop_loss).abs();
        let reward = (take_profit - entry_price).abs();
        let risk_reward = reward / risk;

        if risk_reward < MIN_RR_RATIO {
            debug!("R:R too low: {:.2} < {:.2}", risk_reward, MIN_RR_RATIO);
            return None;
        }

        // Step 15: Build confluence and confidence
        let confluence = self.build_confluence(&sweep, &structure, entry_type, &asian_range, &entry_zone, in_optimal_zone);
        let confidence = (confluence.len() as f64 * 0.2).min(1.0);

        // Step 16: Calculate expiry
        let remaining_mins = KillZoneSchedule::remaining_minutes(&current_time);
        let expires_at = current_time + Duration::minutes(remaining_mins);

        // Step 17: Build reason string
        let reason = self.build_reason(&sweep, &structure, entry_type);

        // Mark session as traded
        self.state.mark_session_traded(kill_zone);

        // Store sweep event
        self.state.recent_sweeps.push(sweep.clone());

        info!(
            "{} ICT Signal: {:?} @ {:.5} SL:{:.5} TP:{:.5} R:R:{:.2} Conf:{:.0}%",
            self.symbol, sweep.direction, entry_price, stop_loss, take_profit,
            risk_reward, confidence * 100.0
        );

        Some(ICTSignal {
            symbol: self.symbol.clone(),
            direction: sweep.direction,
            entry_price,
            stop_loss,
            take_profit,
            confidence,
            timestamp: current_time,
            risk_reward,
            kill_zone,
            entry_type,
            confluence,
            reason,
            entry_zone_top: entry_zone.1,
            entry_zone_bottom: entry_zone.0,
            expires_at,
        })
    }

    // ========================================================================
    // DAILY RESET
    // ========================================================================

    fn check_daily_reset(&mut self, current_time: DateTime<Utc>) {
        let today = current_time.date_naive();

        if self.state.last_reset_date != Some(today) {
            debug!("Daily reset for {}", self.symbol);
            self.state.reset_daily(today);
        }
    }

    // ========================================================================
    // ASIAN RANGE
    // ========================================================================

    fn update_asian_range(&mut self, candles: &[Candle], current_time: DateTime<Utc>) {
        let today = current_time.date_naive();

        // Only update if we don't have today's range
        if let Some(ref range) = self.state.asian_range {
            if range.date == today {
                return;
            }
        }

        // Find Asian session candles (00:00-05:00 UTC today)
        let asian_candles: Vec<&Candle> = candles
            .iter()
            .filter(|c| {
                let date = c.timestamp.date_naive();
                let hour = c.timestamp.hour();
                date == today && hour < 5
            })
            .collect();

        // V5 COMPATIBILITY: If no Asian candles for today, use last N candles as proxy
        // This matches V5 Python behavior at line 1082-1086
        let (high, low) = if asian_candles.is_empty() {
            // Use last 20 candles as proxy (M15 = ~5 hours of data)
            let proxy_count = 20.min(candles.len());
            let proxy_candles = &candles[candles.len() - proxy_count..];

            let h = proxy_candles
                .iter()
                .map(|c| c.high)
                .fold(f64::NEG_INFINITY, f64::max);
            let l = proxy_candles
                .iter()
                .map(|c| c.low)
                .fold(f64::INFINITY, f64::min);

            debug!("Using {} recent candles as Asian range proxy", proxy_count);
            (h, l)
        } else {
            let h = asian_candles
                .iter()
                .map(|c| c.high)
                .fold(f64::NEG_INFINITY, f64::max);
            let l = asian_candles
                .iter()
                .map(|c| c.low)
                .fold(f64::INFINITY, f64::min);
            (h, l)
        };

        let range_pips = self.config.price_to_pips(high - low);
        // V5 COMPATIBILITY: Be more lenient with range validation
        // V5 uses 10-50 pips but marks invalid rather than skipping entirely
        let valid = range_pips >= 5.0 && range_pips <= 100.0;

        debug!(
            "Asian range: {:.5}-{:.5} ({:.1} pips) valid={}",
            low, high, range_pips, valid
        );

        self.state.asian_range = Some(AsianRange {
            high,
            low,
            date: today,
            valid,
        });
    }

    // ========================================================================
    // SWING POINT DETECTION
    // ========================================================================

    fn find_swing_points(&self, candles: &[Candle]) -> Vec<SwingPoint> {
        let mut swings = Vec::new();
        let lookback = SWING_LOOKBACK;

        if candles.len() < lookback * 2 + 1 {
            return swings;
        }

        for i in lookback..(candles.len() - lookback) {
            let center = &candles[i];

            // Check for swing high
            let is_swing_high = (0..lookback).all(|j| candles[i - j - 1].high < center.high)
                && (0..lookback).all(|j| candles[i + j + 1].high < center.high);

            if is_swing_high {
                swings.push(SwingPoint {
                    price: center.high,
                    swing_type: SwingType::High,
                    timestamp: center.timestamp,
                    index: i,
                });
            }

            // Check for swing low
            let is_swing_low = (0..lookback).all(|j| candles[i - j - 1].low > center.low)
                && (0..lookback).all(|j| candles[i + j + 1].low > center.low);

            if is_swing_low {
                swings.push(SwingPoint {
                    price: center.low,
                    swing_type: SwingType::Low,
                    timestamp: center.timestamp,
                    index: i,
                });
            }
        }

        swings
    }

    // ========================================================================
    // LIQUIDITY LEVEL DETECTION
    // ========================================================================

    fn update_liquidity_levels(&mut self, candles: &[Candle]) {
        let swings = self.find_swing_points(candles);

        // Clear old levels, build fresh
        self.state.liquidity_levels.clear();
        self.state.swing_points = swings.clone();

        // Convert swing highs to BSL (buy-side liquidity above)
        for swing in &swings {
            match swing.swing_type {
                SwingType::High => {
                    self.state.liquidity_levels.push(LiquidityLevel::new(
                        swing.price,
                        LiquidityType::BSL,
                        swing.timestamp,
                    ));
                }
                SwingType::Low => {
                    self.state.liquidity_levels.push(LiquidityLevel::new(
                        swing.price,
                        LiquidityType::SSL,
                        swing.timestamp,
                    ));
                }
            }
        }

        // Add Asian range as liquidity levels (if valid)
        if let Some(ref asian) = self.state.asian_range {
            if asian.valid {
                // Asian high = BSL
                let mut bsl = LiquidityLevel::new(
                    asian.high,
                    LiquidityType::BSL,
                    DateTime::from_naive_utc_and_offset(
                        asian.date.and_hms_opt(5, 0, 0).unwrap(),
                        Utc,
                    ),
                );
                bsl.strength = 2; // Higher strength for Asian levels
                self.state.liquidity_levels.push(bsl);

                // Asian low = SSL
                let mut ssl = LiquidityLevel::new(
                    asian.low,
                    LiquidityType::SSL,
                    DateTime::from_naive_utc_and_offset(
                        asian.date.and_hms_opt(5, 0, 0).unwrap(),
                        Utc,
                    ),
                );
                ssl.strength = 2;
                self.state.liquidity_levels.push(ssl);
            }
        }

        // Find equal highs/lows (clustered levels)
        self.cluster_equal_levels();
    }

    fn cluster_equal_levels(&mut self) {
        let tolerance = self.config.pips_to_price(self.config.equal_hl_tolerance_pips);

        // Group BSL levels
        let bsl_prices: Vec<f64> = self
            .state
            .liquidity_levels
            .iter()
            .filter(|l| l.level_type == LiquidityType::BSL)
            .map(|l| l.price)
            .collect();

        for level in &mut self.state.liquidity_levels {
            if level.level_type == LiquidityType::BSL {
                let touches = bsl_prices
                    .iter()
                    .filter(|&&p| (p - level.price).abs() < tolerance)
                    .count() as u32;
                if touches > 1 {
                    level.strength = level.strength.max(touches);
                }
            }
        }

        // Group SSL levels
        let ssl_prices: Vec<f64> = self
            .state
            .liquidity_levels
            .iter()
            .filter(|l| l.level_type == LiquidityType::SSL)
            .map(|l| l.price)
            .collect();

        for level in &mut self.state.liquidity_levels {
            if level.level_type == LiquidityType::SSL {
                let touches = ssl_prices
                    .iter()
                    .filter(|&&p| (p - level.price).abs() < tolerance)
                    .count() as u32;
                if touches > 1 {
                    level.strength = level.strength.max(touches);
                }
            }
        }
    }

    // ========================================================================
    // LIQUIDITY SWEEP DETECTION
    // ========================================================================

    fn detect_liquidity_sweep(&mut self, candles: &[Candle]) -> Option<SweepEvent> {
        let last_candle = candles.last()?;
        let buffer = self.config.sweep_buffer();

        for level in &mut self.state.liquidity_levels {
            if level.swept {
                continue;
            }

            match level.level_type {
                LiquidityType::BSL => {
                    // BSL sweep: wick ABOVE level, close BELOW level
                    if last_candle.high > level.price + buffer
                        && last_candle.close < level.price
                    {
                        level.mark_swept(last_candle.timestamp);
                        return Some(SweepEvent {
                            level: level.clone(),
                            sweep_price: last_candle.high,
                            direction: Direction::Short, // Swept BSL = bearish
                            timestamp: last_candle.timestamp,
                        });
                    }
                }
                LiquidityType::SSL => {
                    // SSL sweep: wick BELOW level, close ABOVE level
                    if last_candle.low < level.price - buffer
                        && last_candle.close > level.price
                    {
                        level.mark_swept(last_candle.timestamp);
                        return Some(SweepEvent {
                            level: level.clone(),
                            sweep_price: last_candle.low,
                            direction: Direction::Long, // Swept SSL = bullish
                            timestamp: last_candle.timestamp,
                        });
                    }
                }
            }
        }

        None
    }

    // ========================================================================
    // MARKET STRUCTURE DETECTION
    // ========================================================================

    fn detect_structure_confirmation(
        &self,
        candles: &[Candle],
        sweep: &SweepEvent,
    ) -> Option<StructureEvent> {
        // Try MSS first (strongest), then CHoCH, then BOS
        if let Some(mss) = self.detect_mss(candles, sweep) {
            return Some(mss);
        }

        if let Some(choch) = self.detect_choch(candles, sweep) {
            return Some(choch);
        }

        // BOS is continuation - less ideal for reversal after sweep
        // but still valid
        if let Some(bos) = self.detect_bos(candles, sweep) {
            return Some(bos);
        }

        None
    }

    /// Detect Market Structure Shift (strongest confirmation)
    /// MSS = Structure break + displacement move
    fn detect_mss(&self, candles: &[Candle], sweep: &SweepEvent) -> Option<StructureEvent> {
        let recent = &candles[candles.len().saturating_sub(10)..];
        if recent.len() < 5 {
            return None;
        }

        let has_displacement = self.check_displacement(recent, sweep.direction);
        if !has_displacement {
            return None;
        }

        // Check for structure break in the sweep direction
        let swings = self.find_swing_points(candles);
        let last_candle = candles.last()?;

        match sweep.direction {
            Direction::Long => {
                // For bullish MSS: need to break above recent swing high
                let recent_high = swings
                    .iter()
                    .filter(|s| s.swing_type == SwingType::High)
                    .last()?;

                if last_candle.close > recent_high.price {
                    return Some(StructureEvent {
                        structure_type: StructureType::MSS,
                        direction: Direction::Long,
                        break_price: recent_high.price,
                        timestamp: last_candle.timestamp,
                        has_displacement: true,
                    });
                }
            }
            Direction::Short => {
                // For bearish MSS: need to break below recent swing low
                let recent_low = swings
                    .iter()
                    .filter(|s| s.swing_type == SwingType::Low)
                    .last()?;

                if last_candle.close < recent_low.price {
                    return Some(StructureEvent {
                        structure_type: StructureType::MSS,
                        direction: Direction::Short,
                        break_price: recent_low.price,
                        timestamp: last_candle.timestamp,
                        has_displacement: true,
                    });
                }
            }
        }

        None
    }

    /// Detect Change of Character (early reversal signal)
    fn detect_choch(&self, candles: &[Candle], sweep: &SweepEvent) -> Option<StructureEvent> {
        let swings = self.find_swing_points(candles);
        if swings.len() < 4 {
            return None;
        }

        let last_candle = candles.last()?;

        // Get recent swing sequence
        let recent_swings: Vec<&SwingPoint> = swings.iter().rev().take(4).collect();

        match sweep.direction {
            Direction::Long => {
                // Bullish CHoCH: series of LLs, then HL forms
                let lows: Vec<&&SwingPoint> = recent_swings
                    .iter()
                    .filter(|s| s.swing_type == SwingType::Low)
                    .collect();

                if lows.len() >= 2 {
                    // Check if latest low is higher than previous (HL after LL)
                    if lows[0].price > lows[1].price {
                        return Some(StructureEvent {
                            structure_type: StructureType::CHoCH,
                            direction: Direction::Long,
                            break_price: lows[0].price,
                            timestamp: last_candle.timestamp,
                            has_displacement: self.check_displacement(
                                &candles[candles.len().saturating_sub(5)..],
                                Direction::Long,
                            ),
                        });
                    }
                }
            }
            Direction::Short => {
                // Bearish CHoCH: series of HHs, then LH forms
                let highs: Vec<&&SwingPoint> = recent_swings
                    .iter()
                    .filter(|s| s.swing_type == SwingType::High)
                    .collect();

                if highs.len() >= 2 {
                    // Check if latest high is lower than previous (LH after HH)
                    if highs[0].price < highs[1].price {
                        return Some(StructureEvent {
                            structure_type: StructureType::CHoCH,
                            direction: Direction::Short,
                            break_price: highs[0].price,
                            timestamp: last_candle.timestamp,
                            has_displacement: self.check_displacement(
                                &candles[candles.len().saturating_sub(5)..],
                                Direction::Short,
                            ),
                        });
                    }
                }
            }
        }

        None
    }

    /// Detect Break of Structure (continuation)
    fn detect_bos(&self, candles: &[Candle], sweep: &SweepEvent) -> Option<StructureEvent> {
        let swings = self.find_swing_points(candles);
        let last_candle = candles.last()?;

        match sweep.direction {
            Direction::Long => {
                // Bullish BOS: break above previous swing high
                let prev_high = swings
                    .iter()
                    .filter(|s| s.swing_type == SwingType::High)
                    .rev()
                    .nth(1)?; // Second-to-last swing high

                if last_candle.close > prev_high.price {
                    return Some(StructureEvent {
                        structure_type: StructureType::BOS,
                        direction: Direction::Long,
                        break_price: prev_high.price,
                        timestamp: last_candle.timestamp,
                        has_displacement: self.check_displacement(
                            &candles[candles.len().saturating_sub(5)..],
                            Direction::Long,
                        ),
                    });
                }
            }
            Direction::Short => {
                // Bearish BOS: break below previous swing low
                let prev_low = swings
                    .iter()
                    .filter(|s| s.swing_type == SwingType::Low)
                    .rev()
                    .nth(1)?;

                if last_candle.close < prev_low.price {
                    return Some(StructureEvent {
                        structure_type: StructureType::BOS,
                        direction: Direction::Short,
                        break_price: prev_low.price,
                        timestamp: last_candle.timestamp,
                        has_displacement: self.check_displacement(
                            &candles[candles.len().saturating_sub(5)..],
                            Direction::Short,
                        ),
                    });
                }
            }
        }

        None
    }

    /// Check for displacement move (strong momentum)
    fn check_displacement(&self, candles: &[Candle], direction: Direction) -> bool {
        if candles.len() < DISPLACEMENT_MIN_CANDLES {
            return false;
        }

        let recent = &candles[candles.len().saturating_sub(3)..];
        let total_move = (recent.last().unwrap().close - recent.first().unwrap().open).abs();
        let move_pips = self.config.price_to_pips(total_move);

        if move_pips < self.config.displacement_min_pips {
            return false;
        }

        // Check directional body bias
        let (bullish, bearish) = recent.iter().fold((0, 0), |(b, s), c| {
            if c.is_bullish() {
                (b + 1, s)
            } else {
                (b, s + 1)
            }
        });

        match direction {
            Direction::Long => bullish >= DISPLACEMENT_MIN_CANDLES,
            Direction::Short => bearish >= DISPLACEMENT_MIN_CANDLES,
        }
    }

    // ========================================================================
    // FAIR VALUE GAP DETECTION
    // ========================================================================

    fn find_fvg(&self, candles: &[Candle], direction: Direction) -> Option<FairValueGap> {
        let start = candles.len().saturating_sub(FVG_LOOKBACK);

        for i in (start..candles.len().saturating_sub(2)).rev() {
            let c1 = &candles[i];
            let c2 = &candles[i + 1];
            let c3 = &candles[i + 2];

            match direction {
                Direction::Long => {
                    // Bullish FVG: gap between c1.high and c3.low
                    if c1.high < c3.low {
                        let gap_size = self.config.price_to_pips(c3.low - c1.high);
                        if gap_size >= self.config.fvg_min_size_pips {
                            return Some(FairValueGap {
                                top: c3.low,
                                bottom: c1.high,
                                direction: Direction::Long,
                                timestamp: c2.timestamp,
                                filled: false,
                                size_pips: gap_size,
                            });
                        }
                    }
                }
                Direction::Short => {
                    // Bearish FVG: gap between c3.high and c1.low
                    if c1.low > c3.high {
                        let gap_size = self.config.price_to_pips(c1.low - c3.high);
                        if gap_size >= self.config.fvg_min_size_pips {
                            return Some(FairValueGap {
                                top: c1.low,
                                bottom: c3.high,
                                direction: Direction::Short,
                                timestamp: c2.timestamp,
                                filled: false,
                                size_pips: gap_size,
                            });
                        }
                    }
                }
            }
        }

        None
    }

    // ========================================================================
    // ORDER BLOCK DETECTION
    // ========================================================================

    fn find_order_block(&self, candles: &[Candle], direction: Direction) -> Option<OrderBlock> {
        let start = candles.len().saturating_sub(OB_LOOKBACK);

        for i in (start..candles.len()).rev() {
            let candle = &candles[i];

            match direction {
                Direction::Long => {
                    // Bullish OB: last bearish candle before bullish move
                    if candle.is_bearish() {
                        // Check if followed by bullish candles
                        let following = &candles[i + 1..];
                        let bullish_follow = following.iter().take(3).filter(|c| c.is_bullish()).count();
                        if bullish_follow >= 2 {
                            return Some(OrderBlock {
                                top: candle.high,
                                bottom: candle.low,
                                direction: Direction::Long,
                                timestamp: candle.timestamp,
                                mitigated: false,
                            });
                        }
                    }
                }
                Direction::Short => {
                    // Bearish OB: last bullish candle before bearish move
                    if candle.is_bullish() {
                        let following = &candles[i + 1..];
                        let bearish_follow = following.iter().take(3).filter(|c| c.is_bearish()).count();
                        if bearish_follow >= 2 {
                            return Some(OrderBlock {
                                top: candle.high,
                                bottom: candle.low,
                                direction: Direction::Short,
                                timestamp: candle.timestamp,
                                mitigated: false,
                            });
                        }
                    }
                }
            }
        }

        None
    }

    // ========================================================================
    // ENTRY ZONE SELECTION
    // ========================================================================

    fn find_entry_zone(
        &self,
        candles: &[Candle],
        sweep: &SweepEvent,
    ) -> Option<((f64, f64), EntryType)> {
        // Try FVG first (preferred)
        if let Some(fvg) = self.find_fvg(candles, sweep.direction) {
            return Some(((fvg.bottom, fvg.top), EntryType::FVG));
        }

        // Fallback to Order Block
        if let Some(ob) = self.find_order_block(candles, sweep.direction) {
            return Some(((ob.bottom, ob.top), EntryType::OrderBlock));
        }

        None
    }

    // ========================================================================
    // PREMIUM/DISCOUNT VALIDATION
    // ========================================================================

    fn validate_premium_discount(
        &self,
        entry_zone: &(f64, f64),
        sweep: &SweepEvent,
        asian_range: &AsianRange,
    ) -> bool {
        let zone_mid = (entry_zone.0 + entry_zone.1) / 2.0;

        match sweep.direction {
            Direction::Long => {
                // Bullish entries must be in discount (below equilibrium)
                asian_range.is_in_discount(zone_mid)
            }
            Direction::Short => {
                // Bearish entries must be in premium (above equilibrium)
                asian_range.is_in_premium(zone_mid)
            }
        }
    }

    // ========================================================================
    // ENTRY/SL/TP CALCULATION
    // ========================================================================

    fn calculate_entry_price(
        &self,
        entry_zone: &(f64, f64),
        entry_type: EntryType,
        sweep: &SweepEvent,
    ) -> f64 {
        match entry_type {
            EntryType::FVG => {
                match sweep.direction {
                    Direction::Long => entry_zone.0,  // Bottom of bullish FVG
                    Direction::Short => entry_zone.1, // Top of bearish FVG
                }
            }
            EntryType::OrderBlock => {
                // OB: enter at mid
                (entry_zone.0 + entry_zone.1) / 2.0
            }
        }
    }

    fn calculate_stop_loss(&self, sweep: &SweepEvent, entry_price: f64) -> f64 {
        let buffer = self.config.sweep_buffer();
        let min_sl_pips = 10.0; // Minimum SL distance in pips

        match sweep.direction {
            Direction::Long => {
                // For Long trades, SL must be BELOW entry
                // Use sweep low (the actual sweep price) minus buffer
                let sweep_based_sl = sweep.sweep_price - buffer;
                let min_sl = entry_price - self.config.pips_to_price(min_sl_pips);
                // Use the LOWER of the two (more conservative)
                sweep_based_sl.min(min_sl)
            }
            Direction::Short => {
                // For Short trades, SL must be ABOVE entry
                // Use sweep high (the actual sweep price) plus buffer
                let sweep_based_sl = sweep.sweep_price + buffer;
                let min_sl = entry_price + self.config.pips_to_price(min_sl_pips);
                // Use the HIGHER of the two (more conservative)
                sweep_based_sl.max(min_sl)
            }
        }
    }

    fn calculate_take_profit(&self, sweep: &SweepEvent, asian_range: &AsianRange, entry_price: f64) -> Option<f64> {
        // Calculate risk from actual entry to SL
        let stop_loss = self.calculate_stop_loss(sweep, entry_price);
        let risk = (entry_price - stop_loss).abs();

        // Target 2:1 R:R minimum
        let min_reward = risk * MIN_RR_RATIO;

        match sweep.direction {
            Direction::Long => {
                // For Long: TP is ABOVE entry
                let min_tp = entry_price + min_reward;
                let liquidity_target = self
                    .state
                    .liquidity_levels
                    .iter()
                    .filter(|l| l.level_type == LiquidityType::BSL && !l.swept && l.price > entry_price)
                    .map(|l| l.price)
                    .min_by(|a, b| a.partial_cmp(b).unwrap());

                // Use nearer of: liquidity target or Asian high, but at least min_tp
                let target = liquidity_target
                    .unwrap_or(asian_range.high)
                    .min(asian_range.high);

                Some(target.max(min_tp))
            }
            Direction::Short => {
                // For Short: TP is BELOW entry
                let min_tp = entry_price - min_reward;
                let liquidity_target = self
                    .state
                    .liquidity_levels
                    .iter()
                    .filter(|l| l.level_type == LiquidityType::SSL && !l.swept && l.price < entry_price)
                    .map(|l| l.price)
                    .max_by(|a, b| a.partial_cmp(b).unwrap());

                let target = liquidity_target
                    .unwrap_or(asian_range.low)
                    .max(asian_range.low);

                Some(target.min(min_tp))
            }
        }
    }

    // ========================================================================
    // CONFLUENCE SCORING
    // ========================================================================

    fn build_confluence(
        &self,
        sweep: &SweepEvent,
        structure: &StructureEvent,
        entry_type: EntryType,
        _asian_range: &AsianRange,
        _entry_zone: &(f64, f64),
        in_optimal_zone: bool,
    ) -> Vec<ConfluenceFactor> {
        let mut confluence = vec![ConfluenceFactor::Sweep];

        // Structure type
        match structure.structure_type {
            StructureType::MSS => confluence.push(ConfluenceFactor::MSS),
            StructureType::CHoCH => confluence.push(ConfluenceFactor::CHoCH),
            StructureType::BOS => confluence.push(ConfluenceFactor::BOS),
        }

        // Entry type
        match entry_type {
            EntryType::FVG => confluence.push(ConfluenceFactor::FVG),
            EntryType::OrderBlock => confluence.push(ConfluenceFactor::OrderBlock),
        }

        // Premium/Discount (OPTIONAL - adds confidence but doesn't block)
        if in_optimal_zone {
            match sweep.direction {
                Direction::Long => confluence.push(ConfluenceFactor::Discount),
                Direction::Short => confluence.push(ConfluenceFactor::Premium),
            }
        }

        // Displacement
        if structure.has_displacement {
            confluence.push(ConfluenceFactor::Displacement);
        }

        confluence
    }

    fn build_reason(
        &self,
        sweep: &SweepEvent,
        structure: &StructureEvent,
        entry_type: EntryType,
    ) -> String {
        let sweep_type = match sweep.level.level_type {
            LiquidityType::BSL => "BSL",
            LiquidityType::SSL => "SSL",
        };

        let structure_name = match structure.structure_type {
            StructureType::MSS => "MSS",
            StructureType::CHoCH => "CHoCH",
            StructureType::BOS => "BOS",
        };

        let entry_name = match entry_type {
            EntryType::FVG => "FVG",
            EntryType::OrderBlock => "OB",
        };

        format!(
            "{} sweep → {} confirmed → {} entry",
            sweep_type, structure_name, entry_name
        )
    }
}

// ============================================================================
// TESTS
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn make_candle(
        timestamp: DateTime<Utc>,
        open: f64,
        high: f64,
        low: f64,
        close: f64,
    ) -> Candle {
        Candle {
            timestamp,
            open,
            high,
            low,
            close,
            volume: 1000.0,
        }
    }

    #[test]
    fn test_symbol_config() {
        let config = SymbolConfig::eurusd();
        assert_eq!(config.pip_value, 0.0001);
        assert_eq!(config.price_to_pips(0.0010), 10.0);

        let gold = SymbolConfig::xauusd();
        assert_eq!(gold.pip_value, 0.1);
        assert_eq!(gold.price_to_pips(10.0), 100.0);
    }

    #[test]
    fn test_kill_zone_detection() {
        use chrono::TimeZone;

        // London kill zone
        let london_time = Utc.with_ymd_and_hms(2024, 1, 2, 9, 0, 0).unwrap(); // Tuesday
        let (can_trade, zone) = KillZoneSchedule::can_trade(&london_time);
        assert!(can_trade);
        assert_eq!(zone, KillZone::London);

        // NY kill zone
        let ny_time = Utc.with_ymd_and_hms(2024, 1, 2, 15, 0, 0).unwrap();
        let (can_trade, zone) = KillZoneSchedule::can_trade(&ny_time);
        assert!(can_trade);
        assert_eq!(zone, KillZone::NewYork);

        // Asian - no trading
        let asian_time = Utc.with_ymd_and_hms(2024, 1, 2, 3, 0, 0).unwrap();
        let (can_trade, zone) = KillZoneSchedule::can_trade(&asian_time);
        assert!(!can_trade);
        assert_eq!(zone, KillZone::Asian);

        // Monday London - skip
        let monday_london = Utc.with_ymd_and_hms(2024, 1, 1, 9, 0, 0).unwrap(); // Monday
        let (can_trade, _) = KillZoneSchedule::can_trade(&monday_london);
        assert!(!can_trade);

        // Friday NY - skip
        let friday_ny = Utc.with_ymd_and_hms(2024, 1, 5, 15, 0, 0).unwrap(); // Friday
        let (can_trade, _) = KillZoneSchedule::can_trade(&friday_ny);
        assert!(!can_trade);
    }

    #[test]
    fn test_candle_properties() {
        let bullish = make_candle(Utc::now(), 1.0, 1.5, 0.9, 1.4);
        assert!(bullish.is_bullish());
        assert!(!bullish.is_bearish());
        assert!((bullish.body_size() - 0.4).abs() < 1e-10);

        let bearish = make_candle(Utc::now(), 1.4, 1.5, 0.9, 1.0);
        assert!(!bearish.is_bullish());
        assert!(bearish.is_bearish());
    }

    #[test]
    fn test_asian_range() {
        let range = AsianRange {
            high: 1.1000,
            low: 1.0950,
            date: chrono::NaiveDate::from_ymd_opt(2024, 1, 1).unwrap(),
            valid: true,
        };

        assert!((range.equilibrium() - 1.0975).abs() < 1e-10);
        assert!(range.is_in_discount(1.0960));
        assert!(range.is_in_premium(1.0990));
    }
}
