//! ICT Strategy Integration Module
//!
//! Wires the validated ICT signal generator to V4's execution framework.
//!
//! Flow:
//! 1. ICTStrategy generates ICTSignal
//! 2. LLM layer (optional) reviews and can accept/reject/modify
//! 3. Risk engine sizes position (0.5% risk per trade)
//! 4. IBKR execution places order
//!
//! Supported symbols: EURUSD, GBPUSD (XAUUSD disabled - needs tuning)
//!
//! State Persistence:
//! - Strategy state (swing points, liquidity levels) saved to ./state/ict_state.json
//! - Automatically loaded on startup if exists
//! - Saved every hour during trading

use std::collections::{HashSet, HashMap};
use std::fs;
use std::path::Path;

use anyhow::{anyhow, Result};
use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use serde::{Deserialize, Serialize};
use tracing::{info, warn, debug, error};

use crate::broker::ibkr::IbkrBroker;
use crate::core::llm::{LlmClient, MarketState, TradingDecision, Direction as LlmDirection};
use crate::core::regime::Regime;

use super::types::{ICTSignal, ICTState, Direction, KillZone, SymbolConfig, Candle};
use super::ict_strategy::ICTStrategy;

// ============================================================================
// CONFIGURATION
// ============================================================================

/// Symbols enabled for ICT trading (validated with positive PF)
const ENABLED_SYMBOLS: &[&str] = &["EURUSD", "GBPUSD"];

/// Risk per trade as percentage of account equity
const RISK_PER_TRADE_PCT: f64 = 0.005; // 0.5%

/// Minimum confidence required from LLM to proceed (0.0-1.0)
const MIN_LLM_CONFIDENCE: f64 = 0.5;

/// Whether LLM approval is required (false = signals execute automatically)
const REQUIRE_LLM_APPROVAL: bool = false;

/// State persistence file path
const STATE_FILE_PATH: &str = "./state/ict_state.json";

/// State save interval in seconds (1 hour)
const STATE_SAVE_INTERVAL_SECS: i64 = 3600;

// ============================================================================
// ICT SIGNAL EXECUTOR
// ============================================================================

/// Persistent state container for all symbols
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersistentState {
    /// State per symbol
    pub states: HashMap<String, ICTState>,
    /// Last save timestamp
    pub last_saved: DateTime<Utc>,
    /// Version for compatibility
    pub version: u32,
}

impl Default for PersistentState {
    fn default() -> Self {
        Self {
            states: HashMap::new(),
            last_saved: Utc::now(),
            version: 1,
        }
    }
}

/// Manages ICT signal execution through the V4 framework
pub struct ICTExecutor {
    /// ICT strategies per symbol
    strategies: Vec<(String, ICTStrategy)>,
    /// LLM client for signal review
    llm_client: Option<LlmClient>,
    /// IBKR broker connection
    broker: Option<IbkrBroker>,
    /// Account equity for position sizing
    account_equity: Decimal,
    /// Paper trading mode
    paper_trading: bool,
    /// Symbols currently in a trade
    active_trades: HashSet<String>,
    /// Session trades (to enforce one trade per session)
    session_trades: HashSet<(String, KillZone)>,
    /// Last reset date for session tracking
    last_reset_date: Option<chrono::NaiveDate>,
    /// Last state save timestamp
    last_state_save: Option<DateTime<Utc>>,
}

impl ICTExecutor {
    /// Create a new ICT executor, loading persisted state if available
    pub fn new(account_equity: Decimal, paper_trading: bool) -> Self {
        let mut strategies: Vec<(String, ICTStrategy)> = ENABLED_SYMBOLS
            .iter()
            .map(|s| {
                let config = SymbolConfig::for_symbol(s);
                (s.to_string(), ICTStrategy::new(s, config))
            })
            .collect();

        // Try to load persisted state
        if let Some(persisted) = Self::load_state() {
            info!("Loaded persisted ICT state from {}", STATE_FILE_PATH);
            info!("  Last saved: {}", persisted.last_saved);
            info!("  Symbols: {:?}", persisted.states.keys().collect::<Vec<_>>());

            // Restore state to strategies
            for (symbol, strategy) in &mut strategies {
                if let Some(state) = persisted.states.get(symbol) {
                    strategy.restore_state(state.clone());
                    info!(
                        "  {} - Restored {} swing points, {} liquidity levels",
                        symbol,
                        state.swing_points.len(),
                        state.liquidity_levels.len()
                    );
                }
            }
        } else {
            info!("No persisted state found, starting fresh");
        }

        Self {
            strategies,
            llm_client: None,
            broker: None,
            account_equity,
            paper_trading,
            active_trades: HashSet::new(),
            session_trades: HashSet::new(),
            last_reset_date: None,
            last_state_save: None,
        }
    }

