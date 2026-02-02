//! Interactive Brokers TWS Socket API Integration
//!
//! Uses the native TWS Socket API via the ibapi crate.
//! Connect to TWS on port 7497 (paper) or 7496 (live).

use anyhow::Result;
use rust_decimal::Decimal;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::Mutex;
use tracing::{info, warn, debug};

use ibapi::Client;
use ibapi::contracts::Contract as IbContract;
use ibapi::market_data::historical::{BarSize, WhatToShow, Duration as IbDuration};
use ibapi::market_data::TradingHours;
use ibapi::accounts::{AccountSummaryResult, PositionUpdate};
use ibapi::accounts::types::AccountGroup;

/// TWS Broker client using native socket API
#[derive(Clone)]
pub struct TwsBroker {
    host: String,
    port: u16,
    client_id: i32,
    account_id: String,
    connected: Arc<AtomicBool>,
    client: Arc<Mutex<Option<Client>>>,
}

// ============================================================================
// Our Local Types (for API compatibility with rest of codebase)
// ============================================================================

/// Contract specification for trading (local type)
#[derive(Debug, Clone)]
pub struct Contract {
    pub symbol: String,
    pub sec_type: String,
    pub exchange: String,
    pub currency: String,
    pub primary_exchange: Option<String>,
    pub local_symbol: Option<String>,
    pub con_id: Option<i64>,
    pub trading_class: Option<String>,
    pub multiplier: Option<String>,
}

impl Contract {
    pub fn stock(symbol: &str, exchange: &str, currency: &str) -> Self {
        Self {
            symbol: symbol.to_string(),
            sec_type: "STK".to_string(),
            exchange: exchange.to_string(),
            currency: currency.to_string(),
            primary_exchange: None,
            local_symbol: None,
            con_id: None,
            trading_class: None,
            multiplier: None,
        }
    }

    pub fn forex(pair: &str) -> Self {
        let (base, quote) = if pair.contains('.') {
            let parts: Vec<&str> = pair.split('.').collect();
            (parts[0], parts[1])
        } else if pair.len() == 6 {
            (&pair[..3], &pair[3..])
        } else {
            (pair, "USD")
        };

        Self {
            symbol: base.to_string(),
            sec_type: "CASH".to_string(),
            exchange: "IDEALPRO".to_string(),
            currency: quote.to_string(),
            primary_exchange: None,
            local_symbol: None,
            con_id: None,
            trading_class: None,
            multiplier: None,
        }
    }

    pub fn futures(symbol: &str, exchange: &str) -> Self {
        let trading_class = match symbol.to_uppercase().as_str() {
            "SI" => Some("SI".to_string()),
            _ => None,
        };

        Self {
            symbol: symbol.to_string(),
            sec_type: "FUT".to_string(),
            exchange: exchange.to_string(),
            currency: "USD".to_string(),
            primary_exchange: None,
            local_symbol: None,
            con_id: None,
            trading_class,
            multiplier: None,
        }
    }

    pub fn crypto(symbol: &str) -> Self {
        Self {
            symbol: symbol.to_string(),
            sec_type: "CRYPTO".to_string(),
            exchange: "PAXOS".to_string(),
            currency: "USD".to_string(),
            primary_exchange: None,
            local_symbol: None,
            con_id: None,
            trading_class: None,
            multiplier: None,
        }
    }

    fn to_ibapi(&self) -> IbContract {
        match self.sec_type.as_str() {
            "CASH" => {
                IbContract {
                    symbol: self.symbol.clone().into(),
                    security_type: ibapi::contracts::SecurityType::ForexPair,
                    exchange: self.exchange.clone().into(),
                    currency: self.currency.clone().into(),
                    ..Default::default()
                }
            }
            "FUT" => {
                let builder = IbContract::futures(&self.symbol)
                    .front_month()
                    .on_exchange(&self.exchange);
                let mut contract = builder.build();
                if let Some(ref tc) = self.trading_class {
                    contract.trading_class = tc.clone();
                }
                contract
            }
            "CRYPTO" => {
                IbContract::crypto(&self.symbol)
                    .on_exchange(&self.exchange)
                    .in_currency(&self.currency)
                    .build()
            }
            _ => {
                let mut builder = IbContract::stock(&self.symbol);
                if self.exchange != "SMART" {
                    builder = builder.on_exchange(&self.exchange);
                }
                if self.currency != "USD" {
                    builder = builder.in_currency(&self.currency);
                }
                builder.build()
            }
        }
    }
}

/// Order specification
#[derive(Debug, Clone)]
pub struct Order {
    pub order_id: i32,
    pub action: String,
    pub total_quantity: f64,
    pub order_type: String,
    pub limit_price: Option<f64>,
    pub stop_price: Option<f64>,
    pub tif: String,
    pub transmit: bool,
}

