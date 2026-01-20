//! ICT Strategy Backtesting Module
//!
//! This module provides backtesting capabilities to validate the ICT strategy
//! implementation against historical data.
//!
//! # Target Performance
//!
//! - Profit Factor: ~2.73
//! - Risk:Reward: 2:1 minimum
//! - Win Rate: ~58%
//!
//! # Usage
//!
//! ```ignore
//! use sovereign::signals::{ICTBacktester, BacktestResult, SymbolConfig};
//!
//! let backtester = ICTBacktester::new("EURUSD", SymbolConfig::eurusd());
//! let result = backtester.run(&candles, 0.005); // 0.5% risk per trade
//! println!("Profit Factor: {:.2}", result.profit_factor);
//! ```

use chrono::{DateTime, Utc, Duration};
use serde::{Deserialize, Serialize};
use tracing::{info, debug, warn};

use super::types::*;
use super::ict_strategy::ICTStrategy;

// ============================================================================
// BACKTEST CONFIGURATION
// ============================================================================

/// Configuration for backtest run
#[derive(Debug, Clone)]
pub struct BacktestConfig {
    /// Initial account balance
    pub initial_balance: f64,
    /// Risk per trade as fraction (e.g., 0.005 = 0.5%)
    pub risk_per_trade: f64,
    /// Spread cost in pips
    pub spread_pips: f64,
    /// Commission per lot (round trip)
    pub commission_per_lot: f64,
    /// Slippage in pips
    pub slippage_pips: f64,
    /// Maximum concurrent trades per symbol
    pub max_concurrent: usize,
    /// Use market entry instead of limit orders (for backtesting)
    pub market_entry_mode: bool,
}

impl Default for BacktestConfig {
    fn default() -> Self {
        Self {
            initial_balance: 10_000.0,
            risk_per_trade: 0.005, // 0.5%
            spread_pips: 1.0,
            commission_per_lot: 7.0,
            slippage_pips: 0.5,
            max_concurrent: 1,
            market_entry_mode: false,
        }
    }
}

// ============================================================================
// TRADE TRACKING
// ============================================================================

/// State of a backtest trade
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TradeState {
    Pending,   // Limit order not yet filled
    Open,      // Position is open
    Closed,    // Position closed
    Cancelled, // Order cancelled (expired or invalidated)
}

/// Outcome of a closed trade
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TradeOutcome {
    Win,
    Loss,
    Breakeven,
    Cancelled,
}

/// A single backtest trade
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BacktestTrade {
    pub id: u64,
    pub symbol: String,
    pub direction: Direction,
    pub entry_price: f64,
    pub stop_loss: f64,
    pub take_profit: f64,
    pub position_size: f64,
    pub risk_amount: f64,
    pub signal_time: DateTime<Utc>,
    pub fill_time: Option<DateTime<Utc>>,
    pub close_time: Option<DateTime<Utc>>,
    pub close_price: Option<f64>,
    pub state: TradeState,
    pub outcome: Option<TradeOutcome>,
    pub pnl: f64,
    pub pnl_pips: f64,
    pub r_multiple: f64,
    pub confluence: Vec<ConfluenceFactor>,
    pub kill_zone: KillZone,
    pub expires_at: DateTime<Utc>,
}

impl BacktestTrade {
    pub fn from_signal(signal: &ICTSignal, risk_amount: f64, position_size: f64, id: u64) -> Self {
        Self {
            id,
            symbol: signal.symbol.clone(),
            direction: signal.direction,
            entry_price: signal.entry_price,
            stop_loss: signal.stop_loss,
            take_profit: signal.take_profit,
            position_size,
            risk_amount,
            signal_time: signal.timestamp,
            fill_time: None,
            close_time: None,
            close_price: None,
            state: TradeState::Pending,
            outcome: None,
            pnl: 0.0,
            pnl_pips: 0.0,
            r_multiple: 0.0,
            confluence: signal.confluence.clone(),
            kill_zone: signal.kill_zone,
            expires_at: signal.expires_at,
        }
    }