    /// Load state from disk
    fn load_state() -> Option<PersistentState> {
        let path = Path::new(STATE_FILE_PATH);
        if !path.exists() {
            return None;
        }

        match fs::read_to_string(path) {
            Ok(content) => {
                match serde_json::from_str(&content) {
                    Ok(state) => Some(state),
                    Err(e) => {
                        warn!("Failed to parse state file: {}", e);
                        None
                    }
                }
            }
            Err(e) => {
                warn!("Failed to read state file: {}", e);
                None
            }
        }
    }

    /// Save state to disk
    pub fn save_state(&mut self) -> Result<()> {
        // Ensure state directory exists
        let path = Path::new(STATE_FILE_PATH);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }

        // Collect state from all strategies
        let mut states = HashMap::new();
        for (symbol, strategy) in &self.strategies {
            states.insert(symbol.clone(), strategy.state().clone());
        }

        let persisted = PersistentState {
            states,
            last_saved: Utc::now(),
            version: 1,
        };

        // Write to file
        let content = serde_json::to_string_pretty(&persisted)?;
        fs::write(path, content)?;

        self.last_state_save = Some(Utc::now());
        info!("Saved ICT state to {}", STATE_FILE_PATH);

        Ok(())
    }

    /// Check if state should be saved (hourly interval)
    pub fn maybe_save_state(&mut self) {
        let now = Utc::now();
        let should_save = match self.last_state_save {
            Some(last) => {
                (now - last).num_seconds() >= STATE_SAVE_INTERVAL_SECS
            }
            None => true, // Never saved before
        };

        if should_save {
            if let Err(e) = self.save_state() {
                error!("Failed to save state: {}", e);
            }
        }
    }

    /// Force save state immediately (call after all symbols processed)
    pub fn force_save_state(&mut self) {
        if let Err(e) = self.save_state() {
            error!("Failed to save state: {}", e);
        }
    }

    /// Enable LLM signal review
    pub fn with_llm(mut self, client: LlmClient) -> Self {
        self.llm_client = Some(client);
        self
    }

    /// Connect to IBKR broker
    pub fn with_broker(mut self, broker: IbkrBroker) -> Self {
        self.broker = Some(broker);
        self
    }

    /// Update account equity (for position sizing)
    pub fn update_equity(&mut self, equity: Decimal) {
        self.account_equity = equity;
    }

    /// Mark a trade as closed
    pub fn mark_trade_closed(&mut self, symbol: &str) {
        self.active_trades.remove(symbol);
    }

    /// Check if symbol has active trade
    pub fn has_active_trade(&self, symbol: &str) -> bool {
        self.active_trades.contains(symbol)
    }

    /// Daily reset check
    fn check_daily_reset(&mut self, current_time: DateTime<Utc>) {
        let today = current_time.date_naive();
        if self.last_reset_date != Some(today) {
            debug!("ICT Executor daily reset");
            self.session_trades.clear();
            self.last_reset_date = Some(today);
        }
    }

    /// Process candle data and execute signals
    ///
    /// # Arguments
    /// * `symbol` - The symbol to process
    /// * `candles` - Historical candles (oldest first), minimum 50 required
    /// * `current_time` - Current timestamp
    ///
    /// # Returns
    /// * `Ok(Some(ExecutedTrade))` if a trade was executed
    /// * `Ok(None)` if no signal or conditions not met
    /// * `Err` on execution failure
    pub async fn process_candles(
        &mut self,
        symbol: &str,
        candles: &[Candle],
        current_time: DateTime<Utc>,
    ) -> Result<Option<ExecutedTrade>> {
        // Validate symbol is enabled
        if !ENABLED_SYMBOLS.contains(&symbol) {
            debug!("{} not in enabled symbols list", symbol);
            return Ok(None);
        }

        // Daily reset check
        self.check_daily_reset(current_time);

        // Skip if already in a trade for this symbol
        if self.has_active_trade(symbol) {
            debug!("{} has active trade, skipping", symbol);
            return Ok(None);
        }

        // Find the strategy for this symbol
        let strategy = self.strategies
            .iter_mut()
            .find(|(s, _)| s == symbol)
            .map(|(_, strat)| strat);

        let strategy = match strategy {
            Some(s) => s,
            None => {
                warn!("No strategy found for {}", symbol);
                return Ok(None);
            }
        };

        // Generate ICT signal (also updates swing points and liquidity levels)
        let signal = strategy.generate_signal(candles, current_time);

        // Return early if no signal (state save handled by caller after all symbols processed)
        let signal = match signal {
            Some(s) => s,
            None => return Ok(None),
        };

        info!(
            "ICT Signal: {} {:?} @ {:.5} SL:{:.5} TP:{:.5} R:R:{:.2}",
            signal.symbol, signal.direction, signal.entry_price,
            signal.stop_loss, signal.take_profit, signal.risk_reward
        );

        // Check session limit
        let session_key = (symbol.to_string(), signal.kill_zone);
        if self.session_trades.contains(&session_key) {
            debug!("Already traded {} in {:?} session", symbol, signal.kill_zone);
            return Ok(None);
        }

        // LLM review (optional)
        let llm_decision = self.get_llm_decision(&signal, candles).await?;

        if REQUIRE_LLM_APPROVAL {
            if let Some(ref decision) = llm_decision {
                if decision.confidence < MIN_LLM_CONFIDENCE {
                    info!(
                        "LLM rejected signal: confidence {:.1}% < {:.1}%",
                        decision.confidence * 100.0,
                        MIN_LLM_CONFIDENCE * 100.0
                    );
                    return Ok(None);
                }
                if matches!(decision.direction, LlmDirection::Flat) {
                    info!("LLM rejected signal: direction FLAT - {}", decision.reasoning);
                    return Ok(None);
                }
            }
        }

        // Calculate position size
        let position = self.calculate_position(&signal)?;

        // Execute trade
        let executed = self.execute_trade(&signal, &position, llm_decision.as_ref()).await?;

        // Mark session as traded
        self.session_trades.insert(session_key);
        self.active_trades.insert(symbol.to_string());

        Ok(Some(executed))
    }

    /// Get LLM decision for signal (optional validation)
    async fn get_llm_decision(
        &self,
        signal: &ICTSignal,
        candles: &[Candle],
    ) -> Result<Option<TradingDecision>> {
        let client = match &self.llm_client {
            Some(c) => c,
            None => return Ok(None),
        };

        // Build market state from signal and recent candles
        let recent = &candles[candles.len().saturating_sub(20)..];
        let current_price = candles.last().map(|c| c.close).unwrap_or(signal.entry_price);

        // Calculate simple RSI from recent closes
        let rsi = calculate_rsi(recent, 14);

        // Calculate ATR
        let atr = calculate_atr(recent, 14);

        let state = MarketState {
            price: Decimal::from_f64_retain(current_price).unwrap_or(dec!(0)),
            rsi,
            atr: Decimal::from_f64_retain(atr).unwrap_or(dec!(0)),
            regime: Regime::Ranging, // Default to ranging; could derive from signal confluence
            volume: recent.last().map(|c| c.volume as u64).unwrap_or(0),
            symbol: signal.symbol.clone(),
        };

        match client.get_decision(&state).await {
            Ok(decision) => {
                debug!(
                    "LLM Decision: {:?} confidence:{:.1}% - {}",
                    decision.direction,
                    decision.confidence * 100.0,
                    decision.reasoning
                );
                Ok(Some(decision))
            }
            Err(e) => {
                warn!("LLM unavailable: {} - proceeding without approval", e);
                Ok(None)
            }
        }
    }

    /// Calculate position size based on risk management
    fn calculate_position(&self, signal: &ICTSignal) -> Result<PositionSize> {
        let config = SymbolConfig::for_symbol(&signal.symbol);

        // Risk amount = equity * risk_pct
        let risk_amount = self.account_equity * Decimal::from_f64_retain(RISK_PER_TRADE_PCT)
            .unwrap_or(dec!(0.005));

        // Stop distance in pips
        let stop_distance = (signal.entry_price - signal.stop_loss).abs();
        let stop_pips = config.price_to_pips(stop_distance);

        if stop_pips < 1.0 {
            return Err(anyhow!("Stop distance too small: {:.1} pips", stop_pips));
        }

        // Position size calculation for forex
        // For EURUSD/GBPUSD: pip value ≈ $10 per standard lot (100k units) per pip
        // Position size (lots) = Risk Amount / (Stop Pips * Pip Value per Lot)
        let pip_value_per_lot = match signal.symbol.as_str() {
            "EURUSD" | "GBPUSD" => dec!(10.0), // $10 per pip per lot
            _ => dec!(10.0),
        };

        let position_lots = risk_amount / (Decimal::from_f64_retain(stop_pips).unwrap() * pip_value_per_lot);

        // Convert to units (1 lot = 100,000 units)
        let position_units = position_lots * dec!(100000);

        // Round to reasonable lot size (0.01 lot minimum for most brokers)
        let position_lots_rounded = (position_lots * dec!(100)).round() / dec!(100);

        info!(
            "Position sizing: {} equity=${:.2} risk=${:.2} stop={:.1}pips → {:.2} lots ({:.0} units)",
            signal.symbol,
            self.account_equity,
            risk_amount,
            stop_pips,
            position_lots_rounded,
            position_units
        );

        Ok(PositionSize {
            symbol: signal.symbol.clone(),
            lots: position_lots_rounded,
            units: position_units.round(),
            risk_amount,
            stop_pips,
        })
    }

    /// Execute the trade through IBKR
    async fn execute_trade(
        &self,
        signal: &ICTSignal,
        position: &PositionSize,
        llm_decision: Option<&TradingDecision>,
    ) -> Result<ExecutedTrade> {
        let executed = ExecutedTrade {
            symbol: signal.symbol.clone(),
            direction: signal.direction,
            entry_price: signal.entry_price,
            stop_loss: signal.stop_loss,
            take_profit: signal.take_profit,
            position_lots: position.lots,
            position_units: position.units,
            risk_amount: position.risk_amount,
            kill_zone: signal.kill_zone,
            confluence: signal.confluence.clone(),
            reason: signal.reason.clone(),
            llm_confidence: llm_decision.map(|d| d.confidence),
            llm_reasoning: llm_decision.map(|d| d.reasoning.clone()),
            executed_at: Utc::now(),
            paper_trade: self.paper_trading,
            broker_order_id: None,
        };

        if self.paper_trading {
            info!(
                "[PAPER] {} {:?} {:.2} lots @ {:.5} SL:{:.5} TP:{:.5}",
                executed.symbol, executed.direction, executed.position_lots,
                executed.entry_price, executed.stop_loss, executed.take_profit
            );
            return Ok(executed);
        }

        // Live execution through IBKR
        let broker = self.broker.as_ref()
            .ok_or_else(|| anyhow!("IBKR broker not connected"))?;

        // Convert forex symbol for IBKR (EURUSD → EUR.USD)
        let ibkr_symbol = convert_symbol_for_ibkr(&signal.symbol);

        let order_result = match signal.direction {
            Direction::Long => {
                broker.buy(&ibkr_symbol, position.units).await?
            }
            Direction::Short => {
                broker.sell(&ibkr_symbol, position.units).await?
            }
        };

        info!(
            "[LIVE] {} {:?} {:.2} lots @ {:.5} - Order ID: {:?}",
            executed.symbol, executed.direction, executed.position_lots,
            executed.entry_price, order_result.order_id
        );

        let mut executed = executed;
        executed.broker_order_id = order_result.order_id;

        Ok(executed)
    }

    /// Get list of enabled symbols
    pub fn enabled_symbols() -> &'static [&'static str] {
        ENABLED_SYMBOLS
    }

    /// Check if currently in a tradeable kill zone
    pub fn is_tradeable_time(current_time: &DateTime<Utc>) -> bool {
        use super::types::KillZoneSchedule;
        let (can_trade, _) = KillZoneSchedule::can_trade(current_time);
        can_trade
    }
}

