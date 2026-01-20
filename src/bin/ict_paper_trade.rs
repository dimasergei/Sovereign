//! ICT Strategy Paper Trading Binary
//!
//! Runs the ICT signal generator against live market data in paper trading mode.
//!
//! # Usage
//!
//! ```bash
//! # Run with TWS paper trading (port 7497) - REAL IBKR DATA
//! cargo run --bin ict_paper_trade -- --tws --account-id DUN286302
//!
//! # Run with IBKR Client Portal Gateway (port 5000)
//! cargo run --bin ict_paper_trade -- --ibkr --gateway-url https://localhost:5000
//!
//! # Run in simulation mode (no broker connection)
//! cargo run --bin ict_paper_trade -- --simulate
//!
//! # Run with LLM approval enabled
//! cargo run --bin ict_paper_trade -- --simulate --llm
//! ```

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::Result;
use chrono::{DateTime, Timelike, Utc};
use clap::Parser;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use tokio::time::sleep;
use tokio::signal;
use tracing::{info, warn, error, debug, Level};
use tracing_subscriber::FmtSubscriber;

use sovereign::broker::ibkr::IbkrBroker;
use sovereign::broker::tws::{TwsBroker, Contract};
use sovereign::core::llm::LlmClient;
use sovereign::signals::{
    ICTExecutor, Candle, SymbolConfig, KillZoneSchedule,
};

#[derive(Parser, Debug)]
#[command(author, version, about = "ICT Strategy Paper Trading")]
struct Args {
    /// Connect to TWS (Trader Workstation) - port 7497 for paper trading
    #[arg(long)]
    tws: bool,

    /// Connect to IBKR Client Portal Gateway (port 5000)
    #[arg(long)]
    ibkr: bool,

    /// Run in simulation mode (generate synthetic data)
    #[arg(long)]
    simulate: bool,

    /// Enable LLM approval for signals
    #[arg(long)]
    llm: bool,

    /// Initial account equity for position sizing
    #[arg(long, default_value = "10000")]
    equity: f64,

    /// TWS host
    #[arg(long, default_value = "127.0.0.1")]
    tws_host: String,

    /// TWS port (7497 for paper, 7496 for live)
    #[arg(long, default_value = "7497")]
    tws_port: u16,

    /// TWS client ID (unique per connection)
    #[arg(long, default_value = "1")]
    client_id: i32,

    /// IBKR gateway URL (for --ibkr mode)
    #[arg(long, default_value = "https://localhost:5000")]
    gateway_url: String,

    /// IBKR account ID
    #[arg(long, default_value = "")]
    account_id: String,

    /// Poll interval in seconds
    #[arg(long, default_value = "60")]
    poll_interval: u64,

    /// Verbose logging
    #[arg(short, long)]
    verbose: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();

    // Setup logging
    let level = if args.verbose { Level::DEBUG } else { Level::INFO };
    let subscriber = FmtSubscriber::builder()
        .with_max_level(level)
        .with_target(false)
        .finish();
    tracing::subscriber::set_global_default(subscriber)?;

    info!("ICT Paper Trading System v1.0");
    info!("Mode: {}", if args.simulate { "SIMULATION" } else { "LIVE DATA" });
    info!("LLM Approval: {}", if args.llm { "ENABLED" } else { "DISABLED" });
    info!("Symbols: {:?}", ICTExecutor::enabled_symbols());

    // Create executor
    let equity = Decimal::from_f64_retain(args.equity).unwrap_or(dec!(10000));
    let mut executor = ICTExecutor::new(equity, true); // Paper trading = true

    // Add LLM if requested
    if args.llm {
        info!("Connecting to Ollama LLM...");
        let llm = LlmClient::new();
        executor = executor.with_llm(llm);
    }

    // TWS broker for real market data (native socket API - port 7497 paper, 7496 live)
    let mut tws_broker: Option<Arc<TwsBroker>> = None;

