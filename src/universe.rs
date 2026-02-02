//! Trading Universe Module
//!
//! Manages the list of symbols to trade.
//! This is NOT a parameter - it's the market definition.
//!
//! Tech Trader trades essentially all liquid US stocks + ETFs + crypto.

use std::collections::HashSet;
use std::fs;
use std::path::Path;
use serde::{Deserialize, Serialize};
use chrono::{Datelike, Timelike};

/// Sector classification for diversification reporting
///
/// This is infrastructure for reporting, NOT a strategy parameter.
/// Sector mappings are static facts about instruments.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Sector {
    Technology,
    Finance,
    Healthcare,
    Industrial,
    Consumer,
    Energy,
    Materials,
    RealEstate,
    Utilities,
    Communications,
    ETF,
    Crypto,
    Forex,
    Futures,
    Unknown,
}

impl Sector {
    /// Get sector from symbol (static mapping)
    pub fn from_symbol(symbol: &str) -> Self {
        match symbol {
            // Technology
            "AAPL" | "MSFT" | "GOOGL" | "NVDA" | "META" | "AVGO" | "ORCL" | "CRM" |
            "ADBE" | "AMD" | "INTC" | "CSCO" | "QCOM" | "TXN" | "AMAT" | "MU" |
            "LRCX" | "NOW" | "INTU" | "IBM" | "PANW" | "SNOW" | "CRWD" | "ZS" |
            "DDOG" | "NET" | "PLTR" | "SHOP" | "ROKU" => Sector::Technology,

            // Finance
            "JPM" | "BAC" | "WFC" | "GS" | "MS" | "C" | "BLK" | "SCHW" | "AXP" |
            "V" | "MA" | "SPGI" | "CB" | "MMC" | "PGR" | "AON" | "TRV" | "MET" |
            "COF" | "USB" | "PNC" | "TFC" | "COIN" | "SQ" | "PYPL" => Sector::Finance,

            // Healthcare
            "JNJ" | "UNH" | "PFE" | "LLY" | "ABBV" | "MRK" | "TMO" | "ABT" | "DHR" |
            "BMY" | "AMGN" | "GILD" | "VRTX" | "REGN" | "ISRG" | "MDT" | "SYK" |
            "ZTS" | "BDX" | "CVS" | "CI" | "HUM" => Sector::Healthcare,

            // Industrial
            "CAT" | "BA" | "GE" | "HON" | "UPS" | "RTX" | "LMT" | "DE" | "UNP" |
            "MMM" | "FDX" | "EMR" | "ITW" | "ETN" | "PH" | "NSC" | "WM" | "GD" => Sector::Industrial,

            // Consumer
            "AMZN" | "TSLA" | "HD" | "MCD" | "NKE" | "SBUX" | "TGT" | "LOW" | "TJX" |
            "KO" | "PEP" | "PG" | "COST" | "WMT" | "CL" | "EL" | "KMB" | "GIS" |
            "DIS" | "NFLX" | "LULU" | "UBER" | "ABNB" => Sector::Consumer,

            // Energy
            "XOM" | "CVX" | "COP" | "SLB" | "EOG" | "MPC" | "PSX" | "VLO" | "OXY" |
            "KMI" | "WMB" | "HAL" | "DVN" | "FANG" | "HES" | "BKR" | "PBR" => Sector::Energy,

            // Communications
            "T" | "VZ" | "TMUS" | "CHTR" | "CMCSA" => Sector::Communications,

            // Real Estate
            "AMT" | "PLD" | "CCI" | "EQIX" | "SPG" | "O" | "WELL" | "DLR" => Sector::RealEstate,

            // Utilities
            "NEE" | "DUK" | "SO" | "D" | "AEP" | "SRE" | "XEL" => Sector::Utilities,

            // ETFs
            "SPY" | "QQQ" | "IWM" | "DIA" | "SMH" | "XLF" | "XLE" | "XLK" | "XLV" |
            "GLD" | "SLV" | "USO" | "UNG" | "TLT" | "HYG" | "EEM" | "EWZ" | "FXI" |
            "VXX" | "ARKK" => Sector::ETF,

            // Crypto
            s if Universe::is_crypto(s) => Sector::Crypto,

            // Forex pairs
            s if Universe::is_forex(s) => Sector::Forex,

            // Futures
            s if Universe::is_futures(s) => Sector::Futures,

            _ => Sector::Unknown,
        }
    }
}