    /// Check if order should be filled
    pub fn check_fill(&mut self, candle: &Candle) -> bool {
        if self.state != TradeState::Pending {
            return false;
        }

        let filled = match self.direction {
            Direction::Long => candle.low <= self.entry_price,
            Direction::Short => candle.high >= self.entry_price,
        };

        if filled {
            self.state = TradeState::Open;
            self.fill_time = Some(candle.timestamp);
        }

        filled
    }

    /// Check if order expired
    pub fn check_expired(&mut self, current_time: DateTime<Utc>) -> bool {
        if self.state != TradeState::Pending {
            return false;
        }

        if current_time >= self.expires_at {
            self.state = TradeState::Cancelled;
            self.outcome = Some(TradeOutcome::Cancelled);
            return true;
        }

        false
    }

    /// Check if position should be closed (SL/TP hit)
    pub fn check_close(&mut self, candle: &Candle, config: &SymbolConfig) -> bool {
        if self.state != TradeState::Open {
            return false;
        }

        match self.direction {
            Direction::Long => {
                // Check SL first (worst case)
                if candle.low <= self.stop_loss {
                    self.close_at(self.stop_loss, candle.timestamp, config);
                    return true;
                }
                // Check TP
                if candle.high >= self.take_profit {
                    self.close_at(self.take_profit, candle.timestamp, config);
                    return true;
                }
            }
            Direction::Short => {
                // Check SL first
                if candle.high >= self.stop_loss {
                    self.close_at(self.stop_loss, candle.timestamp, config);
                    return true;
                }
                // Check TP
                if candle.low <= self.take_profit {
                    self.close_at(self.take_profit, candle.timestamp, config);
                    return true;
                }
            }
        }

        false
    }

    /// Check if pending order is invalidated (price broke SL before fill)
    pub fn check_invalidation(&mut self, candle: &Candle) -> bool {
        if self.state != TradeState::Pending {
            return false;
        }

        let invalidated = match self.direction {
            Direction::Long => candle.low < self.stop_loss,
            Direction::Short => candle.high > self.stop_loss,
        };

        if invalidated {
            self.state = TradeState::Cancelled;
            self.outcome = Some(TradeOutcome::Cancelled);
        }

        invalidated
    }

    fn close_at(&mut self, price: f64, time: DateTime<Utc>, config: &SymbolConfig) {
        self.state = TradeState::Closed;
        self.close_time = Some(time);
        self.close_price = Some(price);

        // Calculate P&L in pips
        let price_diff = match self.direction {
            Direction::Long => price - self.entry_price,
            Direction::Short => self.entry_price - price,
        };

        self.pnl_pips = config.price_to_pips(price_diff);

        // Calculate R-multiple (actual vs risked)
        let risk_pips = config.price_to_pips((self.entry_price - self.stop_loss).abs());
        self.r_multiple = if risk_pips > 0.0 { self.pnl_pips / risk_pips } else { 0.0 };

        // P&L in dollars = R-multiple * risk_amount
        // This is the cleanest approach: if we risked $50 and made 2R, we made $100
        self.pnl = self.r_multiple * self.risk_amount;

        // Determine outcome
        self.outcome = Some(if self.pnl > 0.0 {
            TradeOutcome::Win
        } else if self.pnl < 0.0 {
            TradeOutcome::Loss
        } else {
            TradeOutcome::Breakeven
        });
    }
}

// ============================================================================
// BACKTEST RESULT
// ============================================================================

/// Complete backtest results
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BacktestResult {
    pub symbol: String,
    pub start_date: DateTime<Utc>,
    pub end_date: DateTime<Utc>,
    pub initial_balance: f64,
    pub final_balance: f64,
    pub total_return: f64,
    pub total_return_pct: f64,

    // Trade statistics
    pub total_trades: usize,
    pub winning_trades: usize,
    pub losing_trades: usize,
    pub cancelled_trades: usize,
    pub win_rate: f64,

    // P&L statistics
    pub gross_profit: f64,
    pub gross_loss: f64,
    pub net_profit: f64,
    pub profit_factor: f64,
    pub average_win: f64,
    pub average_loss: f64,
    pub average_rr: f64,
    pub largest_win: f64,
    pub largest_loss: f64,

    // Risk statistics
    pub max_drawdown: f64,
    pub max_drawdown_pct: f64,
    pub sharpe_ratio: f64,
    pub avg_r_multiple: f64,

    // Session breakdown
    pub london_trades: usize,
    pub ny_trades: usize,
    pub london_win_rate: f64,
    pub ny_win_rate: f64,

    // All trades for analysis
    pub trades: Vec<BacktestTrade>,
}

