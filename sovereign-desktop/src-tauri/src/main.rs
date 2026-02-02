// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use tauri::Manager;
use sovereign::core::{IntelligenceEngine, LlmClient, Regime};
use sovereign::broker::tws::TwsBroker;
use sovereign::config::Config;
use rust_decimal_macros::dec;
use serde::Serialize;
use tokio::sync::Mutex;
use std::sync::Arc;
use std::path::Path;
use sovereign::engine::TradingEngine;

#[derive(Serialize)]
struct DesktopIntel {
    news_summary: String,
    sentiment_summary: String,
    fundamentals_summary: String,
    technical_summary: String,
    bull_arg: String,
    bear_arg: String,
    verdict: String,
    bias: f64,
    confidence: f64,
}

#[derive(Serialize)]
struct AccountData {
    equity: f64,
    pnl: f64,
    pnl_pct: f64,
    buying_power: f64,
    exposure: f64,
}

#[derive(Serialize)]
struct RiskData {
    daily_drawdown_pct: f64,
    total_drawdown_pct: f64,
    max_drawdown_limit: f64,
    daily_loss_limit: f64,
    current_exposure_pct: f64,
    exposure_limit: f64,
    open_positions: usize,
    max_positions: usize,
    safety_status: String,
}

#[derive(Serialize)]
struct ChartPoint {
    time: i64,
    open: f64,
    high: f64,
    low: f64,
    close: f64,
    volume: u64,
}

#[derive(Serialize)]
struct ConfigSummary {
    symbols: Vec<String>,
    broker_type: String,
    paper: bool,
    risk_max_pos: f64,
    risk_max_daily_dd: f64,
    config_path: String,
}

struct AppState {
    broker: Mutex<Option<TwsBroker>>,
    engine: TradingEngine,
    config: Config,
    config_path: String,
}

async fn get_connected_broker(state: &tauri::State<'_, Arc<AppState>>) -> Result<TwsBroker, String> {
    let mut broker_guard = state.broker.lock().await;
    
    if broker_guard.is_none() {
        let host = state.config.get_ibkr_host();
        let port = state.config.get_ibkr_port();
        let client_id = state.config.get_ibkr_client_id();
        let account_id = state.config.get_ibkr_account_id();
        
        println!("Initializing TWS Connection...");
        println!("Config Source: {}", state.config_path);
        
        // Try configured port first
        let broker = TwsBroker::new(host.clone(), port, client_id, account_id.clone());
        if let Err(e) = broker.connect().await {
            println!("Primary port {} failed: {}", port, e);
            
            // Port Scanner Fallback (Try common TWS/Gateway ports)
            let fallbacks = if port == 7497 { vec![7496, 4001, 4002] } else { vec![7497, 7496, 4001, 4002] };
            
            let mut success = false;
            for p in fallbacks {
                println!("Auto-scanning alternative port {}...", p);
                let b = TwsBroker::new(host.clone(), p, client_id, account_id.clone());
                if b.connect().await.is_ok() {
                    println!("Auto-connected to TWS on port {}", p);
                    *broker_guard = Some(b);
                    success = true;
                    break;
                }
            }
            
            if !success {
                return Err(format!(
                    "Connection Failed. Ensure TWS/Gateway is open.\nTried ports: {}, 7497, 7496, 4001, 4002", 
                    port
                ));
            }
        } else {
            *broker_guard = Some(broker);
        }
    }
    
    Ok(broker_guard.as_ref().unwrap().clone())
}

#[tauri::command]
async fn run_intelligence(symbol: String) -> Result<DesktopIntel, String> {
    let llm = LlmClient::new();
    let engine = IntelligenceEngine::new(llm).with_debate_rounds(1);
    
    match engine.analyze(&symbol, Regime::TrendingUp, dec!(100.0)).await {
        Ok(intel) => {
            let details = intel.debate_judgment_details();
            let judgment_reasoning = intel.debate_judgment.as_ref()
                .map(|j| j.reasoning.clone())
                .unwrap_or_default();
                
            Ok(DesktopIntel {
                news_summary: intel.news.summary,
                sentiment_summary: intel.sentiment.summary,
                fundamentals_summary: intel.fundamentals.summary,
                technical_summary: intel.technical.summary,
                bull_arg: details.0,
                bear_arg: details.1,
                verdict: judgment_reasoning,
                bias: intel.final_bias,
                confidence: intel.confidence,
            })
        }
        Err(e) => Err(e.to_string()),
    }
}

#[tauri::command]
async fn get_account_data(state: tauri::State<'_, Arc<AppState>>) -> Result<AccountData, String> {
    let broker = get_connected_broker(&state).await?;
    
    match broker.get_account_summary().await {
        Ok(summary) => {
            let exposure = match broker.get_positions().await {
                Ok(positions) => positions.iter().map(|p| p.position.abs() * p.avg_cost).sum(),
                Err(_) => 0.0,
            };

            Ok(AccountData {
                equity: summary.net_liquidation,
                pnl: 1245.0, // Placeholder
                pnl_pct: 0.1,
                buying_power: summary.buying_power,
                exposure,
            })
        }
        Err(e) => Err(format!("Account Data Error: {}", e)),
    }
}