impl Order {
    pub fn market(action: &str, quantity: f64) -> Self {
        Self {
            order_id: 0,
            action: action.to_uppercase(),
            total_quantity: quantity,
            order_type: "MKT".to_string(),
            limit_price: None,
            stop_price: None,
            tif: "DAY".to_string(),
            transmit: true,
        }
    }
}

/// Account summary data
#[derive(Debug, Clone, Default)]
pub struct AccountSummary {
    pub account_id: String,
    pub net_liquidation: f64,
    pub total_cash: f64,
    pub buying_power: f64,
    pub available_funds: f64,
    pub excess_liquidity: f64,
    pub maintenance_margin: f64,
    pub currency: String,
}

/// Position data
#[derive(Debug, Clone)]
pub struct TwsPosition {
    pub account: String,
    pub contract: Contract,
    pub position: f64,
    pub avg_cost: f64,
    pub unrealized_pnl: Option<f64>,
    pub market_value: Option<f64>,
}

/// Historical bar data
#[derive(Debug, Clone)]
pub struct HistoricalBar {
    pub time: String,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: i64,
    pub wap: f64,
    pub count: i32,
}

impl TwsBroker {
    pub fn new(host: String, port: u16, client_id: i32, account_id: String) -> Self {
        Self {
            host,
            port,
            client_id,
            account_id,
            connected: Arc::new(AtomicBool::new(false)),
            client: Arc::new(Mutex::new(None)),
        }
    }

    pub async fn connect(&self) -> Result<()> {
        let address = format!("{}:{}", self.host, self.port);
        info!("Connecting to TWS at {} (client_id={})", address, self.client_id);

        match Client::connect(&address, self.client_id).await {
            Ok(client) => {
                info!("Connected to TWS successfully");
                {
                    let mut guard = self.client.lock().await;
                    *guard = Some(client);
                }
                self.connected.store(true, Ordering::SeqCst);
                Ok(())
            }
            Err(e) => {
                warn!("Failed to connect to TWS: {}", e);
                Err(anyhow::anyhow!("TWS connection failed: {}", e))
            }
        }
    }

    pub fn is_connected(&self) -> bool {
        self.connected.load(Ordering::SeqCst)
    }

    pub async fn get_account_summary(&self) -> Result<AccountSummary> {
        let guard = self.client.lock().await;
        let client = guard.as_ref().ok_or_else(|| anyhow::anyhow!("Not connected to TWS"))?;

        let tags = &["NetLiquidation", "TotalCashValue", "BuyingPower", "AvailableFunds", "ExcessLiquidity", "MaintMarginReq"];
        let mut subscription = client.account_summary(&AccountGroup("All".to_string()), tags).await?;

        let mut summary = AccountSummary {
            account_id: self.account_id.clone(),
            currency: "USD".to_string(),
            ..Default::default()
        };

        while let Some(result) = subscription.next().await {
            match result {
                Ok(AccountSummaryResult::Summary(s)) => {
                    if s.account == self.account_id || self.account_id.is_empty() {
                        summary.account_id = s.account.clone();
                        match s.tag.as_str() {
                            "NetLiquidation" => summary.net_liquidation = s.value.parse().unwrap_or(0.0),
                            "TotalCashValue" => summary.total_cash = s.value.parse().unwrap_or(0.0),
                            "BuyingPower" => summary.buying_power = s.value.parse().unwrap_or(0.0),
                            "AvailableFunds" => summary.available_funds = s.value.parse().unwrap_or(0.0),
                            "ExcessLiquidity" => summary.excess_liquidity = s.value.parse().unwrap_or(0.0),
                            "MaintMarginReq" => summary.maintenance_margin = s.value.parse().unwrap_or(0.0),
                            _ => {}
                        }
                        summary.currency = s.currency.clone();
                    }
                }
                Ok(AccountSummaryResult::End) => break,
                Err(e) => {
                    warn!("Error receiving account summary: {}", e);
                    break;
                }
            }
        }
        Ok(summary)
    }

