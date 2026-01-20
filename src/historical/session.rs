//! Trading Session Utilities
//!
//! Identifies trading sessions (Asian, London, New York) from timestamps.

use chrono::{DateTime, Utc, Timelike, NaiveDateTime, Datelike};
use serde::{Deserialize, Serialize};

/// Trading session classification
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TradingSession {
    /// Asian session: 00:00-08:00 UTC (Tokyo, Sydney)
    Asian,
    /// London session: 08:00-16:00 UTC
    London,
    /// New York session: 13:00-22:00 UTC
    NewYork,
    /// London/NY overlap: 13:00-16:00 UTC (highest liquidity)
    Overlap,
}

impl TradingSession {
    /// Get session name for display
    pub fn name(&self) -> &'static str {
        match self {
            TradingSession::Asian => "Asian",
            TradingSession::London => "London",
            TradingSession::NewYork => "NewYork",
            TradingSession::Overlap => "Overlap",
        }
    }

    /// Get encoded value for pattern signatures
    pub fn encode(&self) -> f64 {
        match self {
            TradingSession::Asian => 0.0,
            TradingSession::London => 1.0,
            TradingSession::NewYork => 2.0,
            TradingSession::Overlap => 1.5, // Between London and NY
        }
    }
}

/// Get trading session from Unix timestamp (milliseconds)
pub fn get_session(timestamp_ms: i64) -> TradingSession {
    // Convert milliseconds to seconds for chrono
    let secs = timestamp_ms / 1000;
    let nsecs = ((timestamp_ms % 1000) * 1_000_000) as u32;

    if let Some(naive) = NaiveDateTime::from_timestamp_opt(secs, nsecs) {
        let dt: DateTime<Utc> = DateTime::from_naive_utc_and_offset(naive, Utc);
        get_session_from_hour(dt.hour())
    } else {
        TradingSession::Asian // Fallback
    }
}

/// Get trading session from hour (0-23 UTC)
pub fn get_session_from_hour(hour: u32) -> TradingSession {
    match hour {
        // Asian: 00:00-08:00 UTC
        0..=7 => TradingSession::Asian,
        // London only: 08:00-13:00 UTC
        8..=12 => TradingSession::London,
        // Overlap: 13:00-16:00 UTC (London + NY)
        13..=15 => TradingSession::Overlap,
        // NY only: 16:00-22:00 UTC
        16..=21 => TradingSession::NewYork,
        // Late night/early Asian: 22:00-00:00 UTC
        _ => TradingSession::Asian,
    }
}

/// Check if timestamp is during high-liquidity overlap
pub fn is_overlap(timestamp_ms: i64) -> bool {
    get_session(timestamp_ms) == TradingSession::Overlap
}

/// Get day of week (0 = Monday, 4 = Friday)
pub fn get_day_of_week(timestamp_ms: i64) -> u32 {
    let secs = timestamp_ms / 1000;
    let nsecs = ((timestamp_ms % 1000) * 1_000_000) as u32;

    if let Some(naive) = NaiveDateTime::from_timestamp_opt(secs, nsecs) {
        let dt: DateTime<Utc> = DateTime::from_naive_utc_and_offset(naive, Utc);
        // weekday() from Datelike returns Weekday enum
        let dow = dt.weekday().num_days_from_monday();
        dow.min(4) // Cap at Friday for forex
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_session_from_hour() {
        assert_eq!(get_session_from_hour(0), TradingSession::Asian);
        assert_eq!(get_session_from_hour(7), TradingSession::Asian);
        assert_eq!(get_session_from_hour(8), TradingSession::London);
        assert_eq!(get_session_from_hour(12), TradingSession::London);
        assert_eq!(get_session_from_hour(13), TradingSession::Overlap);
        assert_eq!(get_session_from_hour(15), TradingSession::Overlap);
        assert_eq!(get_session_from_hour(16), TradingSession::NewYork);
        assert_eq!(get_session_from_hour(21), TradingSession::NewYork);
        assert_eq!(get_session_from_hour(22), TradingSession::Asian);
    }

    #[test]
    fn test_session_encode() {
        assert_eq!(TradingSession::Asian.encode(), 0.0);
        assert_eq!(TradingSession::London.encode(), 1.0);
        assert_eq!(TradingSession::NewYork.encode(), 2.0);
        assert_eq!(TradingSession::Overlap.encode(), 1.5);
    }
}