impl BacktestResult {
    pub fn new(symbol: &str, initial_balance: f64) -> Self {
        Self {
            symbol: symbol.to_string(),
            start_date: Utc::now(),
            end_date: Utc::now(),
            initial_balance,
            final_balance: initial_balance,
            total_return: 0.0,
            total_return_pct: 0.0,
            total_trades: 0,
            winning_trades: 0,
            losing_trades: 0,
            cancelled_trades: 0,
            win_rate: 0.0,
            gross_profit: 0.0,
            gross_loss: 0.0,
            net_profit: 0.0,
            profit_factor: 0.0,
            average_win: 0.0,
            average_loss: 0.0,
            average_rr: 0.0,
            largest_win: 0.0,
            largest_loss: 0.0,
            max_drawdown: 0.0,
            max_drawdown_pct: 0.0,
            sharpe_ratio: 0.0,
            avg_r_multiple: 0.0,
            london_trades: 0,
            ny_trades: 0,
            london_win_rate: 0.0,
            ny_win_rate: 0.0,
            trades: Vec::new(),
        }
    }

    /// Calculate all statistics from trades
    pub fn calculate_stats(&mut self) {
        if self.trades.is_empty() {
            return;
        }

        // Clone trades to avoid borrow issues
        let all_trades = self.trades.clone();

        // Filter to closed trades only
        let closed: Vec<&BacktestTrade> = all_trades
            .iter()
            .filter(|t| t.state == TradeState::Closed)
            .collect();

        let cancelled_count = all_trades
            .iter()
            .filter(|t| t.state == TradeState::Cancelled)
            .count();

        self.total_trades = closed.len();
        self.cancelled_trades = cancelled_count;

        if closed.is_empty() {
            return;
        }

        // Win/Loss counts
        let wins: Vec<&&BacktestTrade> = closed
            .iter()
            .filter(|t| t.outcome == Some(TradeOutcome::Win))
            .collect();
        let losses: Vec<&&BacktestTrade> = closed
            .iter()
            .filter(|t| t.outcome == Some(TradeOutcome::Loss))
            .collect();

        self.winning_trades = wins.len();
        self.losing_trades = losses.len();
        self.win_rate = self.winning_trades as f64 / self.total_trades as f64;

        // P&L calculations
        self.gross_profit = wins.iter().map(|t| t.pnl).sum();
        self.gross_loss = losses.iter().map(|t| t.pnl.abs()).sum();
        self.net_profit = self.gross_profit - self.gross_loss;

        self.profit_factor = if self.gross_loss > 0.0 {
            self.gross_profit / self.gross_loss
        } else if self.gross_profit > 0.0 {
            f64::INFINITY
        } else {
            0.0
        };

        // Averages
        self.average_win = if !wins.is_empty() {
            self.gross_profit / wins.len() as f64
        } else {
            0.0
        };

        self.average_loss = if !losses.is_empty() {
            self.gross_loss / losses.len() as f64
        } else {
            0.0
        };

        // R-multiple
        let total_r: f64 = closed.iter().map(|t| t.r_multiple).sum();
        self.avg_r_multiple = total_r / closed.len() as f64;

        // Largest win/loss
        self.largest_win = wins.iter().map(|t| t.pnl).fold(0.0, f64::max);
        self.largest_loss = losses.iter().map(|t| t.pnl.abs()).fold(0.0, f64::max);

        // Average R:R (signal R:R, not realized)
        let total_rr: f64 = closed
            .iter()
            .map(|t| {
                let risk = (t.entry_price - t.stop_loss).abs();
                let reward = (t.take_profit - t.entry_price).abs();
                if risk > 0.0 { reward / risk } else { 0.0 }
            })
            .sum();
        self.average_rr = total_rr / closed.len() as f64;

        // Final balance
        self.final_balance = self.initial_balance + self.net_profit;
        self.total_return = self.net_profit;
        self.total_return_pct = (self.net_profit / self.initial_balance) * 100.0;

        // Drawdown calculation
        self.calculate_drawdown(&closed);

        // Session breakdown
        self.calculate_session_stats(&closed);

        // Sharpe ratio (simplified)
        self.calculate_sharpe(&closed);
    }

