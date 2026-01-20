//! ICT + TJR Smart Money Concepts Signal Module
//!
//! This module implements the complete ICT (Inner Circle Trader) + TJR strategy
//! that produced 2.73 PF in backtesting. It is purely deterministic with no LLM
//! involvement in signal generation.
//!
//! # Core Components
//!
//! - **Liquidity Sweeps**: BSL (Buy-Side) and SSL (Sell-Side) detection
//! - **Market Structure**: BOS, CHoCH, and MSS identification
//! - **Fair Value Gaps**: 3-candle imbalance zones for entries
//! - **Kill Zones**: London (08:00-10:00 UTC) and NY (14:30-16:30 UTC)
//! - **Premium/Discount**: Zone validation for entry alignment
//!
//! # Usage
//!
//! ```ignore
//! use sovereign::signals::{ICTStrategy, ICTSignal, Candle};
//!
//! let strategy = ICTStrategy::new("EURUSD", SymbolConfig::default_forex());
//! let signal = strategy.generate_signal(&candles, timestamp);
//! ```

pub mod types;
pub mod ict_strategy;
pub mod backtest;
pub mod integration;

pub use types::*;
pub use ict_strategy::ICTStrategy;
pub use backtest::{ICTBacktester, BacktestResult};
pub use integration::{ICTExecutor, ExecutedTrade, PositionSize};