    pub async fn get_positions(&self) -> Result<Vec<TwsPosition>> {
        let guard = self.client.lock().await;
        let client = guard.as_ref().ok_or_else(|| anyhow::anyhow!("Not connected to TWS"))?;

        let mut subscription = client.positions().await?;
        let mut positions = Vec::new();

        while let Some(result) = subscription.next().await {
            match result {
                Ok(PositionUpdate::Position(pos)) => {
                    let contract = Contract {
                        symbol: pos.contract.symbol.to_string(),
                        sec_type: pos.contract.security_type.to_string(),
                        exchange: pos.contract.exchange.to_string(),
                        currency: pos.contract.currency.to_string(),
                        primary_exchange: Some(pos.contract.primary_exchange.to_string()),
                        local_symbol: Some(pos.contract.local_symbol.clone()),
                        con_id: Some(pos.contract.contract_id as i64),
                        trading_class: None,
                        multiplier: None,
                    };
                    positions.push(TwsPosition {
                        account: pos.account.clone(),
                        contract,
                        position: pos.position,
                        avg_cost: pos.average_cost,
                        unrealized_pnl: None,
                        market_value: None,
                    });
                }
                Ok(PositionUpdate::PositionEnd) => break,
                Err(e) => {
                    warn!("Error receiving positions: {}", e);
                    break;
                }
            }
        }
        Ok(positions)
    }

    pub async fn get_historical_bars(
        &self,
        contract: &Contract,
        _end_date_time: &str,
        duration: &str,
        bar_size: &str,
        what_to_show: &str,
        use_rth: bool,
    ) -> Result<Vec<HistoricalBar>> {
        let guard = self.client.lock().await;
        let client = guard.as_ref().ok_or_else(|| anyhow::anyhow!("Not connected to TWS"))?;

        let ib_contract = contract.to_ibapi();
        let duration_val = parse_duration(duration);
        let bar_size_val = parse_bar_size(bar_size);
        let trading_hours = if use_rth { TradingHours::Regular } else { TradingHours::Extended };
        let what_to_show_val = parse_what_to_show(what_to_show);

        let historical_data = client
            .historical_data(&ib_contract, None, duration_val, bar_size_val, Some(what_to_show_val), trading_hours)
            .await?;

        let bars = historical_data.bars.iter().map(|b| HistoricalBar {
            time: b.date.to_string(),
            open: b.open,
            high: b.high,
            low: b.low,
            close: b.close,
            volume: b.volume as i64,
            wap: b.wap,
            count: b.count,
        }).collect();

        Ok(bars)
    }

    pub async fn place_market_order(&self, contract: &Contract, action: &str, quantity: f64) -> Result<i32> {
        let guard = self.client.lock().await;
        let client = guard.as_ref().ok_or_else(|| anyhow::anyhow!("Not connected to TWS"))?;

        let ib_contract = contract.to_ibapi();
        let qty = quantity.round() as i32;

        let order_id = if action.to_uppercase() == "BUY" {
            client.order(&ib_contract).buy(qty).market().submit().await?
        } else {
            client.order(&ib_contract).sell(qty).market().submit().await?
        };

        Ok(order_id.into())
    }

    pub fn make_stock_contract(&self, symbol: &str, exchange: &str, currency: &str) -> Contract { Contract::stock(symbol, exchange, currency) }
    pub fn make_forex_contract(&self, pair: &str) -> Contract { Contract::forex(pair) }
    pub fn make_futures_contract(&self, symbol: &str, exchange: &str) -> Contract { Contract::futures(symbol, exchange) }
    pub fn make_crypto_contract(&self, symbol: &str) -> Contract { Contract::crypto(symbol) }
    pub fn account_id(&self) -> &str { &self.account_id }
}

fn parse_duration(s: &str) -> IbDuration {
    let parts: Vec<&str> = s.trim().split_whitespace().collect();
    let num: i32 = parts[0].parse().unwrap_or(1);
    match parts[1].to_uppercase().as_str() {
        "Y" => IbDuration::years(num),
        "M" => IbDuration::months(num),
        "W" => IbDuration::weeks(num),
        "D" => IbDuration::days(num),
        _ => IbDuration::days(num),
    }
}

fn parse_bar_size(s: &str) -> BarSize {
    if s.contains("day") { BarSize::Day }
    else if s.contains("hour") { BarSize::Hour }
    else { BarSize::Day }
}

fn parse_what_to_show(s: &str) -> WhatToShow {
    match s.to_uppercase().as_str() {
        "MIDPOINT" => WhatToShow::MidPoint,
        _ => WhatToShow::Trades,
    }
}

pub fn make_tws_contract(broker: &TwsBroker, symbol: &str) -> Contract {
    use crate::universe::Universe;
    if Universe::is_crypto(symbol) { broker.make_crypto_contract(symbol) }
    else if Universe::is_forex(symbol) { broker.make_forex_contract(symbol) }
    else if Universe::is_futures(symbol) { broker.make_futures_contract(symbol, Universe::futures_exchange(symbol)) }
    else { broker.make_stock_contract(symbol, "SMART", "USD") }
}

pub fn what_to_show_for_symbol(symbol: &str) -> &'static str {
    use crate::universe::Universe;
    if Universe::is_forex(symbol) { "MIDPOINT" }
    else if Universe::is_crypto(symbol) { "AGGTRADES" }
    else { "TRADES" }
}