// ============================================================================
// SUPPORTING TYPES
// ============================================================================

/// Calculated position size
#[derive(Debug, Clone)]
pub struct PositionSize {
    pub symbol: String,
    pub lots: Decimal,
    pub units: Decimal,
    pub risk_amount: Decimal,
    pub stop_pips: f64,
}

/// Executed trade record
#[derive(Debug, Clone)]
pub struct ExecutedTrade {
    pub symbol: String,
    pub direction: Direction,
    pub entry_price: f64,
    pub stop_loss: f64,
    pub take_profit: f64,
    pub position_lots: Decimal,
    pub position_units: Decimal,
    pub risk_amount: Decimal,
    pub kill_zone: KillZone,
    pub confluence: Vec<super::types::ConfluenceFactor>,
    pub reason: String,
    pub llm_confidence: Option<f64>,
    pub llm_reasoning: Option<String>,
    pub executed_at: DateTime<Utc>,
    pub paper_trade: bool,
    pub broker_order_id: Option<String>,
}

// ============================================================================
// HELPER FUNCTIONS
// ============================================================================

/// Convert symbol to IBKR format (EURUSD → EUR.USD)
fn convert_symbol_for_ibkr(symbol: &str) -> String {
    match symbol {
        "EURUSD" => "EUR.USD".to_string(),
        "GBPUSD" => "GBP.USD".to_string(),
        "XAUUSD" => "XAUUSD".to_string(), // Gold uses different format
        _ => symbol.to_string(),
    }
}