impl Default for Sector {
    fn default() -> Self {
        Sector::Unknown
    }
}

/// Default symbols for the trading universe
pub const DEFAULT_SYMBOLS: &[&str] = &[
    "AAPL", "MSFT", "GOOGL", "AMZN", "NVDA", "TSLA", "META", "NFLX", "AVGO", "ORCL",
    "ADBE", "CRM", "AMD", "INTC", "CSCO", "QCOM", "TXN", "AMAT", "MU", "LRCX",
    "NOW", "PANW", "SNOW", "CRWD", "ZS", "DDOG", "NET", "PLTR", "UBER", "ABNB",
    "COIN", "SQ", "SHOP", "PYPL", "ROKU",
    "JPM", "GS", "MS", "BAC", "WFC", "C", "SCHW", "BLK", "AXP", "V",
    "MA", "COF", "USB", "PNC", "TFC",
    "JNJ", "PFE", "UNH", "ABBV", "MRK", "LLY", "TMO", "ABT", "AMGN", "GILD",
    "BMY", "CVS", "CI", "HUM", "ISRG",
    "BA", "CAT", "GE", "HON", "UPS", "LMT", "RTX", "DE", "MMM", "GD",
    "FDX", "NSC", "UNP", "WM", "EMR",
    "DIS", "NKE", "SBUX", "MCD", "HD", "LOW", "TGT", "COST", "WMT", "PG",
    "KO", "PEP", "CL", "EL", "LULU",
    "XOM", "CVX", "COP", "SLB", "EOG", "OXY", "PSX", "VLO", "MPC", "PBR",
    "HAL", "DVN", "FANG", "HES", "BKR",
    "SPY", "QQQ", "IWM", "DIA", "SMH", "XLF", "XLE", "XLK", "GLD", "SLV",
    "USO", "UNG", "TLT", "HYG", "EEM", "EWZ", "FXI", "VXX", "ARKK", "XLV",
];

/// Trading universe containing all tradable symbols
#[derive(Debug, Clone)]
pub struct Universe {
    symbols: HashSet<String>,
    include_crypto: bool,
}

impl Universe {
    pub fn new() -> Self {
        let symbols: HashSet<String> = DEFAULT_SYMBOLS
            .iter()
            .map(|s| s.to_string())
            .collect();

        Self {
            symbols,
            include_crypto: true,
        }
    }

    pub fn from_symbols(symbols: Vec<String>) -> Self {
        Self {
            symbols: symbols.into_iter().collect(),
            include_crypto: true,
        }
    }

    pub fn from_file(path: &Path) -> Result<Self, std::io::Error> {
        let content = fs::read_to_string(path)?;
        let symbols: HashSet<String> = content
            .lines()
            .map(|line| line.trim())
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .map(|s| s.to_uppercase())
            .collect();

        Ok(Self {
            symbols,
            include_crypto: true,
        })
    }

    pub fn add(&mut self, symbol: &str) {
        self.symbols.insert(symbol.to_uppercase());
    }

    pub fn remove(&mut self, symbol: &str) {
        self.symbols.remove(&symbol.to_uppercase());
    }

    pub fn contains(&self, symbol: &str) -> bool {
        self.symbols.contains(&symbol.to_uppercase())
    }

    pub fn symbols(&self) -> Vec<String> {
        let mut syms: Vec<_> = self.symbols.iter().cloned().collect();
        syms.sort();
        syms
    }