    if args.tws {
        info!("Connecting to TWS at {}:{}...", args.tws_host, args.tws_port);
        let broker = TwsBroker::new(
            args.tws_host.clone(),
            args.tws_port,
            args.client_id,
            args.account_id.clone(),
        );

        match broker.connect().await {
            Ok(()) => {
                info!("Connected to TWS successfully");

                // Fetch account summary to verify connection
                match broker.get_account_summary().await {
                    Ok(summary) => {
                        println!();
                        println!("══════════════════════════════════════════════════════");
                        println!("  TWS ACCOUNT CONNECTED");
                        println!("══════════════════════════════════════════════════════");
                        println!("  Account:        {}", summary.account_id);
                        println!("  Net Liquidation:${:.2}", summary.net_liquidation);
                        println!("  Available Funds:${:.2}", summary.available_funds);
                        println!("  Buying Power:   ${:.2}", summary.buying_power);
                        println!("  Total Cash:     ${:.2}", summary.total_cash);
                        println!("══════════════════════════════════════════════════════");
                        println!();

                        // Update equity from actual account if not overridden
                        if args.equity == 10000.0 && summary.net_liquidation > 0.0 {
                            let actual_equity = Decimal::from_f64_retain(summary.net_liquidation)
                                .unwrap_or(dec!(10000));
                            executor = ICTExecutor::new(actual_equity, true);
                            if args.llm {
                                let llm = LlmClient::new();
                                executor = executor.with_llm(llm);
                            }
                            info!("Using actual account equity: ${:.2}", summary.net_liquidation);
                        }

                        // Store broker for real data fetching
                        tws_broker = Some(Arc::new(broker));
                        info!("TWS connection verified - REAL MARKET DATA mode active");
                    }
                    Err(e) => {
                        error!("Failed to get account summary: {}", e);
                        if !args.simulate {
                            return Err(e);
                        }
                        warn!("Falling back to simulation mode");
                    }
                }
            }
            Err(e) => {
                error!("Failed to connect to TWS: {}", e);
                if !args.simulate {
                    return Err(e);
                }
                warn!("Falling back to simulation mode");
            }
        }
    }

    // Add IBKR Client Portal Gateway if requested (REST API - port 5000)
    if args.ibkr {
        info!("Connecting to IBKR gateway at {}...", args.gateway_url);
        match IbkrBroker::new(args.gateway_url.clone(), args.account_id.clone()) {
            Ok(broker) => {
                // Verify connection
                match broker.get_account().await {
                    Ok(summary) => {
                        info!("Connected to IBKR");
                        if let Some(funds) = summary.available_funds {
                            info!("Available funds: ${:.2}", funds.amount);
                        }
                        if let Some(nlv) = summary.net_liquidation {
                            info!("Net liquidation: ${:.2}", nlv.amount);
                        }
                        executor = executor.with_broker(broker);
                    }
                    Err(e) => {
                        error!("Failed to connect to IBKR: {}", e);
                        if !args.simulate {
                            return Err(e);
                        }
                        warn!("Falling back to simulation mode");
                    }
                }
            }
            Err(e) => {
                error!("Failed to create IBKR client: {}", e);
                if !args.simulate {
                    return Err(e);
                }
                warn!("Falling back to simulation mode");
            }
        }
    }

    // Candle buffers per symbol (last 100 candles)
    let mut candle_buffers: HashMap<String, Vec<Candle>> = HashMap::new();
    for symbol in ICTExecutor::enabled_symbols() {
        candle_buffers.insert(symbol.to_string(), Vec::with_capacity(100));
    }

    // Trading state
    let mut last_candle_time: HashMap<String, DateTime<Utc>> = HashMap::new();
    let mut trade_count = 0u32;

    info!("Starting paper trading loop (poll every {}s)...", args.poll_interval);
    info!("Press Ctrl+C to stop (state will be saved)");
    info!("State file: ./state/ict_state.json");
    println!();

    // Set up Ctrl+C handler
    let shutdown_flag = Arc::new(AtomicBool::new(false));
    let shutdown_clone = shutdown_flag.clone();
    tokio::spawn(async move {
        signal::ctrl_c().await.expect("Failed to listen for Ctrl+C");
        info!("Shutdown signal received...");
        shutdown_clone.store(true, Ordering::SeqCst);
    });

