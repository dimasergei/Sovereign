use anyhow::Result;
use std::sync::Arc;
use tokio::sync::Mutex;
use crate::config::Config;
use crate::broker::tws::{TwsBroker, make_tws_contract, what_to_show_for_symbol};
use crate::portfolio::{Portfolio, PortfolioPosition};
use crate::core::{SymbolAgent, HealthMonitor, Signal, Side, Position};
use crate::core::resilience::{ResilienceController, BarValidator, BarValidation};
use crate::core::llm::LlmClient;
use crate::universe::{Sector, is_market_open_for_symbol};
use std::collections::HashMap;
use tracing::{info, warn};
use chrono::Utc;
use rust_decimal::Decimal;
use rust_decimal::prelude::{ToPrimitive, FromPrimitive};
use rust_decimal_macros::dec;

pub struct TradingEngine {
    pub config: Config,
    pub portfolio: Arc<Mutex<Portfolio>>,
    pub agents: Arc<Mutex<HashMap<String, SymbolAgent>>>,
    pub running: Arc<Mutex<bool>>,
    pub broker: Arc<Mutex<Option<TwsBroker>>>,
    pub llm: LlmClient,
}

impl TradingEngine {
    pub fn new(config: Config) -> Self {
        let initial_balance = config.get_initial_capital_decimal();
        Self {
            config,
            portfolio: Arc::new(Mutex::new(Portfolio::new(initial_balance))),
            agents: Arc::new(Mutex::new(HashMap::new())),
            running: Arc::new(Mutex::new(false)),
            broker: Arc::new(Mutex::new(None)),
            llm: LlmClient::new(),
        }
    }

    pub async fn is_running(&self) -> bool {
        *self.running.lock().await
    }

    pub async fn start(&self) -> Result<()> {
        let mut running = self.running.lock().await;
        if *running {
            return Ok(());
        }
        *running = true;
        
        info!("Trading Engine: Initializing Agents for universe...");
        {
            let mut agents = self.agents.lock().await;
            for sym in &self.config.universe.symbols {
                agents.insert(sym.clone(), SymbolAgent::new(sym.clone(), dec!(0)));
            }
        }

        info!("Trading Engine: Starting autonomous mode...");
        
        let config = self.config.clone();
        let portfolio = Arc::clone(&self.portfolio);
        let agents = Arc::clone(&self.agents);
        let running_flag = Arc::clone(&self.running);
        let broker_state = Arc::clone(&self.broker);
        let llm = self.llm.clone();

        tokio::spawn(async move {
            if let Err(e) = Self::run_loop(config, portfolio, agents, running_flag, broker_state, llm).await {
                warn!("Trading Engine Error: {}", e);
            }
        });

        Ok(())
    }

    pub async fn stop(&self) {
        let mut running = self.running.lock().await;
        *running = false;
        info!("Trading Engine: Stopping...");
    }

    async fn run_loop(
        config: Config,
        portfolio: Arc<Mutex<Portfolio>>,
        agents: Arc<Mutex<HashMap<String, SymbolAgent>>>,
        running: Arc<Mutex<bool>>,
        broker_shared: Arc<Mutex<Option<TwsBroker>>>,
        _llm: LlmClient,
    ) -> Result<()> {
        let broker = {
            let mut guard = broker_shared.lock().await;
            if guard.is_none() {
                let host = config.get_ibkr_host();
                let port = config.get_ibkr_port();
                let client_id = config.get_ibkr_client_id() + 10;
                let account_id = config.get_ibkr_account_id();
                let b = TwsBroker::new(host, port, client_id, account_id);
                b.connect().await?;
                *guard = Some(b);
            }
            guard.as_ref().unwrap().clone()
        };

        let symbols = config.universe.symbols.clone();
        info!("Trading Engine: Connected to TWS. Entering main cycle with {} symbols.", symbols.len());

        while *running.lock().await {
            for sym in &symbols {
                // Check market status for this symbol
                if !is_market_open_for_symbol(sym) {
                    continue;
                }

                let contract = make_tws_contract(&broker, sym);
                let what_to_show = what_to_show_for_symbol(sym);

                match broker.get_historical_bars(&contract, "", "1 D", "1 day", what_to_show, true).await {
                    Ok(bars) => {
                        if let Some(bar) = bars.last() {
                            let mut agents_guard = agents.lock().await;
                            let mut portfolio_guard = portfolio.lock().await;

                            if let Some(agent) = agents_guard.get_mut(sym) {
                                let open = Decimal::from_f64(bar.open).unwrap_or(dec!(0));
                                let high = Decimal::from_f64(bar.high).unwrap_or(dec!(0));
                                let low = Decimal::from_f64(bar.low).unwrap_or(dec!(0));
                                let close = Decimal::from_f64(bar.close).unwrap_or(dec!(0));
                                let vol = bar.volume as u64;

                                // Basic signals
                                let signal = agent.process_bar(Utc::now(), open, high, low, close, vol);
                                
                                if let Some(sig) = signal {
                                    if portfolio_guard.should_execute(&sig) {
                                        info!("CORE SIGNAL: {} {} @ {}", sig.signal, sig.symbol, sig.price);
                                        let base_qty = portfolio_guard.calculate_position_size(sig.price, sig.support, agent.atr());
                                        let qty_f64 = base_qty.to_f64().unwrap_or(0.0);
                                        
                                        match sig.signal {
                                            Signal::Buy => {
                                                if let Ok(order_id) = broker.place_market_order(&contract, "BUY", qty_f64).await {
                                                    info!("BUY EXECUTED: {} @ {}", order_id, sig.price);
                                                    portfolio_guard.add_position(PortfolioPosition {
                                                        symbol: sig.symbol.clone(),
                                                        side: Side::Long,
                                                        quantity: base_qty,
                                                        entry_price: sig.price,
                                                        current_price: sig.price,
                                                        entry_time: Utc::now(),
                                                        market_value: base_qty * sig.price,
                                                        sector: Sector::from_symbol(&sig.symbol),
                                                    });
                                                }
                                            },
                                            Signal::Sell => {
                                               if let Some(pos) = portfolio_guard.get_position(sym) {
                                                   let q = pos.quantity.to_f64().unwrap_or(0.0);
                                                   if let Ok(order_id) = broker.place_market_order(&contract, "SELL", q).await {
                                                       info!("SELL EXECUTED: {}", order_id);
                                                       portfolio_guard.remove_position(sym);
                                                   }
                                               }
                                            },
                                            _ => {}
                                        }
                                    }
                                }
                            }
                        }
                    }
                    Err(e) => warn!("Failed to fetch bars for {}: {}", sym, e),
                }
                
                tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
            }

            tokio::time::sleep(tokio::time::Duration::from_secs(60)).await;
        }

        info!("Trading Engine: Loop exited.");
        Ok(())
    }
}