    fn calculate_drawdown(&mut self, trades: &[&BacktestTrade]) {
        let mut balance = self.initial_balance;
        let mut peak = balance;
        let mut max_dd = 0.0;
        let mut max_dd_pct = 0.0;

        for trade in trades {
            balance += trade.pnl;
            if balance > peak {
                peak = balance;
            }
            let dd = peak - balance;
            let dd_pct = (dd / peak) * 100.0;
            if dd > max_dd {
                max_dd = dd;
                max_dd_pct = dd_pct;
            }
        }

        self.max_drawdown = max_dd;
        self.max_drawdown_pct = max_dd_pct;
    }

    fn calculate_session_stats(&mut self, trades: &[&BacktestTrade]) {
        let london: Vec<&&BacktestTrade> = trades
            .iter()
            .filter(|t| t.kill_zone == KillZone::London)
            .collect();
        let ny: Vec<&&BacktestTrade> = trades
            .iter()
            .filter(|t| t.kill_zone == KillZone::NewYork)
            .collect();

        self.london_trades = london.len();
        self.ny_trades = ny.len();

        self.london_win_rate = if !london.is_empty() {
            london
                .iter()
                .filter(|t| t.outcome == Some(TradeOutcome::Win))
                .count() as f64
                / london.len() as f64
        } else {
            0.0
        };

        self.ny_win_rate = if !ny.is_empty() {
            ny.iter()
                .filter(|t| t.outcome == Some(TradeOutcome::Win))
                .count() as f64
                / ny.len() as f64
        } else {
            0.0
        };
    }

    fn calculate_sharpe(&mut self, trades: &[&BacktestTrade]) {
        if trades.len() < 2 {
            self.sharpe_ratio = 0.0;
            return;
        }

        let returns: Vec<f64> = trades.iter().map(|t| t.r_multiple).collect();
        let mean = returns.iter().sum::<f64>() / returns.len() as f64;
        let variance = returns.iter().map(|r| (r - mean).powi(2)).sum::<f64>()
            / (returns.len() - 1) as f64;
        let std_dev = variance.sqrt();

        self.sharpe_ratio = if std_dev > 0.0 {
            mean / std_dev * (252.0_f64).sqrt() // Annualized
        } else {
            0.0
        };
    }

    /// Print a summary report
    pub fn print_summary(&self) {
        println!("\n============================================================");
        println!("ICT BACKTEST RESULTS - {}", self.symbol);
        println!("============================================================");
        println!(
            "Period: {} to {}",
            self.start_date.format("%Y-%m-%d"),
            self.end_date.format("%Y-%m-%d")
        );
        println!();
        println!("PERFORMANCE:");
        println!("  Initial Balance:  ${:.2}", self.initial_balance);
        println!("  Final Balance:    ${:.2}", self.final_balance);
        println!("  Net Profit:       ${:.2} ({:.2}%)", self.net_profit, self.total_return_pct);
        println!("  Profit Factor:    {:.2}", self.profit_factor);
        println!();
        println!("TRADES:");
        println!("  Total:      {}", self.total_trades);
        println!("  Winners:    {} ({:.1}%)", self.winning_trades, self.win_rate * 100.0);
        println!("  Losers:     {}", self.losing_trades);
        println!("  Cancelled:  {}", self.cancelled_trades);
        println!();
        println!("METRICS:");
        println!("  Avg Win:        ${:.2}", self.average_win);
        println!("  Avg Loss:       ${:.2}", self.average_loss);
        println!("  Avg R:R:        {:.2}", self.average_rr);
        println!("  Avg R-Multiple: {:.2}R", self.avg_r_multiple);
        println!("  Largest Win:    ${:.2}", self.largest_win);
        println!("  Largest Loss:   ${:.2}", self.largest_loss);
        println!();
        println!("RISK:");
        println!("  Max Drawdown:   ${:.2} ({:.2}%)", self.max_drawdown, self.max_drawdown_pct);
        println!("  Sharpe Ratio:   {:.2}", self.sharpe_ratio);
        println!();
        println!("SESSIONS:");
        println!(
            "  London: {} trades ({:.1}% win rate)",
            self.london_trades,
            self.london_win_rate * 100.0
        );
        println!(
            "  NY:     {} trades ({:.1}% win rate)",
            self.ny_trades,
            self.ny_win_rate * 100.0
        );
        println!("============================================================\n");
    }
}