    loop {
        // Check for shutdown
        if shutdown_flag.load(Ordering::SeqCst) {
            info!("Shutting down gracefully...");
            if let Err(e) = executor.save_state() {
                error!("Failed to save state on shutdown: {}", e);
            } else {
                info!("State saved successfully");
            }
            break;
        }

        let now = Utc::now();

        // Check if in tradeable kill zone
        let (can_trade, kill_zone) = KillZoneSchedule::can_trade(&now);

        if can_trade {
            info!(
                "[{:02}:{:02}] {:?} Kill Zone - Checking for signals...",
                now.hour(), now.minute(), kill_zone
            );

            // Process each symbol
            for symbol in ICTExecutor::enabled_symbols() {
                // Get candle data - prefer real IBKR data, fall back to simulation
                let candles = if args.simulate {
                    // Explicit simulation mode
                    generate_simulation_candles(symbol, now)
                } else if let Some(ref broker) = tws_broker {
                    // TWS mode: fetch real M15 bars from IBKR
                    match fetch_ibkr_candles(broker, symbol).await {
                        Ok(real_candles) => {
                            if real_candles.is_empty() {
                                warn!("  {} - No data from IBKR, using simulation", symbol);
                                generate_simulation_candles(symbol, now)
                            } else {
                                debug!("  {} - Fetched {} real candles from IBKR", symbol, real_candles.len());
                                real_candles
                            }
                        }
                        Err(e) => {
                            warn!("  {} - IBKR fetch failed: {}, using simulation", symbol, e);
                            generate_simulation_candles(symbol, now)
                        }
                    }
                } else {
                    // No broker connected - simulation mode
                    generate_simulation_candles(symbol, now)
                };

                // Update buffer with fetched candles
                let buffer = candle_buffers.get_mut(*symbol).unwrap();

                if buffer.is_empty() && !candles.is_empty() {
                    // First fetch - populate buffer with all historical candles
                    let start_idx = candles.len().saturating_sub(100);
                    for candle in &candles[start_idx..] {
                        buffer.push(candle.clone());
                    }
                    if let Some(last) = candles.last() {
                        last_candle_time.insert(symbol.to_string(), last.timestamp);
                    }
                    info!("  {} - Initialized buffer with {} candles from IBKR", symbol, buffer.len());
                } else if let Some(last) = candles.last() {
                    // Subsequent fetches - only add new candles
                    let last_time = last_candle_time.get(*symbol).cloned();
                    if last_time.map(|t| t < last.timestamp).unwrap_or(true) {
                        buffer.push(last.clone());
                        if buffer.len() > 100 {
                            buffer.remove(0);
                        }
                        last_candle_time.insert(symbol.to_string(), last.timestamp);
                    }
                }

                // Skip if not enough candles
                if buffer.len() < 50 {
                    info!("  {} - Buffering candles ({}/50)", symbol, buffer.len());
                    continue;
                }

                // Process candles through executor
                match executor.process_candles(symbol, buffer, now).await {
                    Ok(Some(trade)) => {
                        trade_count += 1;
                        println!();
                        println!("══════════════════════════════════════════════════════");
                        println!("  TRADE #{} EXECUTED (PAPER)", trade_count);
                        println!("══════════════════════════════════════════════════════");
                        println!("  Symbol:     {}", trade.symbol);
                        println!("  Direction:  {:?}", trade.direction);
                        println!("  Entry:      {:.5}", trade.entry_price);
                        println!("  Stop Loss:  {:.5}", trade.stop_loss);
                        println!("  Take Profit:{:.5}", trade.take_profit);
                        println!("  Size:       {:.2} lots ({:.0} units)", trade.position_lots, trade.position_units);
                        println!("  Risk:       ${:.2}", trade.risk_amount);
                        println!("  Kill Zone:  {:?}", trade.kill_zone);
                        println!("  Reason:     {}", trade.reason);
                        if let Some(conf) = trade.llm_confidence {
                            println!("  LLM Conf:   {:.1}%", conf * 100.0);
                        }
                        println!("══════════════════════════════════════════════════════");
                        println!();
                    }
                    Ok(None) => {
                        // No signal - normal
                    }
                    Err(e) => {
                        error!("  {} - Error: {}", symbol, e);
                    }
                }
            }

            // Save state after all symbols processed (hourly interval)
            executor.maybe_save_state();
        } else {
            // Outside kill zone - just log periodically
            if now.minute() == 0 && now.second() < 60 {
                info!(
                    "[{:02}:{:02}] Outside kill zone ({:?}) - waiting...",
                    now.hour(), now.minute(), kill_zone
                );
            }
        }

        // Sleep before next poll (interruptible)
        tokio::select! {
            _ = sleep(Duration::from_secs(args.poll_interval)) => {}
            _ = async {
                while !shutdown_flag.load(Ordering::SeqCst) {
                    sleep(Duration::from_millis(100)).await;
                }
            } => {
                // Shutdown requested during sleep
                continue;
            }
        }
    }

    info!("Paper trading stopped");
    Ok(())
}

/// Fetch real M15 candles from IBKR via TWS
async fn fetch_ibkr_candles(broker: &Arc<TwsBroker>, symbol: &str) -> Result<Vec<Candle>> {
    // Create forex contract for the symbol
    let contract = Contract::forex(symbol);

    // Fetch 1 day of M15 bars (96 bars = 24 hours)
    let bars = broker
        .get_historical_bars(
            &contract,
            "",           // end_date_time (empty = now)
            "1 D",        // duration (1 day)
            "15 mins",    // bar size (M15)
            "MIDPOINT",   // what_to_show (forex uses midpoint)
            false,        // use_rth (false = include extended hours)
        )
        .await?;

    // Convert IBKR bars to our Candle format
    let candles: Vec<Candle> = bars
        .iter()
        .filter_map(|bar| {
            // Parse the timestamp from IBKR format
            let timestamp = parse_ibkr_timestamp(&bar.time)?;
            Some(Candle {
                timestamp,
                open: bar.open,
                high: bar.high,
                low: bar.low,
                close: bar.close,
                volume: bar.volume as f64,
            })
        })
        .collect();

    Ok(candles)
}

