//! ICT Strategy Backtester Binary
//!
//! Validates the ICT + TJR strategy implementation against historical data.
//!
//! # Usage
//!
//! ```bash
//! # Run with CSV data
//! cargo run --bin backtest_ict -- --symbol EURUSD --data data/eurusd_m15.csv
//!
//! # Run with synthetic data (for testing)
//! cargo run --bin backtest_ict -- --symbol EURUSD --synthetic
//! ```

use std::path::PathBuf;

use chrono::{DateTime, Duration, TimeZone, Utc, Datelike, Timelike};
use clap::Parser;
use tracing::{info, Level};
use tracing_subscriber::FmtSubscriber;

use sovereign::signals::{
    backtest::{ICTBacktester, BacktestConfig, load_candles_from_csv, TradeOutcome},
    types::{Candle, SymbolConfig},
};

#[derive(Parser, Debug)]
#[command(author, version, about = "ICT Strategy Backtester")]
struct Args {
    /// Symbol to backtest
    #[arg(short, long, default_value = "EURUSD")]
    symbol: String,

    /// Path to CSV data file
    #[arg(short, long)]
    data: Option<PathBuf>,

    /// Use synthetic data for testing
    #[arg(long)]
    synthetic: bool,

    /// Number of synthetic candles
    #[arg(long, default_value = "5000")]
    candles: usize,

    /// Initial balance
    #[arg(long, default_value = "10000")]
    balance: f64,

    /// Risk per trade (as percentage, e.g., 0.5 for 0.5%)
    #[arg(long, default_value = "0.5")]
    risk: f64,

    /// Use market entry (fill at signal, not limit order)
    #[arg(long)]
    market_entry: bool,

    /// Verbose output
    #[arg(short, long)]
    verbose: bool,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();

    // Setup logging
    let level = if args.verbose { Level::DEBUG } else { Level::INFO };
    let subscriber = FmtSubscriber::builder()
        .with_max_level(level)
        .with_target(false)
        .finish();
    tracing::subscriber::set_global_default(subscriber)?;

    info!("ICT Strategy Backtester v1.0");
    info!("Symbol: {}", args.symbol);

    // Load or generate candles
    let candles = if let Some(path) = args.data {
        info!("Loading data from: {:?}", path);
        load_candles_from_csv(path.to_str().unwrap())?
    } else if args.synthetic {
        info!("Generating {} synthetic candles", args.candles);
        generate_realistic_candles(&args.symbol, args.candles)
    } else {
        info!("No data provided, using synthetic data");
        generate_realistic_candles(&args.symbol, args.candles)
    };

    info!("Loaded {} candles", candles.len());
    if let (Some(first), Some(last)) = (candles.first(), candles.last()) {
        info!(
            "Period: {} to {}",
            first.timestamp.format("%Y-%m-%d %H:%M"),
            last.timestamp.format("%Y-%m-%d %H:%M")
        );
    }

    // Setup backtest config
    let config = SymbolConfig::for_symbol(&args.symbol);
    let bt_config = BacktestConfig {
        initial_balance: args.balance,
        risk_per_trade: args.risk / 100.0,
        spread_pips: config.spread_pips,
        commission_per_lot: 7.0,
        slippage_pips: 0.5,
        max_concurrent: 1,
        market_entry_mode: args.market_entry,
    };

    if args.market_entry {
        info!("Mode: MARKET ENTRY (fill at signal)");
    } else {
        info!("Mode: LIMIT ORDER (wait for fill)");
    }

    info!("Initial Balance: ${:.2}", bt_config.initial_balance);
    info!("Risk per Trade: {:.2}%", bt_config.risk_per_trade * 100.0);

    // Run backtest
    let backtester = ICTBacktester::with_config(&args.symbol, config, bt_config);
    let result = backtester.run(&candles);