    pub fn stocks(&self) -> Vec<String> {
        self.symbols()
            .into_iter()
            .filter(|s| !Self::is_crypto(s))
            .collect()
    }

    pub fn crypto(&self) -> Vec<String> {
        if !self.include_crypto {
            return vec![];
        }
        self.symbols()
            .into_iter()
            .filter(|s| Self::is_crypto(s))
            .collect()
    }

    pub fn is_crypto(symbol: &str) -> bool {
        matches!(symbol, "BTC" | "ETH" | "LTC" | "BCH")
            || symbol.starts_with("BTC/")
            || symbol.starts_with("ETH/")
            || symbol.contains("USD") && (symbol.starts_with("BTC") || symbol.starts_with("ETH"))
    }

    pub fn is_forex(symbol: &str) -> bool {
        let forex_pairs = [
            "EUR.USD", "GBP.USD", "USD.JPY", "AUD.USD", "USD.CAD", "USD.CHF",
            "EUR.GBP", "EUR.JPY", "GBP.JPY", "AUD.JPY", "NZD.USD", "EUR.CHF",
            "EURUSD", "GBPUSD", "USDJPY", "AUDUSD", "USDCAD", "USDCHF",
            "EURGBP", "EURJPY", "GBPJPY", "AUDJPY", "NZDUSD", "EURCHF",
        ];
        forex_pairs.contains(&symbol.to_uppercase().as_str())
    }

    pub fn is_futures(symbol: &str) -> bool {
        let futures = [
            "ES", "NQ", "YM", "RTY",
            "GC", "SI", "HG",
            "CL", "NG", "RB", "HO",
            "ZC", "ZS", "ZW",
        ];
        futures.contains(&symbol.to_uppercase().as_str())
    }

    pub fn futures_exchange(symbol: &str) -> &'static str {
        match symbol.to_uppercase().as_str() {
            "ES" | "NQ" | "YM" | "RTY" => "GLOBEX",
            "GC" | "SI" | "HG" => "COMEX",
            "CL" | "NG" | "RB" | "HO" => "NYMEX",
            "ZC" | "ZS" | "ZW" => "CBOT",
            _ => "GLOBEX",
        }
    }

    pub fn len(&self) -> usize {
        self.symbols.len()
    }

    pub fn is_empty(&self) -> bool {
        self.symbols.is_empty()
    }

    pub fn set_include_crypto(&mut self, include: bool) {
        self.include_crypto = include;
    }
}

impl Default for Universe {
    fn default() -> Self {
        Self::new()
    }
}

pub fn is_market_open() -> bool {
    use chrono::{Utc, Weekday, Timelike};
    let now = Utc::now();
    let weekday = now.weekday();

    if weekday == Weekday::Sat || weekday == Weekday::Sun {
        return false;
    }

    let hour = now.hour();
    let minute = now.minute();
    let time_minutes = hour * 60 + minute;

    // 14:30 UTC = 870 minutes, 21:00 UTC = 1260 minutes
    time_minutes >= 870 && time_minutes < 1260
}

pub fn is_market_open_for_symbol(symbol: &str) -> bool {
    use chrono::{Utc, Weekday, Timelike};
    
    if Universe::is_crypto(symbol) {
        return true;
    }

    let now = Utc::now();
    let weekday = now.weekday();

    if Universe::is_forex(symbol) {
        if weekday == Weekday::Sat {
            return false;
        }
        if weekday == Weekday::Sun {
            let hour = now.hour();
            return hour >= 22;
        }
        if weekday == Weekday::Fri {
            let hour = now.hour();
            return hour < 22;
        }
        return true;
    }

    if Universe::is_futures(symbol) {
        if weekday == Weekday::Sat {
            return false;
        }
        let hour = now.hour();
        if hour == 22 {
            return false;
        }
        if weekday == Weekday::Sun {
            return hour >= 23;
        }
        if weekday == Weekday::Fri {
            return hour < 22;
        }
        return true;
    }

    is_market_open()
}