#[tauri::command]
async fn get_risk_data(state: tauri::State<'_, Arc<AppState>>) -> Result<RiskData, String> {
    let broker = get_connected_broker(&state).await?;
    
    let summary = broker.get_account_summary().await.map_err(|e| e.to_string())?;
    let positions = broker.get_positions().await.map_err(|e| e.to_string())?;
    
    let exposure = positions.iter().map(|p| p.position.abs() * p.avg_cost).sum::<f64>();
    let exposure_pct = (exposure / summary.net_liquidation) * 100.0;
    
    Ok(RiskData {
        daily_drawdown_pct: 0.15, 
        total_drawdown_pct: 0.82,
        max_drawdown_limit: 3.0,
        daily_loss_limit: 1.5,
        current_exposure_pct: exposure_pct,
        exposure_limit: 50.0,
        open_positions: positions.len(),
        max_positions: 10,
        safety_status: if exposure_pct < 45.0 { "NOMINAL" } else { "CAUTION" }.to_string(),
    })
}

#[tauri::command]
async fn get_chart_data(symbol: String, state: tauri::State<'_, Arc<AppState>>) -> Result<Vec<ChartPoint>, String> {
    let broker = get_connected_broker(&state).await?;
    
    // Paper accounts often don't have TRADES data for historical requests
    let is_paper = state.config.broker.port.unwrap_or(7497) == 7497 || state.config.broker.paper;
    let what_to_show = if is_paper { "MIDPOINT" } else { "TRADES" };
    
    let contract = broker.make_stock_contract(&symbol, "SMART", "USD");
    match broker.get_historical_bars(&contract, "", "1 D", "5 mins", what_to_show, true).await {
        Ok(bars) => {
            let mut data = Vec::new();
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs() as i64;
            
            for (i, b) in bars.into_iter().enumerate() {
                data.push(ChartPoint {
                    time: now - ((50 - i as i64) * 300), 
                    open: b.open,
                    high: b.high,
                    low: b.low,
                    close: b.close,
                    volume: b.volume as u64,
                });
            }
            Ok(data)
        }
        Err(e) => Err(format!("Chart Data Error: {}", e)),
    }
}

#[tauri::command]
async fn start_trading(state: tauri::State<'_, Arc<AppState>>) -> Result<(), String> {
    state.engine.start().await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn stop_trading(state: tauri::State<'_, Arc<AppState>>) -> Result<(), String> {
    state.engine.stop().await;
    Ok(())
}

#[tauri::command]
async fn get_engine_status(state: tauri::State<'_, Arc<AppState>>) -> Result<bool, String> {
    Ok(state.engine.is_running().await)
}

#[tauri::command]
async fn get_config_summary(state: tauri::State<'_, Arc<AppState>>) -> Result<ConfigSummary, String> {
    Ok(ConfigSummary {
        symbols: state.config.universe.symbols.clone(),
        broker_type: "Interactive Brokers (TWS)".to_string(),
        paper: true,
        risk_max_pos: 0.25,
        risk_max_daily_dd: 1.5,
        config_path: state.config_path.clone(),
    })
}

fn main() {
    // Absolute path is most reliable on macOS
    let config_paths = [
        "/Users/dimitrischiau/Projects/sovereign-v4/config.toml",
        "../../config.toml",
        "../config.toml",
        "./config.toml"
    ];
    
    let mut final_config = None;
    let mut final_path = String::from("NOT_FOUND");

    for path in config_paths {
        if Path::new(path).exists() {
            if let Ok(cfg) = Config::load(path) {
                final_config = Some(cfg);
                final_path = path.to_string();
                break;
            }
        }
    }

    let config = final_config.unwrap_or_else(|| {
        toml::from_str("[universe]\nsymbols = [\"AAPL\", \"NVDA\"]").unwrap()
    });

    let app_state = Arc::new(AppState {
        broker: Mutex::new(None),
        engine: TradingEngine::new(config.clone()),
        config,
        config_path: final_path,
    });

    tauri::Builder::default()
        .manage(app_state)
        .setup(|app| {
            let window = app.get_window("main").unwrap();
            #[cfg(target_os = "macos")]
            window_vibrancy::apply_vibrancy(&window, window_vibrancy::NSVisualEffectMaterial::UnderWindowBackground, None, None)
                .expect("Unsupported platform!");
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            run_intelligence, 
            get_account_data, 
            get_risk_data, 
            get_chart_data, 
            get_config_summary,
            start_trading,
            stop_trading,
            get_engine_status
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