/// Parse IBKR timestamp format to DateTime<Utc>
fn parse_ibkr_timestamp(time_str: &str) -> Option<DateTime<Utc>> {
    use chrono::{NaiveDateTime, FixedOffset};

    let trimmed = time_str.trim();

    // IBKR returns timestamps in various formats:
    // 1. "2026-01-20 10:45:00.0 -05:00:00" (with timezone)
    // 2. "YYYYMMDD HH:MM:SS"
    // 3. "YYYY-MM-DD HH:MM:SS"

    // Try format with timezone offset first (most common from IBKR)
    // Format: "2026-01-20 10:45:00.0 -05:00:00"
    if trimmed.contains('-') && trimmed.contains(':') && trimmed.len() > 20 {
        // Split off the timezone part
        let parts: Vec<&str> = trimmed.rsplitn(2, ' ').collect();
        if parts.len() == 2 {
            let tz_str = parts[0]; // e.g., "-05:00:00"
            let datetime_str = parts[1]; // e.g., "2026-01-20 10:45:00.0"

            // Parse timezone offset (format: "-05:00:00" or "+00:00:00")
            if let Some(offset_hours) = parse_tz_offset(tz_str) {
                // Parse the datetime part (remove fractional seconds)
                let datetime_clean = datetime_str.split('.').next().unwrap_or(datetime_str);
                if let Ok(naive) = NaiveDateTime::parse_from_str(datetime_clean, "%Y-%m-%d %H:%M:%S") {
                    let offset = FixedOffset::east_opt(offset_hours * 3600).unwrap_or(FixedOffset::east_opt(0).unwrap());
                    let local_dt = naive.and_local_timezone(offset).single()?;
                    return Some(local_dt.with_timezone(&Utc));
                }
            }
        }
    }

    // Try standard formats without timezone
    let formats = [
        "%Y%m%d %H:%M:%S",
        "%Y-%m-%d %H:%M:%S",
        "%Y%m%d  %H:%M:%S",
    ];

    for fmt in formats {
        if let Ok(naive) = NaiveDateTime::parse_from_str(trimmed, fmt) {
            return Some(DateTime::from_naive_utc_and_offset(naive, Utc));
        }
    }

    // Try parsing as Unix timestamp
    if let Ok(secs) = trimmed.parse::<i64>() {
        return DateTime::from_timestamp(secs, 0);
    }

    debug!("Failed to parse IBKR timestamp: {}", time_str);
    None
}

/// Parse timezone offset string like "-05:00:00" to hours
fn parse_tz_offset(tz_str: &str) -> Option<i32> {
    let trimmed = tz_str.trim();
    if trimmed.is_empty() {
        return Some(0);
    }

    let (sign, rest) = if trimmed.starts_with('-') {
        (-1, &trimmed[1..])
    } else if trimmed.starts_with('+') {
        (1, &trimmed[1..])
    } else {
        (1, trimmed)
    };

    // Parse hours from "05:00:00" or "05:00" or "05"
    let hours: i32 = rest.split(':').next()?.parse().ok()?;
    Some(sign * hours)
}

/// Generate simulation candles for testing (fallback)
fn generate_simulation_candles(symbol: &str, current_time: DateTime<Utc>) -> Vec<Candle> {
    use rand::Rng;

    let config = SymbolConfig::for_symbol(symbol);
    let mut rng = rand::thread_rng();

    // Starting price
    let base_price = match symbol {
        "EURUSD" => 1.0850,
        "GBPUSD" => 1.2650,
        _ => 1.0000,
    };

    // Generate 60 candles (15 hours of M15 data)
    let mut candles = Vec::with_capacity(60);
    let mut price = base_price;

    for i in 0..60 {
        let minutes_back = (60 - i) * 15;
        let candle_time = current_time - chrono::Duration::minutes(minutes_back as i64);

        // Random volatility
        let volatility = config.pip_value * 10.0 * (0.5 + rng.gen::<f64>());

        // Random direction with slight trend
        let direction: f64 = if rng.gen_bool(0.5) { 1.0 } else { -1.0 };
        let body = volatility * rng.gen_range(0.3..1.0) * direction;

        let open = price;
        let close = price + body;
        let high = open.max(close) + volatility * rng.gen_range(0.0..0.5);
        let low = open.min(close) - volatility * rng.gen_range(0.0..0.5);

        candles.push(Candle {
            timestamp: candle_time,
            open,
            high,
            low,
            close,
            volume: 1000.0 + rng.gen_range(0.0..500.0),
        });

        price = close;
    }

    candles
}