    // Print results
    println!();
    println!("═══════════════════════════════════════════════════════════════");
    println!("                    ICT BACKTEST RESULTS");
    println!("═══════════════════════════════════════════════════════════════");
    println!("Symbol:           {}", result.symbol);
    println!(
        "Period:           {} to {}",
        result.start_date.format("%Y-%m-%d"),
        result.end_date.format("%Y-%m-%d")
    );
    println!();
    println!("─── PERFORMANCE ───────────────────────────────────────────────");
    println!("Initial Balance:  ${:>12.2}", result.initial_balance);
    println!("Final Balance:    ${:>12.2}", result.final_balance);
    println!(
        "Net Profit:       ${:>12.2} ({:>+.2}%)",
        result.net_profit, result.total_return_pct
    );
    println!("Profit Factor:    {:>14.2}", result.profit_factor);
    println!();
    println!("─── TRADES ────────────────────────────────────────────────────");
    println!("Total Trades:     {:>14}", result.total_trades);
    println!(
        "Winners:          {:>14} ({:.1}%)",
        result.winning_trades,
        result.win_rate * 100.0
    );
    println!("Losers:           {:>14}", result.losing_trades);
    println!("Cancelled:        {:>14}", result.cancelled_trades);
    println!();
    println!("─── METRICS ───────────────────────────────────────────────────");
    println!("Average Win:      ${:>12.2}", result.average_win);
    println!("Average Loss:     ${:>12.2}", result.average_loss);
    println!("Average R:R:      {:>14.2}", result.average_rr);
    println!("Avg R-Multiple:   {:>13.2}R", result.avg_r_multiple);
    println!("Largest Win:      ${:>12.2}", result.largest_win);
    println!("Largest Loss:     ${:>12.2}", result.largest_loss);
    println!();
    println!("─── RISK ──────────────────────────────────────────────────────");
    println!(
        "Max Drawdown:     ${:>12.2} ({:.2}%)",
        result.max_drawdown, result.max_drawdown_pct
    );
    println!("Sharpe Ratio:     {:>14.2}", result.sharpe_ratio);
    println!();
    println!("─── SESSIONS ──────────────────────────────────────────────────");
    println!(
        "London:           {:>6} trades ({:.1}% win rate)",
        result.london_trades,
        result.london_win_rate * 100.0
    );
    println!(
        "New York:         {:>6} trades ({:.1}% win rate)",
        result.ny_trades,
        result.ny_win_rate * 100.0
    );
    println!("═══════════════════════════════════════════════════════════════");

    // Validation check
    println!();
    if result.profit_factor >= 2.5 {
        println!("✓ PASS: Profit Factor {:.2} >= 2.5 target", result.profit_factor);
    } else if result.profit_factor >= 2.0 {
        println!("~ CLOSE: Profit Factor {:.2} approaching 2.73 target", result.profit_factor);
    } else if result.total_trades == 0 {
        println!("○ NO TRADES: Strategy did not generate signals (check data quality)");
    } else {
        println!("✗ BELOW TARGET: Profit Factor {:.2} < 2.5", result.profit_factor);
    }

    // Print sample trades if verbose
    if args.verbose && !result.trades.is_empty() {
        println!();
        println!("─── SAMPLE TRADES (first 10) ──────────────────────────────────");
        for trade in result.trades.iter().take(10) {
            println!(
                "  #{}: {:?} @ {:.5} → {:.2} pips ({:?})",
                trade.id,
                trade.direction,
                trade.entry_price,
                trade.pnl_pips,
                trade.outcome.unwrap_or(TradeOutcome::Cancelled)
            );
        }
    }

    Ok(())
}