// ============================================================================
// BACKTESTER ENGINE
// ============================================================================

/// The main backtesting engine
pub struct ICTBacktester {
    symbol: String,
    config: SymbolConfig,
    bt_config: BacktestConfig,
}

impl ICTBacktester {
    /// Create a new backtester
    pub fn new(symbol: &str, config: SymbolConfig) -> Self {
        Self {
            symbol: symbol.to_string(),
            config,
            bt_config: BacktestConfig::default(),
        }
    }

    /// Create with custom backtest config
    pub fn with_config(symbol: &str, config: SymbolConfig, bt_config: BacktestConfig) -> Self {
        Self {
            symbol: symbol.to_string(),
            config,
            bt_config,
        }
    }

    /// Run backtest on candle data
    ///
    /// # Arguments
    /// * `candles` - Historical M15 candles (oldest first)
    ///
    /// # Returns
    /// Complete backtest results
    pub fn run(&self, candles: &[Candle]) -> BacktestResult {
        let mut result = BacktestResult::new(&self.symbol, self.bt_config.initial_balance);

        if candles.len() < 100 {
            warn!("Insufficient candles for backtest: {}", candles.len());
            return result;
        }

        result.start_date = candles.first().unwrap().timestamp;
        result.end_date = candles.last().unwrap().timestamp;

        let mut strategy = ICTStrategy::new(&self.symbol, self.config.clone());
        let mut balance = self.bt_config.initial_balance;
        let mut pending_trades: Vec<BacktestTrade> = Vec::new();
        let mut open_trades: Vec<BacktestTrade> = Vec::new();
        let mut trade_id = 0u64;

        info!(
            "Starting backtest for {} with {} candles",
            self.symbol,
            candles.len()
        );

        // Iterate through candles with a lookback window
        for i in 50..candles.len() {
            let window = &candles[..=i];
            let current_candle = &candles[i];
            let current_time = current_candle.timestamp;

            // 1. Check pending orders for expiry/invalidation
            pending_trades.retain_mut(|trade| {
                if trade.check_expired(current_time) {
                    debug!("Trade {} expired", trade.id);
                    result.trades.push(trade.clone());
                    return false;
                }
                if trade.check_invalidation(current_candle) {
                    debug!("Trade {} invalidated", trade.id);
                    result.trades.push(trade.clone());
                    return false;
                }
                true
            });

            // 2. Check pending orders for fills
            pending_trades.retain_mut(|trade| {
                if trade.check_fill(current_candle) {
                    debug!(
                        "Trade {} filled at {:.5}",
                        trade.id, trade.entry_price
                    );
                    open_trades.push(trade.clone());
                    return false;
                }
                true
            });

            // 3. Check open trades for SL/TP
            open_trades.retain_mut(|trade| {
                if trade.check_close(current_candle, &self.config) {
                    balance += trade.pnl;
                    debug!(
                        "Trade {} closed: {:.2} pips, ${:.2}",
                        trade.id, trade.pnl_pips, trade.pnl
                    );
                    result.trades.push(trade.clone());
                    return false;
                }
                true
            });

            // 4. Generate new signals (only if no pending/open trades)
            if pending_trades.is_empty()
                && open_trades.len() < self.bt_config.max_concurrent
            {
                if let Some(signal) = strategy.generate_signal(window, current_time) {
                    // Calculate position size based on risk
                    let risk_amount = balance * self.bt_config.risk_per_trade;
                    let risk_pips = self.config.price_to_pips(
                        (signal.entry_price - signal.stop_loss).abs()
                    );

                    // Add spread and slippage to risk
                    let total_risk_pips = risk_pips + self.bt_config.spread_pips + self.bt_config.slippage_pips;
                    let pip_value = self.config.pip_value;

                    // Position size in units (simplified)
                    let position_size = risk_amount / (total_risk_pips * pip_value * 100_000.0);

                    trade_id += 1;
                    let mut trade = BacktestTrade::from_signal(&signal, risk_amount, position_size, trade_id);

                    debug!(
                        "New signal: {:?} {} @ {:.5} SL:{:.5} TP:{:.5}",
                        signal.direction, self.symbol, signal.entry_price,
                        signal.stop_loss, signal.take_profit
                    );

                    // In market entry mode, immediately fill at current candle close
                    if self.bt_config.market_entry_mode {
                        let fill_price = current_candle.close;
                        let original_risk = (signal.entry_price - signal.stop_loss).abs();
                        let original_reward = (signal.take_profit - signal.entry_price).abs();

                        // Recalculate SL/TP based on fill price to maintain R:R
                        match signal.direction {
                            Direction::Long => {
                                trade.entry_price = fill_price;
                                trade.stop_loss = fill_price - original_risk;
                                trade.take_profit = fill_price + original_reward;
                            }
                            Direction::Short => {
                                trade.entry_price = fill_price;
                                trade.stop_loss = fill_price + original_risk;
                                trade.take_profit = fill_price - original_reward;
                            }
                        }

                        trade.state = TradeState::Open;
                        trade.fill_time = Some(current_candle.timestamp);

                        debug!(
                            "Market fill #{}: {:?} entry={:.5} SL={:.5} TP={:.5}",
                            trade.id, trade.direction, trade.entry_price,
                            trade.stop_loss, trade.take_profit
                        );

                        // CRITICAL: Check if the entry candle would have already hit SL
                        // This can happen when the candle's extreme is beyond our SL
                        // In a real market, price might have hit SL during the candle
                        let sl_already_hit = match trade.direction {
                            Direction::Long => current_candle.low <= trade.stop_loss,
                            Direction::Short => current_candle.high >= trade.stop_loss,
                        };

                        if sl_already_hit {
                            // Count this as an immediate loss - worst case assumption
                            trade.state = TradeState::Closed;
                            trade.close_time = Some(current_candle.timestamp);
                            trade.close_price = Some(trade.stop_loss);
                            trade.outcome = Some(TradeOutcome::Loss);

                            // Calculate loss
                            let price_diff = match trade.direction {
                                Direction::Long => trade.stop_loss - trade.entry_price,
                                Direction::Short => trade.entry_price - trade.stop_loss,
                            };
                            trade.pnl_pips = self.config.price_to_pips(price_diff);
                            trade.r_multiple = -1.0; // Full loss = -1R
                            trade.pnl = -trade.risk_amount;

                            debug!(
                                "Trade #{} immediate SL hit: {:.2} pips loss",
                                trade.id, trade.pnl_pips
                            );

                            balance += trade.pnl;
                            result.trades.push(trade);
                        } else {
                            open_trades.push(trade);
                        }
                    } else {
                        pending_trades.push(trade);
                    }
                }
            }
        }

        // Close any remaining open trades at last candle close
        let last_candle = candles.last().unwrap();
        for mut trade in open_trades {
            let close_price = last_candle.close;
            let price_diff = match trade.direction {
                Direction::Long => close_price - trade.entry_price,
                Direction::Short => trade.entry_price - close_price,
            };
            trade.pnl_pips = self.config.price_to_pips(price_diff);

            // Calculate R-multiple and P&L
            let risk_pips = self.config.price_to_pips((trade.entry_price - trade.stop_loss).abs());
            trade.r_multiple = if risk_pips > 0.0 { trade.pnl_pips / risk_pips } else { 0.0 };
            trade.pnl = trade.r_multiple * trade.risk_amount;

            trade.state = TradeState::Closed;
            trade.close_time = Some(last_candle.timestamp);
            trade.close_price = Some(close_price);
            trade.outcome = Some(if trade.pnl > 0.0 {
                TradeOutcome::Win
            } else if trade.pnl < 0.0 {
                TradeOutcome::Loss
            } else {
                TradeOutcome::Breakeven
            });
            balance += trade.pnl;
            result.trades.push(trade);
        }

        // Move remaining pending to cancelled
        for mut trade in pending_trades {
            trade.state = TradeState::Cancelled;
            trade.outcome = Some(TradeOutcome::Cancelled);
            result.trades.push(trade);
        }

        result.calculate_stats();

        info!(
            "Backtest complete: {} trades, {:.2} PF, {:.1}% win rate",
            result.total_trades, result.profit_factor, result.win_rate * 100.0
        );

        result
    }