/// Calculate RSI from candle closes
fn calculate_rsi(candles: &[Candle], period: usize) -> f64 {
    if candles.len() < period + 1 {
        return 50.0; // Neutral
    }

    let mut gains = 0.0;
    let mut losses = 0.0;

    for i in 1..=period.min(candles.len() - 1) {
        let change = candles[i].close - candles[i - 1].close;
        if change > 0.0 {
            gains += change;
        } else {
            losses += change.abs();
        }
    }

    let avg_gain = gains / period as f64;
    let avg_loss = losses / period as f64;

    if avg_loss == 0.0 {
        return 100.0;
    }

    let rs = avg_gain / avg_loss;
    100.0 - (100.0 / (1.0 + rs))
}

/// Calculate ATR from candles
fn calculate_atr(candles: &[Candle], period: usize) -> f64 {
    if candles.len() < period + 1 {
        return 0.0;
    }

    let mut tr_sum = 0.0;
    for i in 1..=period.min(candles.len() - 1) {
        let high = candles[i].high;
        let low = candles[i].low;
        let prev_close = candles[i - 1].close;

        let tr = (high - low)
            .max((high - prev_close).abs())
            .max((low - prev_close).abs());

        tr_sum += tr;
    }

    tr_sum / period as f64
}

// ============================================================================
// TESTS
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_enabled_symbols() {
        assert!(ENABLED_SYMBOLS.contains(&"EURUSD"));
        assert!(ENABLED_SYMBOLS.contains(&"GBPUSD"));
        assert!(!ENABLED_SYMBOLS.contains(&"XAUUSD")); // Disabled
    }

    #[test]
    fn test_convert_symbol() {
        assert_eq!(convert_symbol_for_ibkr("EURUSD"), "EUR.USD");
        assert_eq!(convert_symbol_for_ibkr("GBPUSD"), "GBP.USD");
    }

    #[test]
    fn test_rsi_calculation() {
        // Create trending up candles
        let candles: Vec<Candle> = (0..20)
            .map(|i| Candle {
                timestamp: Utc::now(),
                open: 1.0 + i as f64 * 0.001,
                high: 1.0 + i as f64 * 0.001 + 0.0005,
                low: 1.0 + i as f64 * 0.001 - 0.0002,
                close: 1.0 + i as f64 * 0.001,
                volume: 1000.0,
            })
            .collect();

        let rsi = calculate_rsi(&candles, 14);
        assert!(rsi > 50.0); // Should be bullish
    }

    #[test]
    fn test_executor_creation() {
        let executor = ICTExecutor::new(dec!(10000), true);
        assert_eq!(executor.strategies.len(), 2); // EURUSD, GBPUSD
        assert!(executor.paper_trading);
    }
}