/// Generate realistic synthetic candles with ICT-like patterns
fn generate_realistic_candles(symbol: &str, count: usize) -> Vec<Candle> {
    use rand::Rng;

    let _config = SymbolConfig::for_symbol(symbol);
    let mut rng = rand::thread_rng();
    let mut candles: Vec<Candle> = Vec::with_capacity(count);

    // Starting price based on symbol
    let mut price = match symbol.to_uppercase().as_str() {
        s if s.contains("EURUSD") => 1.0850,
        s if s.contains("GBPUSD") => 1.2650,
        s if s.contains("XAUUSD") || s.contains("GOLD") => 2050.0,
        _ => 1.0000,
    };

    // Volatility based on symbol
    let base_volatility = match symbol.to_uppercase().as_str() {
        s if s.contains("XAUUSD") || s.contains("GOLD") => 2.0,
        s if s.contains("GBPUSD") => 0.0008,
        _ => 0.0006,
    };

    // Start from a Monday
    let mut current_time = Utc.with_ymd_and_hms(2024, 1, 1, 0, 0, 0).unwrap();

    // Track session state for realistic patterns
    let mut session_trend: f64 = 0.0;
    let mut session_candle_count = 0;

    for i in 0..count {
        // Skip weekends
        while current_time.weekday() == chrono::Weekday::Sat
            || current_time.weekday() == chrono::Weekday::Sun
        {
            current_time = current_time + Duration::days(1);
            current_time = current_time.with_hour(0).unwrap().with_minute(0).unwrap();
        }

        let hour = current_time.hour();

        // Session-based behavior
        let in_asian = hour < 5;
        let in_london = hour >= 8 && hour < 10;
        let in_ny = hour >= 14 && hour < 17;

        // Reset session trend at session boundaries
        if hour == 0 || hour == 8 || hour == 14 {
            if session_candle_count > 0 {
                // 60% chance to reverse at session open (manipulation)
                session_trend = if rng.gen_bool(0.6) {
                    -session_trend.signum()
                } else {
                    session_trend
                };
            } else {
                session_trend = if rng.gen_bool(0.5) { 1.0 } else { -1.0 };
            }
            session_candle_count = 0;
        }

        // Volatility multiplier by session
        let session_volatility = if in_london || in_ny {
            base_volatility * 1.5
        } else if in_asian {
            base_volatility * 0.7
        } else {
            base_volatility * 0.9
        };

        // Generate candle
        let volatility = session_volatility * (0.5 + rng.gen::<f64>());

        // Trend component
        let trend_bias = session_trend * 0.3;
        let random_move: f64 = rng.gen_range(-1.0..1.0);
        let direction = (trend_bias + random_move * 0.7).signum();

        // Body size
        let body = volatility * rng.gen_range(0.3..1.0) * direction;

        // Wicks
        let upper_wick = volatility * rng.gen_range(0.0..0.5);
        let lower_wick = volatility * rng.gen_range(0.0..0.5);

        let open = price;
        let close = price + body;
        let high = open.max(close) + upper_wick;
        let low = open.min(close) - lower_wick;

        // Occasionally create FVG-like patterns
        if rng.gen_bool(0.05) && candles.len() >= 2 {
            // Create a gap by adjusting
            let gap_size = volatility * 2.0;
            if direction > 0.0 {
                // Bullish gap - set low above previous high
                let prev_high = candles.last().unwrap().high;
                let new_low = prev_high + gap_size * 0.5;
                let new_close = new_low + gap_size;
                let new_high = new_close + volatility * 0.3;

                candles.push(Candle {
                    timestamp: current_time,
                    open: new_low + volatility * 0.1,
                    high: new_high,
                    low: new_low,
                    close: new_close,
                    volume: 1000.0 + rng.gen_range(0.0..500.0),
                });

                price = new_close;
                current_time = current_time + Duration::minutes(15);
                session_candle_count += 1;
                continue;
            }
        }

        // Occasionally create sweep patterns
        if rng.gen_bool(0.03) && candles.len() >= 10 {
            // Find recent swing high/low
            let recent = &candles[candles.len() - 10..];
            let recent_high = recent.iter().map(|c| c.high).fold(f64::NEG_INFINITY, f64::max);
            let recent_low = recent.iter().map(|c| c.low).fold(f64::INFINITY, f64::min);

            if rng.gen_bool(0.5) {
                // Sweep high, close lower (bearish sweep)
                let sweep_high = recent_high + volatility * 0.5;
                let sweep_close = recent_high - volatility * 0.3;

                candles.push(Candle {
                    timestamp: current_time,
                    open: recent_high - volatility * 0.1,
                    high: sweep_high,
                    low: sweep_close - volatility * 0.2,
                    close: sweep_close,
                    volume: 1500.0 + rng.gen_range(0.0..500.0),
                });

                price = sweep_close;
                session_trend = -1.0; // Flip to bearish
            } else {
                // Sweep low, close higher (bullish sweep)
                let sweep_low = recent_low - volatility * 0.5;
                let sweep_close = recent_low + volatility * 0.3;

                candles.push(Candle {
                    timestamp: current_time,
                    open: recent_low + volatility * 0.1,
                    high: sweep_close + volatility * 0.2,
                    low: sweep_low,
                    close: sweep_close,
                    volume: 1500.0 + rng.gen_range(0.0..500.0),
                });

                price = sweep_close;
                session_trend = 1.0; // Flip to bullish
            }

            current_time = current_time + Duration::minutes(15);
            session_candle_count += 1;
            continue;
        }

        candles.push(Candle {
            timestamp: current_time,
            open,
            high,
            low,
            close,
            volume: 1000.0 + rng.gen_range(0.0..500.0),
        });

        price = close;
        current_time = current_time + Duration::minutes(15);
        session_candle_count += 1;
    }

    candles
}