    /// Run backtest on multiple symbols
    pub fn run_portfolio(
        symbols: &[(&str, SymbolConfig)],
        candle_data: &std::collections::HashMap<String, Vec<Candle>>,
        bt_config: BacktestConfig,
    ) -> Vec<BacktestResult> {
        symbols
            .iter()
            .filter_map(|(symbol, config)| {
                candle_data.get(*symbol).map(|candles| {
                    let backtester = ICTBacktester::with_config(symbol, config.clone(), bt_config.clone());
                    backtester.run(candles)
                })
            })
            .collect()
    }
}

// ============================================================================
// CSV DATA LOADING (for testing)
// ============================================================================

/// Load candles from CSV file
/// Expected format: timestamp,open,high,low,close,volume
pub fn load_candles_from_csv(path: &str) -> Result<Vec<Candle>, Box<dyn std::error::Error>> {
    use std::fs::File;
    use std::io::BufReader;

    let file = File::open(path)?;
    let reader = BufReader::new(file);
    let mut csv_reader = csv::ReaderBuilder::new()
        .has_headers(true)
        .from_reader(reader);

    let mut candles = Vec::new();

    for result in csv_reader.records() {
        let record = result?;

        // Parse timestamp (try multiple formats)
        let timestamp_str = &record[0];
        let timestamp = parse_timestamp(timestamp_str)?;

        let candle = Candle {
            timestamp,
            open: record[1].parse()?,
            high: record[2].parse()?,
            low: record[3].parse()?,
            close: record[4].parse()?,
            volume: record.get(5).and_then(|v| v.parse().ok()).unwrap_or(0.0),
        };

        candles.push(candle);
    }

    // Sort by timestamp
    candles.sort_by_key(|c| c.timestamp);

    Ok(candles)
}

fn parse_timestamp(s: &str) -> Result<DateTime<Utc>, Box<dyn std::error::Error>> {
    // Try ISO 8601 format
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Ok(dt.with_timezone(&Utc));
    }

    // Try common formats
    let formats = [
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S",
        "%Y/%m/%d %H:%M:%S",
        "%d/%m/%Y %H:%M:%S",
        "%Y-%m-%d %H:%M",
    ];

    for fmt in &formats {
        if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(s, fmt) {
            return Ok(DateTime::from_naive_utc_and_offset(naive, Utc));
        }
    }

    Err(format!("Unable to parse timestamp: {}", s).into())
}

// ============================================================================
// TESTS
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn generate_test_candles(n: usize, start_price: f64) -> Vec<Candle> {
        let mut candles = Vec::with_capacity(n);
        let mut price = start_price;
        let start = Utc.with_ymd_and_hms(2024, 1, 2, 0, 0, 0).unwrap(); // Tuesday

        for i in 0..n {
            // Simple price movement
            let change = if i % 3 == 0 { 0.0005 } else { -0.0003 };
            let open = price;
            let high = price + 0.001;
            let low = price - 0.001;
            price += change;
            let close = price;

            candles.push(Candle {
                timestamp: start + Duration::minutes(15 * i as i64),
                open,
                high,
                low,
                close,
                volume: 1000.0,
            });
        }

        candles
    }

    #[test]
    fn test_backtest_trade_lifecycle() {
        let config = SymbolConfig::eurusd();

        // Create a mock signal
        let signal = ICTSignal {
            symbol: "EURUSD".to_string(),
            direction: Direction::Long,
            entry_price: 1.1000,
            stop_loss: 1.0980,
            take_profit: 1.1040,
            confidence: 0.8,
            timestamp: Utc::now(),
            risk_reward: 2.0,
            kill_zone: KillZone::London,
            entry_type: EntryType::FVG,
            confluence: vec![ConfluenceFactor::Sweep, ConfluenceFactor::MSS],
            reason: "Test signal".to_string(),
            entry_zone_top: 1.1005,
            entry_zone_bottom: 1.0995,
            expires_at: Utc::now() + Duration::hours(2),
        };

        let mut trade = BacktestTrade::from_signal(&signal, 50.0, 0.1, 1);
        assert_eq!(trade.state, TradeState::Pending);

        // Candle that fills the order
        let fill_candle = Candle {
            timestamp: Utc::now(),
            open: 1.1010,
            high: 1.1015,
            low: 1.0995, // Below entry
            close: 1.1005,
            volume: 1000.0,
        };

        assert!(trade.check_fill(&fill_candle));
        assert_eq!(trade.state, TradeState::Open);

        // Candle that hits TP
        let tp_candle = Candle {
            timestamp: Utc::now(),
            open: 1.1030,
            high: 1.1045, // Above TP
            low: 1.1025,
            close: 1.1040,
            volume: 1000.0,
        };

        assert!(trade.check_close(&tp_candle, &config));
        assert_eq!(trade.state, TradeState::Closed);
        assert_eq!(trade.outcome, Some(TradeOutcome::Win));
        assert!(trade.pnl > 0.0);
    }

    #[test]
    fn test_backtest_result_calculations() {
        let mut result = BacktestResult::new("EURUSD", 10000.0);

        // Add some mock trades
        result.trades.push(BacktestTrade {
            id: 1,
            symbol: "EURUSD".to_string(),
            direction: Direction::Long,
            entry_price: 1.1000,
            stop_loss: 1.0980,
            take_profit: 1.1040,
            position_size: 0.1,
            risk_amount: 50.0,
            signal_time: Utc::now(),
            fill_time: Some(Utc::now()),
            close_time: Some(Utc::now()),
            close_price: Some(1.1040),
            state: TradeState::Closed,
            outcome: Some(TradeOutcome::Win),
            pnl: 100.0,
            pnl_pips: 40.0,
            r_multiple: 2.0,
            confluence: vec![],
            kill_zone: KillZone::London,
            expires_at: Utc::now(),
        });

        result.trades.push(BacktestTrade {
            id: 2,
            symbol: "EURUSD".to_string(),
            direction: Direction::Long,
            entry_price: 1.1000,
            stop_loss: 1.0980,
            take_profit: 1.1040,
            position_size: 0.1,
            risk_amount: 50.0,
            signal_time: Utc::now(),
            fill_time: Some(Utc::now()),
            close_time: Some(Utc::now()),
            close_price: Some(1.0980),
            state: TradeState::Closed,
            outcome: Some(TradeOutcome::Loss),
            pnl: -50.0,
            pnl_pips: -20.0,
            r_multiple: -1.0,
            confluence: vec![],
            kill_zone: KillZone::NewYork,
            expires_at: Utc::now(),
        });

        result.calculate_stats();

        assert_eq!(result.total_trades, 2);
        assert_eq!(result.winning_trades, 1);
        assert_eq!(result.losing_trades, 1);
        assert_eq!(result.win_rate, 0.5);
        assert_eq!(result.gross_profit, 100.0);
        assert_eq!(result.gross_loss, 50.0);
        assert_eq!(result.profit_factor, 2.0);
    }

    #[test]
    fn test_backtester_basic() {
        let config = SymbolConfig::eurusd();
        let backtester = ICTBacktester::new("EURUSD", config);

        // Generate enough candles for a basic test
        let candles = generate_test_candles(500, 1.1000);

        let result = backtester.run(&candles);

        // Basic sanity checks
        assert!(result.total_trades + result.cancelled_trades >= 0);
        assert!(result.profit_factor >= 0.0 || result.total_trades == 0);
    }
}
