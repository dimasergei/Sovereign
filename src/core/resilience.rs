//! Resilience and Safety Controls
//!
//! Provides critical safety features:
//! - Trading state control (kill switch)
//! - Degradation levels based on error rates
//! - Circuit breaker for broker connections
//! - Bar validation for data quality

use chrono::{DateTime, Duration, Utc, Datelike, Timelike};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use tracing::{info, warn, error};

// ==================== Trading State ====================

/// Current trading state - controlled by kill switch
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TradingState {
    /// Normal operation - all trading allowed
    Running,
    /// Paused - no new entries, exits still allowed
    Paused,
    /// Halted - no trading at all, positions being closed
    Halted,
}

impl TradingState {
    pub fn allows_new_entries(&self) -> bool {
        matches!(self, TradingState::Running)
    }

    pub fn allows_exits(&self) -> bool {
        matches!(self, TradingState::Running | TradingState::Paused)
    }

    pub fn is_halted(&self) -> bool {
        matches!(self, TradingState::Halted)
    }
}

impl std::fmt::Display for TradingState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TradingState::Running => write!(f, "RUNNING"),
            TradingState::Paused => write!(f, "PAUSED"),
            TradingState::Halted => write!(f, "HALTED"),
        }
    }
}

impl Default for TradingState {
    fn default() -> Self {
        TradingState::Running
    }
}

// ==================== Degradation Level ====================

/// System degradation level based on error rates
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum DegradationLevel {
    /// Normal operation
    Healthy,
    /// 3+ errors in 1hr: reduce position size 50%
    Caution,
    /// 5+ errors in 1hr: no new entries
    Defensive,
    /// 10+ errors in 1hr: close all, halt trading
    SafeMode,
}

impl DegradationLevel {
    /// Position size multiplier for this level
    pub fn position_size_multiplier(&self) -> f64 {
        match self {
            DegradationLevel::Healthy => 1.0,
            DegradationLevel::Caution => 0.5,
            DegradationLevel::Defensive => 0.0,  // No new entries
            DegradationLevel::SafeMode => 0.0,
        }
    }

    /// Whether new entries are allowed
    pub fn allows_new_entries(&self) -> bool {
        matches!(self, DegradationLevel::Healthy | DegradationLevel::Caution)
    }

    /// Whether the system should close all positions
    pub fn should_close_all(&self) -> bool {
        matches!(self, DegradationLevel::SafeMode)
    }

    /// Get threshold for this level
    pub fn error_threshold(&self) -> u32 {
        match self {
            DegradationLevel::Healthy => 0,
            DegradationLevel::Caution => 3,
            DegradationLevel::Defensive => 5,
            DegradationLevel::SafeMode => 10,
        }
    }
}

impl std::fmt::Display for DegradationLevel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DegradationLevel::Healthy => write!(f, "HEALTHY"),
            DegradationLevel::Caution => write!(f, "CAUTION"),
            DegradationLevel::Defensive => write!(f, "DEFENSIVE"),
            DegradationLevel::SafeMode => write!(f, "SAFE_MODE"),
        }
    }
}

impl Default for DegradationLevel {
    fn default() -> Self {
        DegradationLevel::Healthy
    }
}

// ==================== Error Tracker ====================

/// Tracks errors in a rolling time window
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ErrorTracker {
    /// Timestamps of recent errors
    errors: VecDeque<DateTime<Utc>>,
    /// Window duration (1 hour)
    window: Duration,
    /// Current degradation level
    level: DegradationLevel,
    /// When we entered current level
    level_entered_at: DateTime<Utc>,
}

impl ErrorTracker {
    pub fn new() -> Self {
        Self {
            errors: VecDeque::new(),
            window: Duration::hours(1),
            level: DegradationLevel::Healthy,
            level_entered_at: Utc::now(),
        }
    }

    /// Record an error and update degradation level
    pub fn record_error(&mut self, description: &str) -> DegradationLevel {
        let now = Utc::now();
        self.errors.push_back(now);
        self.prune_old_errors();

        let old_level = self.level;
        self.update_level();

        if self.level != old_level {
            self.level_entered_at = now;
            warn!(
                "Degradation level changed: {} -> {} (errors in window: {})",
                old_level, self.level, self.error_count()
            );
        }

        error!("Error recorded: {} (total in window: {})", description, self.error_count());
        self.level
    }

    /// Record a success - can help recover from degradation
    pub fn record_success(&mut self) {
        // Successful operations don't directly affect error count,
        // but we update level in case old errors have aged out
        self.prune_old_errors();
        let old_level = self.level;
        self.update_level();

        if self.level != old_level {
            self.level_entered_at = Utc::now();
            info!(
                "Degradation level improved: {} -> {} (errors in window: {})",
                old_level, self.level, self.error_count()
            );
        }
    }

    /// Remove errors outside the time window
    fn prune_old_errors(&mut self) {
        let cutoff = Utc::now() - self.window;
        while let Some(front) = self.errors.front() {
            if *front < cutoff {
                self.errors.pop_front();
            } else {
                break;
            }
        }
    }

    /// Update degradation level based on error count
    fn update_level(&mut self) {
        let count = self.error_count();
        self.level = if count >= 10 {
            DegradationLevel::SafeMode
        } else if count >= 5 {
            DegradationLevel::Defensive
        } else if count >= 3 {
            DegradationLevel::Caution
        } else {
            DegradationLevel::Healthy
        };
    }

    /// Get current error count in window
    pub fn error_count(&self) -> u32 {
        self.errors.len() as u32
    }

    /// Get current degradation level
    pub fn level(&self) -> DegradationLevel {
        self.level
    }

    /// Force a specific level (for manual override)
    pub fn set_level(&mut self, level: DegradationLevel) {
        if self.level != level {
            info!("Degradation level manually set: {} -> {}", self.level, level);
            self.level = level;
            self.level_entered_at = Utc::now();
        }
    }

    /// Reset to healthy (clears all errors)
    pub fn reset(&mut self) {
        self.errors.clear();
        self.level = DegradationLevel::Healthy;
        self.level_entered_at = Utc::now();
        info!("Error tracker reset to HEALTHY");
    }

    /// How long in current level
    pub fn time_in_level(&self) -> Duration {
        Utc::now() - self.level_entered_at
    }
}

impl Default for ErrorTracker {
    fn default() -> Self {
        Self::new()
    }
}

// ==================== Circuit Breaker ====================

/// Circuit breaker state
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CircuitState {
    /// Normal operation
    Closed,
    /// Waiting before retry
    Open,
    /// Testing if service is back
    HalfOpen,
}

impl std::fmt::Display for CircuitState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CircuitState::Closed => write!(f, "CLOSED"),
            CircuitState::Open => write!(f, "OPEN"),
            CircuitState::HalfOpen => write!(f, "HALF_OPEN"),
        }
    }
}

/// Circuit breaker for broker connections
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CircuitBreaker {
    /// Current state
    state: CircuitState,
    /// Consecutive failures
    failure_count: u32,
    /// Threshold to open circuit
    failure_threshold: u32,
    /// When circuit opened
    opened_at: Option<DateTime<Utc>>,
    /// How long to wait before retry
    retry_delay: Duration,
    /// Delay multiplier for each failure beyond threshold
    backoff_multiplier: f64,
    /// Max delay
    max_delay: Duration,
}

impl CircuitBreaker {
    pub fn new() -> Self {
        Self {
            state: CircuitState::Closed,
            failure_count: 0,
            failure_threshold: 3,
            opened_at: None,
            retry_delay: Duration::seconds(60),
            backoff_multiplier: 2.0,
            max_delay: Duration::minutes(10),
        }
    }

    /// Record a failure
    pub fn record_failure(&mut self) -> CircuitState {
        self.failure_count += 1;

        if self.failure_count >= self.failure_threshold {
            if self.state != CircuitState::Open {
                self.state = CircuitState::Open;
                self.opened_at = Some(Utc::now());
                warn!(
                    "Circuit breaker OPENED after {} consecutive failures",
                    self.failure_count
                );
            }
        }

        self.state
    }

    /// Record a success
    pub fn record_success(&mut self) {
        if self.failure_count > 0 {
            info!(
                "Circuit breaker: success after {} failures, resetting",
                self.failure_count
            );
        }
        self.failure_count = 0;
        self.state = CircuitState::Closed;
        self.opened_at = None;
    }

    /// Check if we can attempt an operation
    pub fn can_attempt(&mut self) -> bool {
        match self.state {
            CircuitState::Closed => true,
            CircuitState::HalfOpen => true,
            CircuitState::Open => {
                // Check if retry delay has passed
                if let Some(opened) = self.opened_at {
                    let delay = self.current_delay();
                    if Utc::now() - opened >= delay {
                        self.state = CircuitState::HalfOpen;
                        info!("Circuit breaker entering HALF_OPEN state for retry");
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            }
        }
    }

    /// Get current delay based on failure count
    fn current_delay(&self) -> Duration {
        let base_secs = self.retry_delay.num_seconds() as f64;
        let multiplier = self.backoff_multiplier.powi(
            (self.failure_count.saturating_sub(self.failure_threshold)) as i32
        );
        let delay_secs = (base_secs * multiplier) as i64;
        let max_secs = self.max_delay.num_seconds();
        Duration::seconds(delay_secs.min(max_secs))
    }

    /// Get current state
    pub fn state(&self) -> CircuitState {
        self.state
    }

    /// Get failure count
    pub fn failure_count(&self) -> u32 {
        self.failure_count
    }

    /// Is circuit in a failed state?
    pub fn is_open(&self) -> bool {
        matches!(self.state, CircuitState::Open)
    }

    /// Should we enter defensive mode? (5+ failures)
    pub fn should_enter_defensive(&self) -> bool {
        self.failure_count >= 5
    }

    /// Reset the circuit breaker
    pub fn reset(&mut self) {
        self.state = CircuitState::Closed;
        self.failure_count = 0;
        self.opened_at = None;
        info!("Circuit breaker reset");
    }

    /// Time until next retry attempt (if open)
    pub fn time_until_retry(&self) -> Option<Duration> {
        if self.state == CircuitState::Open {
            if let Some(opened) = self.opened_at {
                let delay = self.current_delay();
                let elapsed = Utc::now() - opened;
                if elapsed < delay {
                    return Some(delay - elapsed);
                }
            }
        }
        None
    }
}

impl Default for CircuitBreaker {
    fn default() -> Self {
        Self::new()
    }
}

// ==================== Bar Validation ====================

/// Result of bar validation
#[derive(Debug, Clone)]
pub enum BarValidation {
    /// Bar is valid
    Valid,
    /// Bar rejected with reason
    Rejected(BarRejectionReason),
}

/// Reasons a bar can be rejected
#[derive(Debug, Clone)]
pub enum BarRejectionReason {
    /// Price is zero, negative, or NaN
    InvalidPrice { field: &'static str, value: f64 },
    /// Price change too large (> 20%)
    ExcessivePriceChange { change_pct: f64, threshold: f64 },
    /// Timestamp is stale (> 5 min old)
    StaleTimestamp { age_seconds: i64, threshold: i64 },
    /// Volume is negative
    NegativeVolume { volume: i64 },
}

impl std::fmt::Display for BarRejectionReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BarRejectionReason::InvalidPrice { field, value } => {
                write!(f, "invalid {} price: {}", field, value)
            }
            BarRejectionReason::ExcessivePriceChange { change_pct, threshold } => {
                write!(f, "price change {:.1}% exceeds {:.0}% threshold", change_pct * 100.0, threshold * 100.0)
            }
            BarRejectionReason::StaleTimestamp { age_seconds, threshold } => {
                write!(f, "timestamp {}s old exceeds {}s threshold", age_seconds, threshold)
            }
            BarRejectionReason::NegativeVolume { volume } => {
                write!(f, "negative volume: {}", volume)
            }
        }
    }
}

/// Bar validator with configurable thresholds
#[derive(Debug, Clone)]
pub struct BarValidator {
    /// Maximum allowed price change (default 20%)
    pub max_price_change: f64,
    /// Maximum bar age in seconds (default 300s = 5 min)
    pub max_bar_age_secs: i64,
    /// Last known prices per symbol
    last_prices: std::collections::HashMap<String, f64>,
    /// Count of rejected bars
    rejected_count: u64,
    /// Count of validated bars
    validated_count: u64,
}

impl BarValidator {
    pub fn new() -> Self {
        Self {
            max_price_change: 0.20,  // 20%
            max_bar_age_secs: 300,   // 5 minutes
            last_prices: std::collections::HashMap::new(),
            rejected_count: 0,
            validated_count: 0,
        }
    }

    /// Validate a bar
    pub fn validate(
        &mut self,
        symbol: &str,
        open: Decimal,
        high: Decimal,
        low: Decimal,
        close: Decimal,
        volume: i64,
        timestamp: Option<DateTime<Utc>>,
    ) -> BarValidation {
        // Convert to f64 for validation
        let open_f = open.to_string().parse::<f64>().unwrap_or(f64::NAN);
        let high_f = high.to_string().parse::<f64>().unwrap_or(f64::NAN);
        let low_f = low.to_string().parse::<f64>().unwrap_or(f64::NAN);
        let close_f = close.to_string().parse::<f64>().unwrap_or(f64::NAN);

        // Check for invalid prices
        if !open_f.is_finite() || open_f <= 0.0 {
            self.rejected_count += 1;
            return BarValidation::Rejected(BarRejectionReason::InvalidPrice {
                field: "open",
                value: open_f,
            });
        }
        if !high_f.is_finite() || high_f <= 0.0 {
            self.rejected_count += 1;
            return BarValidation::Rejected(BarRejectionReason::InvalidPrice {
                field: "high",
                value: high_f,
            });
        }
        if !low_f.is_finite() || low_f <= 0.0 {
            self.rejected_count += 1;
            return BarValidation::Rejected(BarRejectionReason::InvalidPrice {
                field: "low",
                value: low_f,
            });
        }
        if !close_f.is_finite() || close_f <= 0.0 {
            self.rejected_count += 1;
            return BarValidation::Rejected(BarRejectionReason::InvalidPrice {
                field: "close",
                value: close_f,
            });
        }

        // Check for negative volume
        if volume < 0 {
            self.rejected_count += 1;
            return BarValidation::Rejected(BarRejectionReason::NegativeVolume { volume });
        }

        // Check price change vs last known price
        if let Some(&last_price) = self.last_prices.get(symbol) {
            if last_price > 0.0 {
                let change = (close_f - last_price).abs() / last_price;
                if change > self.max_price_change {
                    self.rejected_count += 1;
                    warn!(
                        "{}: Rejected bar - price change {:.1}% (last: {:.2}, new: {:.2})",
                        symbol, change * 100.0, last_price, close_f
                    );
                    return BarValidation::Rejected(BarRejectionReason::ExcessivePriceChange {
                        change_pct: change,
                        threshold: self.max_price_change,
                    });
                }
            }
        }

        // Check timestamp staleness
        if let Some(ts) = timestamp {
            let age = (Utc::now() - ts).num_seconds();
            if age > self.max_bar_age_secs {
                self.rejected_count += 1;
                warn!(
                    "{}: Rejected bar - timestamp {}s old (threshold: {}s)",
                    symbol, age, self.max_bar_age_secs
                );
                return BarValidation::Rejected(BarRejectionReason::StaleTimestamp {
                    age_seconds: age,
                    threshold: self.max_bar_age_secs,
                });
            }
        }

        // Bar is valid - update last known price
        self.last_prices.insert(symbol.to_string(), close_f);
        self.validated_count += 1;
        BarValidation::Valid
    }

    /// Get rejection statistics
    pub fn stats(&self) -> (u64, u64, f64) {
        let total = self.validated_count + self.rejected_count;
        let rejection_rate = if total > 0 {
            self.rejected_count as f64 / total as f64
        } else {
            0.0
        };
        (self.validated_count, self.rejected_count, rejection_rate)
    }

    /// Clear last prices (e.g., on session restart)
    pub fn clear_last_prices(&mut self) {
        self.last_prices.clear();
    }
}

impl Default for BarValidator {
    fn default() -> Self {
        Self::new()
    }
}

// ==================== Resilience Controller ====================

/// Central controller for all resilience features
#[derive(Debug, Clone)]
pub struct ResilienceController {
    /// Current trading state (kill switch)
    pub trading_state: TradingState,
    /// Error tracking and degradation
    pub error_tracker: ErrorTracker,
    /// Broker circuit breaker
    pub circuit_breaker: CircuitBreaker,
    /// LLM circuit breaker
    pub llm_circuit_breaker: LlmCircuitBreaker,
    /// Auto-recovery manager
    pub auto_recovery: AutoRecovery,
    /// Anomaly tracker
    pub anomaly_tracker: AnomalyTracker,
    /// Exposure monitor
    pub exposure_monitor: ExposureMonitor,
    /// Failure database
    pub failure_db: FailureDatabase,
    /// Slippage tracker
    pub slippage_tracker: SlippageTracker,
    /// Gap risk manager
    pub gap_risk_manager: GapRiskManager,
    /// Liquidity monitor
    pub liquidity_monitor: LiquidityMonitor,
    /// Decision logger
    pub decision_logger: DecisionLogger,
    /// Daily digest generator
    pub daily_digest: DailyDigest,
    /// LLM parse tracker
    pub llm_parse_tracker: LlmParseTracker,
    /// Data source validator
    pub data_validator: DataSourceValidator,
    /// LLM fallback manager
    pub llm_fallback: LlmFallbackManager,
    /// Backtest validator
    pub backtest_validator: BacktestValidator,
    /// Auto rule generator
    pub auto_rule_generator: AutoRuleGenerator,
    /// When trading was last stopped
    pub stopped_at: Option<DateTime<Utc>>,
    /// Reason for current state
    pub state_reason: Option<String>,
}

impl ResilienceController {
    pub fn new() -> Self {
        Self {
            trading_state: TradingState::Running,
            error_tracker: ErrorTracker::new(),
            circuit_breaker: CircuitBreaker::new(),
            llm_circuit_breaker: LlmCircuitBreaker::new(),
            auto_recovery: AutoRecovery::new(),
            anomaly_tracker: AnomalyTracker::new(),
            exposure_monitor: ExposureMonitor::new(),
            failure_db: FailureDatabase::new(),
            slippage_tracker: SlippageTracker::new(),
            gap_risk_manager: GapRiskManager::new(),
            liquidity_monitor: LiquidityMonitor::new(),
            decision_logger: DecisionLogger::new("./logs"),
            daily_digest: DailyDigest::new(),
            llm_parse_tracker: LlmParseTracker::new(),
            data_validator: DataSourceValidator::new(),
            llm_fallback: LlmFallbackManager::new(),
            backtest_validator: BacktestValidator::new("./logs"),
            auto_rule_generator: AutoRuleGenerator::new(),
            stopped_at: None,
            state_reason: None,
        }
    }

    /// Stop new entries (pause trading)
    pub fn stop(&mut self, reason: &str) {
        if self.trading_state != TradingState::Paused {
            info!("Trading STOPPED: {}", reason);
            self.trading_state = TradingState::Paused;
            self.stopped_at = Some(Utc::now());
            self.state_reason = Some(reason.to_string());
        }
    }

    /// Halt all trading and prepare to close positions
    pub fn kill(&mut self, reason: &str) {
        if self.trading_state != TradingState::Halted {
            warn!("Trading KILLED: {}", reason);
            self.trading_state = TradingState::Halted;
            self.stopped_at = Some(Utc::now());
            self.state_reason = Some(reason.to_string());
        }
    }

    /// Resume normal trading
    pub fn resume(&mut self) {
        if self.trading_state != TradingState::Running {
            info!("Trading RESUMED");
            self.trading_state = TradingState::Running;
            self.stopped_at = None;
            self.state_reason = None;
            self.error_tracker.reset();
        }
    }

    /// Check if new entries are allowed
    pub fn can_enter(&self) -> bool {
        self.trading_state.allows_new_entries()
            && self.error_tracker.level().allows_new_entries()
            && !self.circuit_breaker.should_enter_defensive()
    }

    /// Check if exits are allowed
    pub fn can_exit(&self) -> bool {
        self.trading_state.allows_exits()
    }

    /// Get position size multiplier based on degradation
    pub fn position_size_multiplier(&self) -> f64 {
        if !self.trading_state.allows_new_entries() {
            return 0.0;
        }
        self.error_tracker.level().position_size_multiplier()
    }

    /// Record an error and potentially degrade
    pub fn record_error(&mut self, description: &str) {
        let level = self.error_tracker.record_error(description);

        // Auto-kill on SafeMode
        if level == DegradationLevel::SafeMode {
            self.kill("Automatic kill: SafeMode triggered (10+ errors in 1hr)");
        }

        // Also record in circuit breaker if it's a connection error
        if description.contains("connection") || description.contains("broker") {
            self.circuit_breaker.record_failure();

            if self.circuit_breaker.should_enter_defensive() {
                self.error_tracker.set_level(DegradationLevel::Defensive);
            }
        }
    }

    /// Record a success
    pub fn record_success(&mut self) {
        self.error_tracker.record_success();
        self.circuit_breaker.record_success();

        // Check for auto-recovery
        if let Some(new_level) = self.auto_recovery.check_recovery(
            self.error_tracker.level(),
            self.error_tracker.error_count()
        ) {
            self.error_tracker.set_level(new_level);
        }
    }

    /// Record LLM failure
    pub fn record_llm_failure(&mut self, reason: &str) -> bool {
        let disabled = self.llm_circuit_breaker.record_failure(reason);

        // Log to failure database
        let context = FailureContext::new(self.trading_state, self.error_tracker.level())
            .with_field("reason", reason);
        self.failure_db.record("LLM", "timeout_or_error", reason, context);

        disabled
    }

    /// Record LLM success
    pub fn record_llm_success(&mut self) {
        self.llm_circuit_breaker.record_success();
    }

    /// Check if LLM is available
    pub fn llm_available(&mut self) -> bool {
        self.llm_circuit_breaker.is_available()
    }

    /// Update equity for anomaly tracking
    pub fn update_equity(&mut self, equity: f64) {
        self.anomaly_tracker.update_equity(equity);
        self.exposure_monitor.set_portfolio_value(equity);
    }

    /// Record a trade outcome
    pub fn record_trade_outcome(&mut self, won: bool, symbol: &str) {
        self.anomaly_tracker.record_trade(won, symbol);
    }

    /// Track new position
    pub fn track_position(&mut self, symbol: &str) {
        self.anomaly_tracker.track_position(symbol);
    }

    /// Check if new trade would exceed concentration limit
    pub fn would_exceed_concentration(&self, factor: &str, exposure: f64) -> bool {
        self.exposure_monitor.would_exceed_limit(factor, exposure)
    }

    /// Run periodic checks (call this regularly)
    pub fn periodic_check(&mut self) -> Vec<String> {
        // Check for stale positions
        self.anomaly_tracker.check_stale_positions();

        // Check for auto-recovery
        if let Some(new_level) = self.auto_recovery.check_recovery(
            self.error_tracker.level(),
            self.error_tracker.error_count()
        ) {
            self.error_tracker.set_level(new_level);
        }

        // Return any alerts
        self.drain_all_alerts()
    }

    /// Get current status summary
    pub fn status_summary(&self) -> String {
        let mut lines = vec![
            format!("Trading: {}", self.trading_state),
            format!("Degradation: {} ({}% position size)",
                self.error_tracker.level(),
                (self.position_size_multiplier() * 100.0) as i32),
            format!("Errors (1hr): {}", self.error_tracker.error_count()),
            format!("Broker Circuit: {} ({} failures)",
                self.circuit_breaker.state(),
                self.circuit_breaker.failure_count()),
            self.llm_circuit_breaker.status_summary(),
        ];

        // Add anomaly stats
        let stats = self.anomaly_tracker.stats();
        lines.push(format!("Drawdown: {:.2}% | Win Rate: {:.1}% ({} trades)",
            stats.drawdown_pct, stats.win_rate_pct, stats.recent_trades));

        // Add exposure info
        let (factor, pct) = self.exposure_monitor.largest_concentration();
        if pct > 0.0 {
            lines.push(format!("Concentration: {} at {:.1}%", factor, pct));
        }

        // Add recovery status
        if let Some((elapsed, required)) = self.auto_recovery.recovery_status() {
            lines.push(format!("Recovery: {}/{}min healthy",
                elapsed.num_minutes(), required.num_minutes()));
        }

        if let Some(ref reason) = self.state_reason {
            lines.push(format!("Reason: {}", reason));
        }

        if let Some(stopped) = self.stopped_at {
            let duration = Utc::now() - stopped;
            lines.push(format!("Stopped for: {}m {}s",
                duration.num_minutes(),
                duration.num_seconds() % 60));
        }

        if let Some(wait) = self.circuit_breaker.time_until_retry() {
            lines.push(format!("Broker retry in: {}s", wait.num_seconds()));
        }

        if let Some(wait) = self.llm_circuit_breaker.time_until_retry() {
            lines.push(format!("LLM retry in: {}s", wait.num_seconds()));
        }

        // Failure summary
        let failures = self.failure_db.count();
        let unresolved = self.failure_db.unresolved().len();
        if failures > 0 {
            lines.push(format!("Failures: {} total, {} unresolved", failures, unresolved));
        }

        // LLM parse stats
        lines.push(self.llm_parse_tracker.status_summary());

        lines.join("\n")
    }

    /// Get exposure summary
    pub fn exposure_summary(&self) -> String {
        self.exposure_monitor.exposure_summary()
    }

    /// Get failures summary
    pub fn failures_summary(&self, count: usize) -> String {
        self.failure_db.summary(count)
    }

    /// Get slippage summary
    pub fn slippage_summary(&self) -> String {
        self.slippage_tracker.summary()
    }

    /// Get gap risk summary
    pub fn gap_summary(&self) -> String {
        self.gap_risk_manager.summary()
    }

    /// Get liquidity summary
    pub fn liquidity_summary(&self) -> String {
        self.liquidity_monitor.summary()
    }

    /// Get decisions summary
    pub fn decisions_summary(&self, count: usize) -> String {
        self.decision_logger.summary(count)
    }

    /// Record a fill for slippage tracking
    pub fn record_fill(&mut self, symbol: &str, expected: f64, actual: f64, qty: f64, side: &str) -> f64 {
        self.slippage_tracker.record_fill(symbol, expected, actual, qty, side)
    }

    /// Get slippage-adjusted size factor
    pub fn slippage_size_factor(&self, symbol: &str) -> f64 {
        self.slippage_tracker.size_adjustment_factor(symbol)
    }

    /// Check gap risk and get size multiplier
    pub fn check_gap_risk(&mut self, symbol: &str, is_forex: bool, is_futures: bool) -> f64 {
        let (_, mult) = self.gap_risk_manager.check_gap_risk(symbol, is_forex, is_futures);
        mult
    }

    /// Record volume for liquidity tracking
    pub fn record_volume(&mut self, symbol: &str, volume: u64) {
        self.liquidity_monitor.record_volume(symbol, volume);
    }

    /// Check if volume is too low
    pub fn is_volume_too_low(&self, symbol: &str, volume: u64) -> bool {
        self.liquidity_monitor.is_volume_too_low(symbol, volume)
    }

    /// Get liquidity-adjusted size factor
    pub fn liquidity_size_factor(&self, symbol: &str, volume: u64) -> f64 {
        self.liquidity_monitor.size_adjustment_factor(symbol, volume)
    }

    /// Log a trading decision
    pub fn log_decision(&mut self, record: DecisionRecord) {
        self.decision_logger.log(record);
    }

    /// Record LLM parse success
    pub fn record_llm_parse_success(&mut self) {
        self.llm_parse_tracker.record_success();
    }

    /// Record LLM parse failure
    pub fn record_llm_parse_failure(&mut self, reason: &str) {
        self.llm_parse_tracker.record_failure(reason);
    }

    /// Start a new trading day for digest
    pub fn start_trading_day(&mut self, equity: f64) {
        self.daily_digest.start_day(equity);
    }

    /// Record a trade for digest
    pub fn record_trade_for_digest(&mut self, symbol: &str, pnl: f64, won: bool) {
        self.daily_digest.record_trade(symbol, pnl, won);
    }

    /// Check if we should send daily digest
    pub fn should_send_digest(&self) -> bool {
        self.daily_digest.should_send_digest()
    }

    /// Generate daily digest
    pub fn generate_digest(&mut self, positions: &[(String, f64, f64)]) -> Option<String> {
        let level = self.error_tracker.level().to_string();
        self.daily_digest.generate_digest(positions, &level)
    }

    /// Get all alerts from all components
    pub fn drain_all_alerts(&mut self) -> Vec<String> {
        let mut alerts = self.anomaly_tracker.drain_alerts();
        alerts.extend(self.exposure_monitor.check_alerts());
        alerts.extend(self.slippage_tracker.drain_alerts());
        alerts.extend(self.gap_risk_manager.drain_alerts());
        alerts.extend(self.data_validator.drain_alerts());
        alerts.extend(self.backtest_validator.drain_alerts());
        alerts.extend(self.auto_rule_generator.drain_alerts());
        alerts
    }

    /// Get data validation summary
    pub fn datacheck_summary(&self) -> String {
        self.data_validator.summary()
    }

    /// Get backtest summary
    pub fn backtest_summary(&self) -> String {
        self.backtest_validator.summary()
    }

    /// Check if instrument has suspect data
    pub fn is_data_suspect(&self, symbol: &str) -> bool {
        self.data_validator.is_suspect(symbol)
    }

    /// Record a price validation
    pub fn validate_price(&mut self, symbol: &str, primary: f64, secondary: Option<f64>, source: &str) -> DataValidationStatus {
        self.data_validator.record_validation(symbol, primary, secondary, source)
    }

    /// Should check data for symbol?
    pub fn should_check_data(&self, symbol: &str) -> bool {
        self.data_validator.should_check(symbol)
    }

    /// Configure Mistral API key
    pub fn set_mistral_key(&mut self, key: Option<String>) {
        self.llm_fallback.set_mistral_key(key);
    }

    /// Get current LLM source
    pub fn get_llm_source(&self) -> LlmSource {
        self.llm_fallback.get_source()
    }

    /// Record Ollama failure and check for fallback
    pub fn record_ollama_failure(&mut self, reason: &str) -> bool {
        self.llm_fallback.record_ollama_failure(reason)
    }

    /// Record Ollama success
    pub fn record_ollama_success(&mut self) {
        self.llm_fallback.record_ollama_success();
    }

    /// Record Mistral failure
    pub fn record_mistral_failure(&mut self, reason: &str) {
        self.llm_fallback.record_mistral_failure(reason);
    }

    /// Record Mistral success
    pub fn record_mistral_success(&mut self) {
        self.llm_fallback.record_mistral_success();
    }

    /// Record decision for backtest validation
    pub fn record_decision_for_backtest(
        &mut self,
        symbol: &str,
        llm_rec: &str,
        signal: &str,
        action: &str,
        price: f64
    ) {
        self.backtest_validator.record_decision(symbol, llm_rec, signal, action, price);
    }

    /// Record outcome for backtest
    pub fn record_outcome_for_backtest(&mut self, symbol: &str, price: f64) {
        self.backtest_validator.record_outcome(symbol, price);
    }

    /// Check if should run nightly backtest
    pub fn should_run_nightly_backtest(&self) -> bool {
        let now = Utc::now();
        // Midnight EST = 5 AM UTC
        now.hour() == 5 && now.minute() < 15
    }

    /// Run nightly backtest analysis
    pub fn run_nightly_backtest(&mut self) -> Option<DailyBacktestResult> {
        self.backtest_validator.run_nightly_analysis()
    }

    /// Check if should run weekly rule analysis
    pub fn should_run_rule_analysis(&self) -> bool {
        self.auto_rule_generator.should_run_analysis()
    }

    /// Run weekly failure analysis for rule generation
    pub fn run_rule_analysis(&mut self) -> Vec<ProposedRule> {
        let failures: Vec<_> = self.failure_db.recent(100).into_iter().collect();
        self.auto_rule_generator.analyze_failures(&failures)
    }

    /// Approve a proposed rule
    pub fn approve_rule(&mut self, rule_id: &str) -> Option<ProposedRule> {
        self.auto_rule_generator.approve(rule_id)
    }

    /// Reject a proposed rule
    pub fn reject_rule(&mut self, rule_id: &str) -> bool {
        self.auto_rule_generator.reject(rule_id)
    }

    /// Get pending rule proposals
    pub fn get_pending_rules(&self) -> Vec<&ProposedRule> {
        self.auto_rule_generator.get_pending()
    }

    /// Get auto rule generator summary
    pub fn rules_summary(&self) -> String {
        self.auto_rule_generator.summary()
    }

    /// Should we close all positions?
    pub fn should_close_all(&self) -> bool {
        self.trading_state.is_halted() || self.error_tracker.level().should_close_all()
    }

    /// Log a failure with context
    pub fn log_failure(&mut self, component: &str, error_type: &str, message: &str, symbol: Option<&str>) {
        // Record in daily digest
        self.daily_digest.record_error();

        let mut context = FailureContext::new(self.trading_state, self.error_tracker.level());
        if let Some(sym) = symbol {
            context = context.with_symbol(sym);
        }
        self.failure_db.record(component, error_type, message, context);
    }

    /// Get data validation summary
    pub fn data_validation_summary(&self) -> String {
        self.data_validator.summary()
    }

    /// Get pending proposals summary
    pub fn pending_proposals_summary(&self) -> String {
        let pending = self.auto_rule_generator.get_pending();
        if pending.is_empty() {
            return "No pending rule proposals".to_string();
        }
        let mut lines = vec![format!("📋 {} pending proposals:", pending.len())];
        for rule in pending {
            lines.push(format!(
                "  • [{}]\n    Pattern: {}\n    Action: {}\n    Failures: {}",
                rule.id,
                rule.pattern_description,
                rule.proposed_action,
                rule.failure_count
            ));
        }
        lines.join("\n")
    }
}

impl Default for ResilienceController {
    fn default() -> Self {
        Self::new()
    }
}

// ==================== LLM Circuit Breaker ====================

/// Circuit breaker specifically for LLM operations
#[derive(Debug, Clone)]
pub struct LlmCircuitBreaker {
    /// Consecutive failure count
    consecutive_failures: u32,
    /// Failure threshold before disabling
    failure_threshold: u32,
    /// When LLM was disabled
    disabled_at: Option<DateTime<Utc>>,
    /// Disable duration
    disable_duration: Duration,
    /// Total failures tracked
    total_failures: u64,
    /// Total successful calls
    total_successes: u64,
    /// Skip events for logging
    skip_events: VecDeque<(DateTime<Utc>, String)>,
}

impl LlmCircuitBreaker {
    pub fn new() -> Self {
        Self {
            consecutive_failures: 0,
            failure_threshold: 3,
            disabled_at: None,
            disable_duration: Duration::minutes(5),
            total_failures: 0,
            total_successes: 0,
            skip_events: VecDeque::with_capacity(100),
        }
    }

    /// Record an LLM failure (timeout or error)
    pub fn record_failure(&mut self, reason: &str) -> bool {
        self.consecutive_failures += 1;
        self.total_failures += 1;

        let now = Utc::now();
        self.skip_events.push_back((now, format!("FAILURE: {}", reason)));
        if self.skip_events.len() > 100 {
            self.skip_events.pop_front();
        }

        warn!("LLM failure #{}: {}", self.consecutive_failures, reason);

        if self.consecutive_failures >= self.failure_threshold && self.disabled_at.is_none() {
            self.disabled_at = Some(now);
            warn!("LLM DISABLED for {} minutes after {} consecutive failures",
                self.disable_duration.num_minutes(), self.consecutive_failures);
            true // LLM was just disabled
        } else {
            false
        }
    }

    /// Record a successful LLM call
    pub fn record_success(&mut self) {
        self.consecutive_failures = 0;
        self.total_successes += 1;
        self.disabled_at = None; // Re-enable if we had a successful call
    }

    /// Check if LLM is available
    pub fn is_available(&mut self) -> bool {
        if let Some(disabled_at) = self.disabled_at {
            let elapsed = Utc::now() - disabled_at;
            if elapsed >= self.disable_duration {
                // Auto-retry after timeout
                info!("LLM auto-retry: {} minutes elapsed, re-enabling", elapsed.num_minutes());
                self.disabled_at = None;
                self.consecutive_failures = 0;
                return true;
            }
            // Still disabled
            let skip_reason = format!("LLM disabled ({}s remaining)",
                (self.disable_duration - elapsed).num_seconds());
            self.skip_events.push_back((Utc::now(), skip_reason));
            if self.skip_events.len() > 100 {
                self.skip_events.pop_front();
            }
            return false;
        }
        true
    }

    /// Get time until retry (if disabled)
    pub fn time_until_retry(&self) -> Option<Duration> {
        self.disabled_at.map(|disabled_at| {
            let elapsed = Utc::now() - disabled_at;
            if elapsed >= self.disable_duration {
                Duration::zero()
            } else {
                self.disable_duration - elapsed
            }
        })
    }

    /// Get status summary for /status command
    pub fn status_summary(&self) -> String {
        let status = if self.disabled_at.is_some() {
            format!("DISABLED (retry in {}s)",
                self.time_until_retry().map_or(0, |d| d.num_seconds()))
        } else {
            "ENABLED".to_string()
        };

        format!(
            "LLM: {} | Failures: {}/{} | Success rate: {:.1}%",
            status,
            self.consecutive_failures,
            self.failure_threshold,
            if self.total_successes + self.total_failures > 0 {
                (self.total_successes as f64 / (self.total_successes + self.total_failures) as f64) * 100.0
            } else {
                100.0
            }
        )
    }

    /// Get recent skip events
    pub fn recent_skip_events(&self, count: usize) -> Vec<(DateTime<Utc>, String)> {
        self.skip_events.iter().rev().take(count).cloned().collect()
    }
}

impl Default for LlmCircuitBreaker {
    fn default() -> Self {
        Self::new()
    }
}

// ==================== Auto Recovery ====================

/// Manages automatic recovery from degraded states
#[derive(Debug, Clone)]
pub struct AutoRecovery {
    /// When we entered the recovery monitoring phase
    recovery_started_at: Option<DateTime<Utc>>,
    /// Required healthy duration before upgrade
    required_healthy_duration: Duration,
    /// Last level we were at
    last_level: DegradationLevel,
    /// State transitions log
    transitions: VecDeque<(DateTime<Utc>, DegradationLevel, DegradationLevel, String)>,
}

impl AutoRecovery {
    pub fn new() -> Self {
        Self {
            recovery_started_at: None,
            required_healthy_duration: Duration::minutes(5),
            last_level: DegradationLevel::Healthy,
            transitions: VecDeque::with_capacity(50),
        }
    }

    /// Check if we should upgrade degradation level
    /// Returns Some(new_level) if upgrade should happen
    pub fn check_recovery(&mut self, current_level: DegradationLevel, error_count: u32) -> Option<DegradationLevel> {
        // Determine target level based on current error count
        let target_level = if error_count == 0 {
            DegradationLevel::Healthy
        } else if error_count < 3 {
            DegradationLevel::Healthy
        } else if error_count < 5 {
            DegradationLevel::Caution
        } else if error_count < 10 {
            DegradationLevel::Defensive
        } else {
            DegradationLevel::SafeMode
        };

        // If current level is worse than target, start recovery timer
        if current_level > target_level {
            if self.recovery_started_at.is_none() {
                self.recovery_started_at = Some(Utc::now());
                info!("Recovery monitoring started: {} -> {} possible",
                    current_level, target_level);
            }

            // Check if enough healthy time has passed
            if let Some(started) = self.recovery_started_at {
                let elapsed = Utc::now() - started;
                if elapsed >= self.required_healthy_duration {
                    // Upgrade one level at a time
                    let new_level = match current_level {
                        DegradationLevel::SafeMode => DegradationLevel::Defensive,
                        DegradationLevel::Defensive => DegradationLevel::Caution,
                        DegradationLevel::Caution => DegradationLevel::Healthy,
                        DegradationLevel::Healthy => DegradationLevel::Healthy,
                    };

                    if new_level != current_level {
                        self.log_transition(current_level, new_level,
                            &format!("Auto-recovery after {} minutes healthy", elapsed.num_minutes()));
                        self.recovery_started_at = None; // Reset timer for next upgrade
                        return Some(new_level);
                    }
                }
            }
        } else {
            // Reset recovery timer if we're at or better than target
            self.recovery_started_at = None;
        }

        // Track level changes from external sources
        if current_level != self.last_level {
            if current_level > self.last_level {
                // Degradation happened
                self.log_transition(self.last_level, current_level, "Error threshold exceeded");
                self.recovery_started_at = None; // Reset recovery on degradation
            }
            self.last_level = current_level;
        }

        None
    }

    /// Log a state transition
    pub fn log_transition(&mut self, from: DegradationLevel, to: DegradationLevel, reason: &str) {
        let now = Utc::now();
        self.transitions.push_back((now, from, to, reason.to_string()));
        if self.transitions.len() > 50 {
            self.transitions.pop_front();
        }

        if to < from {
            info!("RECOVERY: {} -> {} ({})", from, to, reason);
        } else {
            warn!("DEGRADATION: {} -> {} ({})", from, to, reason);
        }
    }

    /// Get recent transitions
    pub fn recent_transitions(&self, count: usize) -> Vec<(DateTime<Utc>, DegradationLevel, DegradationLevel, String)> {
        self.transitions.iter().rev().take(count).cloned().collect()
    }

    /// Get recovery status
    pub fn recovery_status(&self) -> Option<(Duration, Duration)> {
        self.recovery_started_at.map(|started| {
            let elapsed = Utc::now() - started;
            (elapsed, self.required_healthy_duration)
        })
    }
}

impl Default for AutoRecovery {
    fn default() -> Self {
        Self::new()
    }
}

// ==================== Anomaly Tracker ====================

/// Tracks trading anomalies and sends alerts
#[derive(Debug, Clone)]
pub struct AnomalyTracker {
    /// Peak equity value
    peak_equity: f64,
    /// Current equity
    current_equity: f64,
    /// Recent trade outcomes (true = win, false = loss)
    recent_outcomes: VecDeque<bool>,
    /// Position entry times for age tracking
    position_entries: HashMap<String, DateTime<Utc>>,
    /// Last alert times by type (for cooldown)
    last_alerts: HashMap<String, DateTime<Utc>>,
    /// Alert cooldown duration
    alert_cooldown: Duration,
    /// Pending alerts to send
    pending_alerts: Vec<String>,
}

impl AnomalyTracker {
    pub fn new() -> Self {
        Self {
            peak_equity: 0.0,
            current_equity: 0.0,
            recent_outcomes: VecDeque::with_capacity(20),
            position_entries: HashMap::new(),
            last_alerts: HashMap::new(),
            alert_cooldown: Duration::hours(1),
            pending_alerts: Vec::new(),
        }
    }

    /// Update equity and check for drawdown alerts
    pub fn update_equity(&mut self, equity: f64) {
        self.current_equity = equity;
        if equity > self.peak_equity {
            self.peak_equity = equity;
        }

        // Check drawdown > 2%
        if self.peak_equity > 0.0 {
            let drawdown = (self.peak_equity - equity) / self.peak_equity;
            if drawdown > 0.02 {
                self.maybe_alert("drawdown",
                    &format!("⚠️ DRAWDOWN ALERT: {:.2}% from peak (${:.2} -> ${:.2})",
                        drawdown * 100.0, self.peak_equity, equity));
            }
        }
    }

    /// Record a trade outcome
    pub fn record_trade(&mut self, won: bool, symbol: &str) {
        self.recent_outcomes.push_back(won);
        if self.recent_outcomes.len() > 20 {
            self.recent_outcomes.pop_front();
        }

        // Remove from position tracking
        self.position_entries.remove(symbol);

        // Check for 3 consecutive losses
        if self.recent_outcomes.len() >= 3 {
            let last_3: Vec<_> = self.recent_outcomes.iter().rev().take(3).collect();
            if last_3.iter().all(|&&w| !w) {
                self.maybe_alert("consecutive_losses",
                    "⚠️ LOSING STREAK: 3 consecutive losses");
            }
        }

        // Check rolling win rate
        if self.recent_outcomes.len() >= 10 {
            let wins = self.recent_outcomes.iter().filter(|&&w| w).count();
            let win_rate = wins as f64 / self.recent_outcomes.len() as f64;
            if win_rate < 0.40 {
                self.maybe_alert("low_win_rate",
                    &format!("⚠️ LOW WIN RATE: {:.1}% (last {} trades)",
                        win_rate * 100.0, self.recent_outcomes.len()));
            }
        }
    }

    /// Track position entry
    pub fn track_position(&mut self, symbol: &str) {
        self.position_entries.insert(symbol.to_string(), Utc::now());
    }

    /// Check for stale positions (> 24 hours)
    pub fn check_stale_positions(&mut self) -> Vec<(String, Duration)> {
        let now = Utc::now();
        let threshold = Duration::hours(24);
        let mut stale = Vec::new();

        // First pass: collect stale positions
        for (symbol, entry_time) in &self.position_entries {
            let age = now - *entry_time;
            if age > threshold {
                stale.push((symbol.clone(), age));
            }
        }

        // Second pass: send alerts (separate to avoid borrow conflict)
        for (symbol, age) in &stale {
            self.maybe_alert(&format!("stale_position_{}", symbol),
                &format!("⚠️ STALE POSITION: {} held for {:.1} hours without exit",
                    symbol, age.num_minutes() as f64 / 60.0));
        }

        stale
    }

    /// Maybe send alert (respects cooldown)
    fn maybe_alert(&mut self, alert_type: &str, message: &str) {
        let now = Utc::now();

        if let Some(last) = self.last_alerts.get(alert_type) {
            if now - *last < self.alert_cooldown {
                return; // Still in cooldown
            }
        }

        self.last_alerts.insert(alert_type.to_string(), now);
        self.pending_alerts.push(message.to_string());
        warn!("{}", message);
    }

    /// Get and clear pending alerts
    pub fn drain_alerts(&mut self) -> Vec<String> {
        std::mem::take(&mut self.pending_alerts)
    }

    /// Get current stats
    pub fn stats(&self) -> AnomalyStats {
        let win_rate = if self.recent_outcomes.is_empty() {
            1.0
        } else {
            self.recent_outcomes.iter().filter(|&&w| w).count() as f64
                / self.recent_outcomes.len() as f64
        };

        let drawdown = if self.peak_equity > 0.0 {
            (self.peak_equity - self.current_equity) / self.peak_equity
        } else {
            0.0
        };

        AnomalyStats {
            drawdown_pct: drawdown * 100.0,
            win_rate_pct: win_rate * 100.0,
            recent_trades: self.recent_outcomes.len(),
            open_positions: self.position_entries.len(),
            peak_equity: self.peak_equity,
            current_equity: self.current_equity,
        }
    }
}

impl Default for AnomalyTracker {
    fn default() -> Self {
        Self::new()
    }
}

/// Anomaly statistics
#[derive(Debug, Clone)]
pub struct AnomalyStats {
    pub drawdown_pct: f64,
    pub win_rate_pct: f64,
    pub recent_trades: usize,
    pub open_positions: usize,
    pub peak_equity: f64,
    pub current_equity: f64,
}

// ==================== Exposure Monitor ====================

/// Monitors correlation and concentration risk
#[derive(Debug, Clone)]
pub struct ExposureMonitor {
    /// USD exposure from forex positions (positive = long USD, negative = short USD)
    usd_exposure: HashMap<String, f64>,
    /// Net equity exposure by sector
    sector_exposure: HashMap<String, f64>,
    /// Total portfolio value for calculating percentages
    total_portfolio_value: f64,
    /// Alert threshold for single-factor concentration
    alert_threshold: f64,
    /// Block threshold for new trades
    block_threshold: f64,
    /// Pending alerts
    pending_alerts: Vec<String>,
    /// Last alert times
    last_alerts: HashMap<String, DateTime<Utc>>,
}

impl ExposureMonitor {
    pub fn new() -> Self {
        Self {
            usd_exposure: HashMap::new(),
            sector_exposure: HashMap::new(),
            total_portfolio_value: 0.0,
            alert_threshold: 0.50, // 50% triggers alert
            block_threshold: 0.60, // 60% blocks new trades
            pending_alerts: Vec::new(),
            last_alerts: HashMap::new(),
        }
    }

    /// Update portfolio value
    pub fn set_portfolio_value(&mut self, value: f64) {
        self.total_portfolio_value = value;
    }

    /// Track forex position USD exposure
    pub fn update_forex_position(&mut self, symbol: &str, notional_usd: f64, is_long: bool) {
        // For pairs like EUR/USD: long EUR/USD means short USD
        // For pairs like USD/JPY: long USD/JPY means long USD
        let usd_exposure = if symbol.starts_with("USD") {
            if is_long { notional_usd } else { -notional_usd }
        } else if symbol.ends_with("USD") {
            if is_long { -notional_usd } else { notional_usd }
        } else {
            // Cross pairs - no direct USD exposure
            0.0
        };

        if usd_exposure.abs() > 0.01 {
            self.usd_exposure.insert(symbol.to_string(), usd_exposure);
        } else {
            self.usd_exposure.remove(symbol);
        }
    }

    /// Remove forex position
    pub fn remove_forex_position(&mut self, symbol: &str) {
        self.usd_exposure.remove(symbol);
    }

    /// Update equity position
    pub fn update_equity_position(&mut self, sector: &str, notional: f64, is_long: bool) {
        let exposure = if is_long { notional } else { -notional };
        let entry = self.sector_exposure.entry(sector.to_string()).or_insert(0.0);
        *entry += exposure;

        // Clean up zero exposures
        if entry.abs() < 0.01 {
            self.sector_exposure.remove(sector);
        }
    }

    /// Clear equity exposure for a sector
    pub fn clear_sector_exposure(&mut self, sector: &str, amount: f64) {
        if let Some(exposure) = self.sector_exposure.get_mut(sector) {
            *exposure -= amount;
            if exposure.abs() < 0.01 {
                self.sector_exposure.remove(sector);
            }
        }
    }

    /// Calculate total USD exposure percentage
    pub fn usd_exposure_pct(&self) -> f64 {
        if self.total_portfolio_value <= 0.0 {
            return 0.0;
        }
        let total_usd: f64 = self.usd_exposure.values().sum();
        (total_usd / self.total_portfolio_value).abs() * 100.0
    }

    /// Calculate net equity long/short percentage
    pub fn net_equity_exposure_pct(&self) -> f64 {
        if self.total_portfolio_value <= 0.0 {
            return 0.0;
        }
        let total_equity: f64 = self.sector_exposure.values().sum();
        (total_equity / self.total_portfolio_value) * 100.0
    }

    /// Get largest single-factor exposure
    pub fn largest_concentration(&self) -> (String, f64) {
        let mut max_factor = String::from("None");
        let mut max_pct = 0.0;

        if self.total_portfolio_value > 0.0 {
            // Check USD exposure
            let usd_pct = self.usd_exposure_pct();
            if usd_pct > max_pct {
                max_pct = usd_pct;
                max_factor = "USD".to_string();
            }

            // Check sector exposures
            for (sector, &exposure) in &self.sector_exposure {
                let pct = (exposure / self.total_portfolio_value).abs() * 100.0;
                if pct > max_pct {
                    max_pct = pct;
                    max_factor = sector.clone();
                }
            }
        }

        (max_factor, max_pct)
    }

    /// Check if a new trade would exceed concentration limits
    pub fn would_exceed_limit(&self, factor: &str, additional_exposure: f64) -> bool {
        if self.total_portfolio_value <= 0.0 {
            return false;
        }

        let current = if factor == "USD" {
            self.usd_exposure.values().sum::<f64>().abs()
        } else {
            self.sector_exposure.get(factor).copied().unwrap_or(0.0).abs()
        };

        let new_pct = (current + additional_exposure.abs()) / self.total_portfolio_value;
        new_pct > self.block_threshold
    }

    /// Check exposures and generate alerts if needed
    pub fn check_alerts(&mut self) -> Vec<String> {
        let now = Utc::now();
        let cooldown = Duration::hours(1);

        // Check USD concentration
        let usd_pct = self.usd_exposure_pct();
        if usd_pct > self.alert_threshold * 100.0 {
            let should_alert = self.last_alerts.get("usd")
                .map_or(true, |last| now - *last > cooldown);

            if should_alert {
                self.last_alerts.insert("usd".to_string(), now);
                self.pending_alerts.push(
                    format!("⚠️ USD CONCENTRATION: {:.1}% exposure (threshold: {:.0}%)",
                        usd_pct, self.alert_threshold * 100.0)
                );
            }
        }

        // Check sector concentrations
        for (sector, &exposure) in &self.sector_exposure {
            let pct = (exposure / self.total_portfolio_value).abs() * 100.0;
            if pct > self.alert_threshold * 100.0 {
                let alert_key = format!("sector_{}", sector);
                let should_alert = self.last_alerts.get(&alert_key)
                    .map_or(true, |last| now - *last > cooldown);

                if should_alert {
                    self.last_alerts.insert(alert_key, now);
                    self.pending_alerts.push(
                        format!("⚠️ SECTOR CONCENTRATION: {} at {:.1}% exposure",
                            sector, pct)
                    );
                }
            }
        }

        std::mem::take(&mut self.pending_alerts)
    }

    /// Get exposure summary for /exposure command
    pub fn exposure_summary(&self) -> String {
        let mut lines = vec![
            format!("Portfolio Value: ${:.2}", self.total_portfolio_value),
            format!(""),
            format!("USD Exposure:"),
        ];

        if self.usd_exposure.is_empty() {
            lines.push("  (none)".to_string());
        } else {
            for (symbol, &exposure) in &self.usd_exposure {
                lines.push(format!("  {}: ${:.2}", symbol, exposure));
            }
            lines.push(format!("  TOTAL: {:.1}%", self.usd_exposure_pct()));
        }

        lines.push(String::new());
        lines.push("Sector Exposure:".to_string());

        if self.sector_exposure.is_empty() {
            lines.push("  (none)".to_string());
        } else {
            for (sector, &exposure) in &self.sector_exposure {
                let pct = if self.total_portfolio_value > 0.0 {
                    (exposure / self.total_portfolio_value) * 100.0
                } else {
                    0.0
                };
                lines.push(format!("  {}: ${:.2} ({:.1}%)",
                    sector, exposure, pct));
            }
            lines.push(format!("  NET: {:.1}%", self.net_equity_exposure_pct()));
        }

        let (factor, pct) = self.largest_concentration();
        lines.push(String::new());
        lines.push(format!("Largest Concentration: {} at {:.1}%", factor, pct));

        if pct > self.alert_threshold * 100.0 {
            lines.push(format!("⚠️ ABOVE ALERT THRESHOLD ({:.0}%)", self.alert_threshold * 100.0));
        }
        if pct > self.block_threshold * 100.0 {
            lines.push(format!("🛑 ABOVE BLOCK THRESHOLD ({:.0}%)", self.block_threshold * 100.0));
        }

        lines.join("\n")
    }
}

impl Default for ExposureMonitor {
    fn default() -> Self {
        Self::new()
    }
}

// ==================== Failure Record ====================

/// A recorded failure for the failure database
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FailureRecord {
    pub id: i64,
    pub timestamp: DateTime<Utc>,
    pub component: String,
    pub error_type: String,
    pub message: String,
    pub context: FailureContext,
    pub resolved_at: Option<DateTime<Utc>>,
}

/// Context captured at time of failure
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FailureContext {
    pub trading_state: String,
    pub degradation_level: String,
    pub open_positions: Vec<String>,
    pub last_price: Option<f64>,
    pub symbol: Option<String>,
    pub additional: HashMap<String, String>,
}

impl FailureContext {
    pub fn new(state: TradingState, level: DegradationLevel) -> Self {
        Self {
            trading_state: state.to_string(),
            degradation_level: level.to_string(),
            open_positions: Vec::new(),
            last_price: None,
            symbol: None,
            additional: HashMap::new(),
        }
    }

    pub fn with_symbol(mut self, symbol: &str) -> Self {
        self.symbol = Some(symbol.to_string());
        self
    }

    pub fn with_price(mut self, price: f64) -> Self {
        self.last_price = Some(price);
        self
    }

    pub fn with_positions(mut self, positions: Vec<String>) -> Self {
        self.open_positions = positions;
        self
    }

    pub fn with_field(mut self, key: &str, value: &str) -> Self {
        self.additional.insert(key.to_string(), value.to_string());
        self
    }
}

/// In-memory failure database (can be persisted to SQLite)
#[derive(Debug, Clone)]
pub struct FailureDatabase {
    /// All recorded failures
    failures: VecDeque<FailureRecord>,
    /// Next ID
    next_id: i64,
    /// Retention duration
    retention: Duration,
    /// Max entries
    max_entries: usize,
}

impl FailureDatabase {
    pub fn new() -> Self {
        Self {
            failures: VecDeque::with_capacity(1000),
            next_id: 1,
            retention: Duration::days(30),
            max_entries: 1000,
        }
    }

    /// Record a new failure
    pub fn record(&mut self, component: &str, error_type: &str, message: &str, context: FailureContext) -> i64 {
        let id = self.next_id;
        self.next_id += 1;

        let record = FailureRecord {
            id,
            timestamp: Utc::now(),
            component: component.to_string(),
            error_type: error_type.to_string(),
            message: message.to_string(),
            context,
            resolved_at: None,
        };

        error!("FAILURE [{}] {}/{}: {}", id, component, error_type, message);

        self.failures.push_back(record);

        // Prune old entries
        self.prune();

        id
    }

    /// Mark a failure as resolved
    pub fn resolve(&mut self, id: i64) {
        if let Some(record) = self.failures.iter_mut().find(|r| r.id == id) {
            record.resolved_at = Some(Utc::now());
            info!("Failure {} resolved", id);
        }
    }

    /// Prune old entries
    fn prune(&mut self) {
        let cutoff = Utc::now() - self.retention;

        // Remove old entries
        while let Some(front) = self.failures.front() {
            if front.timestamp < cutoff {
                self.failures.pop_front();
            } else {
                break;
            }
        }

        // Enforce max entries
        while self.failures.len() > self.max_entries {
            self.failures.pop_front();
        }
    }

    /// Get recent failures
    pub fn recent(&self, count: usize) -> Vec<&FailureRecord> {
        self.failures.iter().rev().take(count).collect()
    }

    /// Get unresolved failures
    pub fn unresolved(&self) -> Vec<&FailureRecord> {
        self.failures.iter().filter(|r| r.resolved_at.is_none()).collect()
    }

    /// Get failures by component
    pub fn by_component(&self, component: &str) -> Vec<&FailureRecord> {
        self.failures.iter().filter(|r| r.component == component).collect()
    }

    /// Get failure summary for /failures command
    pub fn summary(&self, count: usize) -> String {
        let recent = self.recent(count);

        if recent.is_empty() {
            return "No failures recorded".to_string();
        }

        let mut lines = vec![
            format!("Recent Failures ({} total):", self.failures.len()),
            String::new(),
        ];

        for record in recent {
            let resolved = if record.resolved_at.is_some() { "✓" } else { "✗" };
            let age = Utc::now() - record.timestamp;
            let age_str = if age.num_hours() > 0 {
                format!("{}h ago", age.num_hours())
            } else {
                format!("{}m ago", age.num_minutes())
            };

            lines.push(format!(
                "[{}] {} {}/{}: {}",
                resolved, age_str, record.component, record.error_type,
                truncate_str(&record.message, 50)
            ));
        }

        let unresolved = self.unresolved().len();
        if unresolved > 0 {
            lines.push(String::new());
            lines.push(format!("⚠️ {} unresolved failures", unresolved));
        }

        lines.join("\n")
    }

    /// Get total count
    pub fn count(&self) -> usize {
        self.failures.len()
    }
}

impl Default for FailureDatabase {
    fn default() -> Self {
        Self::new()
    }
}

/// Helper to truncate strings
fn truncate_str(s: &str, max_len: usize) -> String {
    if s.len() <= max_len {
        s.to_string()
    } else {
        format!("{}...", &s[..max_len-3])
    }
}

// ==================== Slippage Tracker ====================

/// Record of a single fill with slippage info
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FillRecord {
    pub timestamp: DateTime<Utc>,
    pub symbol: String,
    pub expected_price: f64,
    pub actual_price: f64,
    pub slippage_pct: f64,
    pub slippage_abs: f64,
    pub quantity: f64,
    pub side: String,
}

/// Tracks slippage across all trades
#[derive(Debug, Clone)]
pub struct SlippageTracker {
    /// All fill records
    fills: VecDeque<FillRecord>,
    /// Slippage by symbol
    by_symbol: HashMap<String, Vec<f64>>,
    /// Alert threshold (percentage)
    alert_threshold: f64,
    /// Pending alerts
    pending_alerts: Vec<String>,
    /// Max records to keep
    max_records: usize,
}

impl SlippageTracker {
    pub fn new() -> Self {
        Self {
            fills: VecDeque::with_capacity(1000),
            by_symbol: HashMap::new(),
            alert_threshold: 0.5, // 0.5%
            pending_alerts: Vec::new(),
            max_records: 1000,
        }
    }

    /// Record a fill with slippage calculation
    pub fn record_fill(
        &mut self,
        symbol: &str,
        expected_price: f64,
        actual_price: f64,
        quantity: f64,
        side: &str,
    ) -> f64 {
        let slippage_abs = actual_price - expected_price;
        let slippage_pct = if expected_price > 0.0 {
            (slippage_abs / expected_price) * 100.0
        } else {
            0.0
        };

        // For buys, positive slippage is bad; for sells, negative is bad
        let adverse_slippage = match side.to_uppercase().as_str() {
            "BUY" | "LONG" => slippage_pct > 0.0,
            "SELL" | "SHORT" => slippage_pct < 0.0,
            _ => slippage_pct.abs() > 0.0,
        };

        let record = FillRecord {
            timestamp: Utc::now(),
            symbol: symbol.to_string(),
            expected_price,
            actual_price,
            slippage_pct,
            slippage_abs,
            quantity,
            side: side.to_string(),
        };

        self.fills.push_back(record);
        if self.fills.len() > self.max_records {
            self.fills.pop_front();
        }

        // Track by symbol
        self.by_symbol
            .entry(symbol.to_string())
            .or_insert_with(Vec::new)
            .push(slippage_pct);

        // Alert on excessive slippage
        if adverse_slippage && slippage_pct.abs() > self.alert_threshold {
            self.pending_alerts.push(format!(
                "⚠️ HIGH SLIPPAGE: {} {:.4} -> {:.4} ({:+.2}%)",
                symbol, expected_price, actual_price, slippage_pct
            ));
            warn!("Excessive slippage on {}: {:.2}%", symbol, slippage_pct);
        }

        slippage_pct
    }

    /// Get average slippage for a symbol
    pub fn average_slippage(&self, symbol: &str) -> Option<f64> {
        self.by_symbol.get(symbol).map(|slippages| {
            if slippages.is_empty() {
                0.0
            } else {
                slippages.iter().sum::<f64>() / slippages.len() as f64
            }
        })
    }

    /// Get position size adjustment factor based on historical slippage
    /// Higher slippage = smaller position size
    pub fn size_adjustment_factor(&self, symbol: &str) -> f64 {
        match self.average_slippage(symbol) {
            Some(avg) if avg.abs() > 0.5 => 0.5,  // High slippage: 50% size
            Some(avg) if avg.abs() > 0.25 => 0.75, // Medium slippage: 75% size
            _ => 1.0, // Normal or no data: full size
        }
    }

    /// Get and clear pending alerts
    pub fn drain_alerts(&mut self) -> Vec<String> {
        std::mem::take(&mut self.pending_alerts)
    }

    /// Get slippage summary for /slippage command
    pub fn summary(&self) -> String {
        let mut lines = vec![
            format!("Slippage Report ({} fills tracked):", self.fills.len()),
            String::new(),
        ];

        if self.by_symbol.is_empty() {
            lines.push("No fills recorded yet".to_string());
        } else {
            let mut symbols: Vec<_> = self.by_symbol.keys().collect();
            symbols.sort();

            for symbol in symbols {
                if let Some(avg) = self.average_slippage(symbol) {
                    let count = self.by_symbol.get(symbol).map_or(0, |v| v.len());
                    let adj = self.size_adjustment_factor(symbol);
                    lines.push(format!(
                        "{}: avg {:.3}% ({} fills) [size adj: {:.0}%]",
                        symbol, avg, count, adj * 100.0
                    ));
                }
            }
        }

        // Overall stats
        let all_slippages: Vec<f64> = self.fills.iter().map(|f| f.slippage_pct).collect();
        if !all_slippages.is_empty() {
            let overall_avg = all_slippages.iter().sum::<f64>() / all_slippages.len() as f64;
            let max_slip = all_slippages.iter().cloned().fold(0.0_f64, f64::max);
            let min_slip = all_slippages.iter().cloned().fold(0.0_f64, f64::min);

            lines.push(String::new());
            lines.push(format!("Overall: avg {:.3}%, range [{:.3}%, {:.3}%]",
                overall_avg, min_slip, max_slip));
        }

        lines.join("\n")
    }
}

impl Default for SlippageTracker {
    fn default() -> Self {
        Self::new()
    }
}

// ==================== Gap Risk Manager ====================

/// Manages gap risk for positions held over weekends/closes
#[derive(Debug, Clone)]
pub struct GapRiskManager {
    /// Current gap risk status by symbol
    gap_risk_status: HashMap<String, GapRiskLevel>,
    /// Pending alerts
    pending_alerts: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GapRiskLevel {
    /// Normal trading hours
    Normal,
    /// Approaching close - reduce size
    Elevated,
    /// Weekend/holiday holding risk
    High,
}

impl GapRiskManager {
    pub fn new() -> Self {
        Self {
            gap_risk_status: HashMap::new(),
            pending_alerts: Vec::new(),
        }
    }

    /// Check gap risk for a symbol and return position size multiplier
    pub fn check_gap_risk(&mut self, symbol: &str, is_forex: bool, is_futures: bool) -> (GapRiskLevel, f64) {
        let now = Utc::now();
        let weekday = now.weekday();
        let hour = now.hour();
        let minute = now.minute();

        // Convert to EST (UTC-5, ignoring DST for simplicity)
        let est_hour = if hour >= 5 { hour - 5 } else { hour + 19 };

        let (level, multiplier) = if is_forex {
            // Forex: reduce after Friday 3 PM EST (20:00 UTC)
            if weekday == chrono::Weekday::Fri && est_hour >= 15 {
                (GapRiskLevel::Elevated, 0.5)
            } else if weekday == chrono::Weekday::Sat || weekday == chrono::Weekday::Sun {
                (GapRiskLevel::High, 0.0) // No forex trading on weekend
            } else {
                (GapRiskLevel::Normal, 1.0)
            }
        } else if is_futures {
            // Futures: reduce within 30 min of close (varies by exchange, using 4 PM EST as default)
            if est_hour == 15 && minute >= 30 {
                (GapRiskLevel::Elevated, 0.5)
            } else if est_hour >= 16 && est_hour < 18 {
                // Post-close period
                (GapRiskLevel::High, 0.25)
            } else if weekday == chrono::Weekday::Fri && est_hour >= 15 {
                (GapRiskLevel::Elevated, 0.5)
            } else {
                (GapRiskLevel::Normal, 1.0)
            }
        } else {
            // Stocks: market hours 9:30 AM - 4:00 PM EST
            if weekday == chrono::Weekday::Sat || weekday == chrono::Weekday::Sun {
                (GapRiskLevel::High, 0.0)
            } else if weekday == chrono::Weekday::Fri && est_hour >= 15 {
                (GapRiskLevel::Elevated, 0.5)
            } else if est_hour >= 16 || est_hour < 9 || (est_hour == 9 && minute < 30) {
                (GapRiskLevel::High, 0.25)
            } else {
                (GapRiskLevel::Normal, 1.0)
            }
        };

        // Update status
        let prev_level = self.gap_risk_status.get(symbol).copied();
        self.gap_risk_status.insert(symbol.to_string(), level);

        // Alert on level changes
        if prev_level != Some(level) && level != GapRiskLevel::Normal {
            self.pending_alerts.push(format!(
                "⚠️ GAP RISK: {} now {:?} (size mult: {:.0}%)",
                symbol, level, multiplier * 100.0
            ));
        }

        (level, multiplier)
    }

    /// Check if we're holding over weekend
    pub fn is_weekend_hold(&self, symbol: &str, position_entry: DateTime<Utc>) -> bool {
        let now = Utc::now();
        let weekday = now.weekday();

        // Check if position was entered before weekend and we're now in weekend
        if weekday == chrono::Weekday::Sat || weekday == chrono::Weekday::Sun {
            let entry_weekday = position_entry.weekday();
            if entry_weekday != chrono::Weekday::Sat && entry_weekday != chrono::Weekday::Sun {
                self.alert_weekend_hold(symbol);
                return true;
            }
        }

        false
    }

    fn alert_weekend_hold(&self, symbol: &str) {
        warn!("Weekend hold detected for {}", symbol);
    }

    /// Get and clear pending alerts
    pub fn drain_alerts(&mut self) -> Vec<String> {
        std::mem::take(&mut self.pending_alerts)
    }

    /// Get gap risk summary for /gaps command
    pub fn summary(&self) -> String {
        let now = Utc::now();
        let weekday = now.weekday();
        let hour = now.hour();
        let est_hour = if hour >= 5 { hour - 5 } else { hour + 19 };

        let mut lines = vec![
            format!("Gap Risk Report:"),
            format!("Current time: {} EST ({} UTC)", est_hour, hour),
            format!("Day: {:?}", weekday),
            String::new(),
        ];

        // Time until forex weekend
        let forex_weekend_risk = if weekday == chrono::Weekday::Fri {
            if est_hour < 15 {
                format!("Forex risk starts in ~{} hours", 15 - est_hour)
            } else {
                "ELEVATED - Friday after 3 PM EST".to_string()
            }
        } else if weekday == chrono::Weekday::Sat || weekday == chrono::Weekday::Sun {
            "HIGH - Weekend".to_string()
        } else {
            "Normal".to_string()
        };
        lines.push(format!("Forex gap risk: {}", forex_weekend_risk));

        // Equity market status
        let equity_status = if weekday == chrono::Weekday::Sat || weekday == chrono::Weekday::Sun {
            "CLOSED - Weekend"
        } else if est_hour >= 16 || est_hour < 9 || (est_hour == 9 && now.minute() < 30) {
            "CLOSED - After hours"
        } else if weekday == chrono::Weekday::Fri && est_hour >= 15 {
            "ELEVATED - Friday close approaching"
        } else {
            "OPEN - Normal trading"
        };
        lines.push(format!("Equity status: {}", equity_status));

        // Per-symbol status
        if !self.gap_risk_status.is_empty() {
            lines.push(String::new());
            lines.push("Per-symbol risk:".to_string());
            for (symbol, level) in &self.gap_risk_status {
                lines.push(format!("  {}: {:?}", symbol, level));
            }
        }

        lines.join("\n")
    }
}

impl Default for GapRiskManager {
    fn default() -> Self {
        Self::new()
    }
}

// ==================== Liquidity Monitor ====================

/// Tracks liquidity and adjusts position sizing
#[derive(Debug, Clone)]
pub struct LiquidityMonitor {
    /// Rolling volume by symbol (last 20 bars)
    volume_history: HashMap<String, VecDeque<u64>>,
    /// Average volume by symbol
    avg_volume: HashMap<String, f64>,
    /// Low volume threshold (% of normal)
    low_volume_threshold: f64,
    /// Max position as fraction of volume
    max_volume_fraction: f64,
    /// Bars to track
    history_bars: usize,
}

impl LiquidityMonitor {
    pub fn new() -> Self {
        Self {
            volume_history: HashMap::new(),
            avg_volume: HashMap::new(),
            low_volume_threshold: 0.10, // 10% of normal = low
            max_volume_fraction: 0.01,  // Max 1% of volume
            history_bars: 20,
        }
    }

    /// Record a bar's volume
    pub fn record_volume(&mut self, symbol: &str, volume: u64) {
        let history = self.volume_history
            .entry(symbol.to_string())
            .or_insert_with(|| VecDeque::with_capacity(self.history_bars + 1));

        history.push_back(volume);
        if history.len() > self.history_bars {
            history.pop_front();
        }

        // Update average
        if !history.is_empty() {
            let sum: u64 = history.iter().sum();
            let avg = sum as f64 / history.len() as f64;
            self.avg_volume.insert(symbol.to_string(), avg);
        }
    }

    /// Get liquidity score (0.0 = no liquidity, 1.0 = normal)
    pub fn liquidity_score(&self, symbol: &str, current_volume: u64) -> f64 {
        if let Some(&avg) = self.avg_volume.get(symbol) {
            if avg > 0.0 {
                let ratio = current_volume as f64 / avg;
                return ratio.min(1.0); // Cap at 1.0
            }
        }
        1.0 // Default to full liquidity if no data
    }

    /// Check if volume is too low to trade
    pub fn is_volume_too_low(&self, symbol: &str, current_volume: u64) -> bool {
        self.liquidity_score(symbol, current_volume) < self.low_volume_threshold
    }

    /// Calculate position size based on liquidity
    pub fn calculate_max_size(&self, symbol: &str, current_volume: u64, price: f64) -> f64 {
        // Max position = max_volume_fraction * current_volume
        let volume_shares = (current_volume as f64 * self.max_volume_fraction).floor();

        // Also consider average volume
        if let Some(&avg) = self.avg_volume.get(symbol) {
            let avg_based = (avg * self.max_volume_fraction).floor();
            return volume_shares.min(avg_based);
        }

        volume_shares
    }

    /// Get size adjustment factor based on liquidity
    pub fn size_adjustment_factor(&self, symbol: &str, current_volume: u64) -> f64 {
        let score = self.liquidity_score(symbol, current_volume);
        if score < self.low_volume_threshold {
            0.0 // Block trade
        } else if score < 0.5 {
            score // Proportional reduction
        } else {
            1.0 // Full size
        }
    }

    /// Get liquidity summary
    pub fn summary(&self) -> String {
        let mut lines = vec![
            "Liquidity Report:".to_string(),
            String::new(),
        ];

        if self.avg_volume.is_empty() {
            lines.push("No volume data recorded".to_string());
        } else {
            let mut symbols: Vec<_> = self.avg_volume.keys().collect();
            symbols.sort();

            for symbol in symbols {
                let avg = self.avg_volume.get(symbol).copied().unwrap_or(0.0);
                let bars = self.volume_history.get(symbol).map_or(0, |h| h.len());
                let max_size = (avg * self.max_volume_fraction).floor() as u64;

                lines.push(format!(
                    "{}: avg vol {:.0} ({} bars) [max pos: {} shares]",
                    symbol, avg, bars, max_size
                ));
            }
        }

        lines.push(String::new());
        lines.push(format!("Low volume threshold: {:.0}%", self.low_volume_threshold * 100.0));
        lines.push(format!("Max position: {:.1}% of volume", self.max_volume_fraction * 100.0));

        lines.join("\n")
    }
}

impl Default for LiquidityMonitor {
    fn default() -> Self {
        Self::new()
    }
}

// ==================== Decision Logger ====================

/// Logged trading decision for backtest validation
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecisionRecord {
    pub timestamp: DateTime<Utc>,
    pub symbol: String,
    pub signal_type: String,
    pub price: f64,
    pub volume: u64,
    pub regime: String,
    pub atr: f64,
    pub support: Option<f64>,
    pub resistance: Option<f64>,
    pub llm_direction: Option<String>,
    pub llm_confidence: Option<f64>,
    pub llm_reasoning: Option<String>,
    pub action_taken: String,
    pub action_reason: String,
    pub position_size: Option<f64>,
    pub degradation_level: String,
    pub error_count: u32,
}

/// Logs all trading decisions for backtest validation
#[derive(Debug, Clone)]
pub struct DecisionLogger {
    /// In-memory buffer of recent decisions
    decisions: VecDeque<DecisionRecord>,
    /// Current day for file rotation
    current_day: Option<chrono::NaiveDate>,
    /// Max decisions in memory
    max_in_memory: usize,
    /// File path base
    log_dir: String,
}

impl DecisionLogger {
    pub fn new(log_dir: &str) -> Self {
        Self {
            decisions: VecDeque::with_capacity(1000),
            current_day: None,
            max_in_memory: 1000,
            log_dir: log_dir.to_string(),
        }
    }

    /// Log a decision
    pub fn log(&mut self, record: DecisionRecord) {
        info!("DECISION: {} {} @ {:.4} -> {} ({})",
            record.signal_type, record.symbol, record.price,
            record.action_taken, record.action_reason);

        self.decisions.push_back(record.clone());
        if self.decisions.len() > self.max_in_memory {
            self.decisions.pop_front();
        }

        // Write to file (append)
        self.append_to_file(&record);
    }

    /// Append a record to the daily file
    fn append_to_file(&mut self, record: &DecisionRecord) {
        let today = Utc::now().date_naive();

        // Check for day change
        if self.current_day != Some(today) {
            self.current_day = Some(today);
            info!("Decision log rotating to new day: {}", today);
        }

        let filename = format!("{}/decisions_{}.jsonl", self.log_dir, today);

        // Try to append to file (create if needed)
        if let Ok(json) = serde_json::to_string(record) {
            use std::fs::OpenOptions;
            use std::io::Write;

            if let Ok(mut file) = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&filename)
            {
                let _ = writeln!(file, "{}", json);
            }
        }
    }

    /// Get recent decisions
    pub fn recent(&self, count: usize) -> Vec<&DecisionRecord> {
        self.decisions.iter().rev().take(count).collect()
    }

    /// Get decisions summary for /decisions command
    pub fn summary(&self, count: usize) -> String {
        let recent = self.recent(count);

        if recent.is_empty() {
            return "No decisions logged yet".to_string();
        }

        let mut lines = vec![
            format!("Recent Decisions ({} total in memory):", self.decisions.len()),
            String::new(),
        ];

        for record in recent {
            let age = Utc::now() - record.timestamp;
            let age_str = if age.num_hours() > 0 {
                format!("{}h ago", age.num_hours())
            } else {
                format!("{}m ago", age.num_minutes())
            };

            lines.push(format!(
                "{}: {} {} @ {:.2} -> {}",
                age_str, record.signal_type, record.symbol,
                record.price, record.action_taken
            ));
            lines.push(format!("  Reason: {}", truncate_str(&record.action_reason, 50)));
        }

        lines.join("\n")
    }
}

impl Default for DecisionLogger {
    fn default() -> Self {
        Self::new("./logs")
    }
}

// ==================== Daily Digest ====================

/// Trading statistics for daily digest
#[derive(Debug, Clone, Default)]
pub struct DailyStats {
    pub date: chrono::NaiveDate,
    pub trades_count: u32,
    pub wins: u32,
    pub losses: u32,
    pub pnl: f64,
    pub starting_equity: f64,
    pub ending_equity: f64,
    pub peak_equity: f64,
    pub max_drawdown: f64,
    pub symbols_traded: Vec<String>,
    pub errors_count: u32,
    pub degradation_events: u32,
}

impl DailyStats {
    pub fn new(date: chrono::NaiveDate, starting_equity: f64) -> Self {
        Self {
            date,
            starting_equity,
            ending_equity: starting_equity,
            peak_equity: starting_equity,
            ..Default::default()
        }
    }

    pub fn win_rate(&self) -> f64 {
        if self.trades_count == 0 {
            0.0
        } else {
            self.wins as f64 / self.trades_count as f64 * 100.0
        }
    }

    pub fn pnl_pct(&self) -> f64 {
        if self.starting_equity > 0.0 {
            (self.ending_equity - self.starting_equity) / self.starting_equity * 100.0
        } else {
            0.0
        }
    }
}

/// Generates daily digest reports
#[derive(Debug, Clone)]
pub struct DailyDigest {
    /// Current day stats
    current_stats: Option<DailyStats>,
    /// Symbol P&L tracking
    symbol_pnl: HashMap<String, f64>,
    /// Last digest sent
    last_digest_sent: Option<DateTime<Utc>>,
    /// Whether trading activity occurred today
    had_activity: bool,
}

impl DailyDigest {
    pub fn new() -> Self {
        Self {
            current_stats: None,
            symbol_pnl: HashMap::new(),
            last_digest_sent: None,
            had_activity: false,
        }
    }

    /// Start a new trading day
    pub fn start_day(&mut self, equity: f64) {
        let today = Utc::now().date_naive();
        self.current_stats = Some(DailyStats::new(today, equity));
        self.symbol_pnl.clear();
        self.had_activity = false;
    }

    /// Record a trade
    pub fn record_trade(&mut self, symbol: &str, pnl: f64, won: bool) {
        self.had_activity = true;

        if let Some(ref mut stats) = self.current_stats {
            stats.trades_count += 1;
            if won {
                stats.wins += 1;
            } else {
                stats.losses += 1;
            }
            stats.pnl += pnl;

            if !stats.symbols_traded.contains(&symbol.to_string()) {
                stats.symbols_traded.push(symbol.to_string());
            }
        }

        // Track per-symbol P&L
        *self.symbol_pnl.entry(symbol.to_string()).or_insert(0.0) += pnl;
    }

    /// Update equity
    pub fn update_equity(&mut self, equity: f64) {
        if let Some(ref mut stats) = self.current_stats {
            stats.ending_equity = equity;
            if equity > stats.peak_equity {
                stats.peak_equity = equity;
            }
            let drawdown = (stats.peak_equity - equity) / stats.peak_equity * 100.0;
            if drawdown > stats.max_drawdown {
                stats.max_drawdown = drawdown;
            }
        }
    }

    /// Record an error
    pub fn record_error(&mut self) {
        if let Some(ref mut stats) = self.current_stats {
            stats.errors_count += 1;
        }
    }

    /// Record a degradation event
    pub fn record_degradation(&mut self) {
        if let Some(ref mut stats) = self.current_stats {
            stats.degradation_events += 1;
        }
    }

    /// Check if it's time to send digest (5 PM EST)
    pub fn should_send_digest(&self) -> bool {
        let now = Utc::now();
        let hour = now.hour();
        let minute = now.minute();

        // 5 PM EST = 22:00 UTC (ignoring DST)
        let is_digest_time = hour == 22 && minute >= 0 && minute < 15;

        // Check if we already sent today
        let already_sent = self.last_digest_sent
            .map(|sent| sent.date_naive() == now.date_naive())
            .unwrap_or(false);

        is_digest_time && !already_sent && self.had_activity
    }

    /// Generate the digest message
    pub fn generate_digest(&mut self, current_positions: &[(String, f64, f64)], degradation_level: &str) -> Option<String> {
        let stats = self.current_stats.as_ref()?;

        if !self.had_activity {
            return None;
        }

        self.last_digest_sent = Some(Utc::now());

        let mut lines = vec![
            "📊 DAILY DIGEST".to_string(),
            format!("Date: {}", stats.date),
            String::new(),
            format!("💰 P&L: ${:.2} ({:+.2}%)", stats.pnl, stats.pnl_pct()),
            format!("📈 Trades: {} ({}W / {}L)", stats.trades_count, stats.wins, stats.losses),
            format!("🎯 Win Rate: {:.1}%", stats.win_rate()),
            format!("📉 Max Drawdown: {:.2}%", stats.max_drawdown),
            String::new(),
        ];

        // Current positions
        if current_positions.is_empty() {
            lines.push("📦 Positions: None".to_string());
        } else {
            lines.push("📦 Current Positions:".to_string());
            for (symbol, qty, pnl) in current_positions {
                lines.push(format!("  {} x{:.0}: ${:+.2}", symbol, qty, pnl));
            }
        }

        lines.push(String::new());

        // Top performers
        let mut sorted_pnl: Vec<_> = self.symbol_pnl.iter().collect();
        sorted_pnl.sort_by(|a, b| b.1.partial_cmp(a.1).unwrap_or(std::cmp::Ordering::Equal));

        if !sorted_pnl.is_empty() {
            lines.push("🏆 Top 3 Performers:".to_string());
            for (symbol, pnl) in sorted_pnl.iter().take(3) {
                lines.push(format!("  {}: ${:+.2}", symbol, pnl));
            }

            if sorted_pnl.len() > 3 {
                lines.push(String::new());
                lines.push("📉 Worst 3:".to_string());
                for (symbol, pnl) in sorted_pnl.iter().rev().take(3) {
                    lines.push(format!("  {}: ${:+.2}", symbol, pnl));
                }
            }
        }

        lines.push(String::new());
        lines.push(format!("⚠️ Errors: {}", stats.errors_count));
        lines.push(format!("🔒 Degradation Level: {}", degradation_level));

        Some(lines.join("\n"))
    }
}

impl Default for DailyDigest {
    fn default() -> Self {
        Self::new()
    }
}

// ==================== LLM Parse Tracker ====================

/// Tracks LLM response parsing success/failure rates
#[derive(Debug, Clone)]
pub struct LlmParseTracker {
    /// Successful parses
    successes: u64,
    /// Failed parses
    failures: u64,
    /// Recent parse results (true = success)
    recent: VecDeque<bool>,
    /// Recent failure reasons
    failure_reasons: VecDeque<(DateTime<Utc>, String)>,
}

impl LlmParseTracker {
    pub fn new() -> Self {
        Self {
            successes: 0,
            failures: 0,
            recent: VecDeque::with_capacity(100),
            failure_reasons: VecDeque::with_capacity(50),
        }
    }

    /// Record a successful parse
    pub fn record_success(&mut self) {
        self.successes += 1;
        self.recent.push_back(true);
        if self.recent.len() > 100 {
            self.recent.pop_front();
        }
    }

    /// Record a failed parse
    pub fn record_failure(&mut self, reason: &str) {
        self.failures += 1;
        self.recent.push_back(false);
        if self.recent.len() > 100 {
            self.recent.pop_front();
        }

        self.failure_reasons.push_back((Utc::now(), reason.to_string()));
        if self.failure_reasons.len() > 50 {
            self.failure_reasons.pop_front();
        }

        warn!("LLM parse failure: {}", reason);
    }

    /// Get success rate (0.0 to 1.0)
    pub fn success_rate(&self) -> f64 {
        let total = self.successes + self.failures;
        if total == 0 {
            1.0 // No data = assume good
        } else {
            self.successes as f64 / total as f64
        }
    }

    /// Get recent success rate (last 100 parses)
    pub fn recent_success_rate(&self) -> f64 {
        if self.recent.is_empty() {
            1.0
        } else {
            let successes = self.recent.iter().filter(|&&s| s).count();
            successes as f64 / self.recent.len() as f64
        }
    }

    /// Get status summary
    pub fn status_summary(&self) -> String {
        format!(
            "LLM Parse: {:.1}% success ({}/{} total, {:.1}% recent)",
            self.success_rate() * 100.0,
            self.successes,
            self.successes + self.failures,
            self.recent_success_rate() * 100.0
        )
    }
}

impl Default for LlmParseTracker {
    fn default() -> Self {
        Self::new()
    }
}

// ==================== Data Source Validator ====================

/// Validation status for an instrument's price data
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataValidationStatus {
    /// Data is valid and consistent
    Valid,
    /// Minor discrepancy (1-2%)
    Warning,
    /// Major discrepancy (>2%) - don't trade
    Suspect,
    /// No secondary data available
    Unverified,
}

/// Record of a price validation check
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PriceValidation {
    pub timestamp: DateTime<Utc>,
    pub symbol: String,
    pub primary_price: f64,
    pub secondary_price: Option<f64>,
    pub diff_pct: Option<f64>,
    pub status: String,
    pub source: String,
}

/// Validates price data against secondary sources
#[derive(Debug, Clone)]
pub struct DataSourceValidator {
    /// Validation results by symbol
    validations: HashMap<String, PriceValidation>,
    /// Suspect instruments (diff > 2%)
    suspect_instruments: HashMap<String, DateTime<Utc>>,
    /// Warning threshold (1%)
    warning_threshold: f64,
    /// Suspect threshold (2%)
    suspect_threshold: f64,
    /// Pending alerts
    pending_alerts: Vec<String>,
    /// Last check time by symbol
    last_check: HashMap<String, DateTime<Utc>>,
    /// Check interval (5 minutes)
    check_interval: Duration,
}

impl DataSourceValidator {
    pub fn new() -> Self {
        Self {
            validations: HashMap::new(),
            suspect_instruments: HashMap::new(),
            warning_threshold: 0.01,  // 1%
            suspect_threshold: 0.02,  // 2%
            pending_alerts: Vec::new(),
            last_check: HashMap::new(),
            check_interval: Duration::minutes(5),
        }
    }

    /// Check if we should validate a symbol (5 min interval)
    pub fn should_check(&self, symbol: &str) -> bool {
        if let Some(last) = self.last_check.get(symbol) {
            Utc::now() - *last >= self.check_interval
        } else {
            true
        }
    }

    /// Record a price validation
    pub fn record_validation(
        &mut self,
        symbol: &str,
        primary_price: f64,
        secondary_price: Option<f64>,
        source: &str,
    ) -> DataValidationStatus {
        let now = Utc::now();
        self.last_check.insert(symbol.to_string(), now);

        let (diff_pct, status) = if let Some(secondary) = secondary_price {
            if secondary > 0.0 && primary_price > 0.0 {
                let diff = ((primary_price - secondary) / secondary).abs();
                let status = if diff > self.suspect_threshold {
                    DataValidationStatus::Suspect
                } else if diff > self.warning_threshold {
                    DataValidationStatus::Warning
                } else {
                    DataValidationStatus::Valid
                };
                (Some(diff * 100.0), status)
            } else {
                (None, DataValidationStatus::Unverified)
            }
        } else {
            (None, DataValidationStatus::Unverified)
        };

        let status_str = match status {
            DataValidationStatus::Valid => "valid",
            DataValidationStatus::Warning => "warning",
            DataValidationStatus::Suspect => "suspect",
            DataValidationStatus::Unverified => "unverified",
        };

        let validation = PriceValidation {
            timestamp: now,
            symbol: symbol.to_string(),
            primary_price,
            secondary_price,
            diff_pct,
            status: status_str.to_string(),
            source: source.to_string(),
        };

        self.validations.insert(symbol.to_string(), validation);

        // Handle status changes
        match status {
            DataValidationStatus::Suspect => {
                if !self.suspect_instruments.contains_key(symbol) {
                    self.suspect_instruments.insert(symbol.to_string(), now);
                    self.pending_alerts.push(format!(
                        "🚨 DATA SUSPECT: {} price differs {:.2}% from {} (primary: {:.4}, secondary: {:.4})",
                        symbol,
                        diff_pct.unwrap_or(0.0),
                        source,
                        primary_price,
                        secondary_price.unwrap_or(0.0)
                    ));
                    warn!("Data suspect for {}: {:.2}% difference", symbol, diff_pct.unwrap_or(0.0));
                }
            }
            DataValidationStatus::Warning => {
                self.pending_alerts.push(format!(
                    "⚠️ DATA WARNING: {} price differs {:.2}% from {}",
                    symbol,
                    diff_pct.unwrap_or(0.0),
                    source
                ));
            }
            DataValidationStatus::Valid => {
                // Clear suspect status if now valid
                if self.suspect_instruments.remove(symbol).is_some() {
                    info!("Data validation restored for {}", symbol);
                }
            }
            _ => {}
        }

        status
    }

    /// Check if instrument is suspect
    pub fn is_suspect(&self, symbol: &str) -> bool {
        self.suspect_instruments.contains_key(symbol)
    }

    /// Get validation status for a symbol
    pub fn get_status(&self, symbol: &str) -> DataValidationStatus {
        if self.suspect_instruments.contains_key(symbol) {
            return DataValidationStatus::Suspect;
        }
        self.validations
            .get(symbol)
            .map(|v| match v.status.as_str() {
                "valid" => DataValidationStatus::Valid,
                "warning" => DataValidationStatus::Warning,
                "suspect" => DataValidationStatus::Suspect,
                _ => DataValidationStatus::Unverified,
            })
            .unwrap_or(DataValidationStatus::Unverified)
    }

    /// Get and clear pending alerts
    pub fn drain_alerts(&mut self) -> Vec<String> {
        std::mem::take(&mut self.pending_alerts)
    }

    /// Get summary for /datacheck command
    pub fn summary(&self) -> String {
        let mut lines = vec![
            "Data Validation Status:".to_string(),
            String::new(),
        ];

        if self.validations.is_empty() {
            lines.push("No validations recorded".to_string());
        } else {
            let mut symbols: Vec<_> = self.validations.keys().collect();
            symbols.sort();

            for symbol in symbols {
                if let Some(v) = self.validations.get(symbol) {
                    let age = Utc::now() - v.timestamp;
                    let age_str = if age.num_minutes() > 0 {
                        format!("{}m ago", age.num_minutes())
                    } else {
                        "just now".to_string()
                    };

                    let status_icon = match v.status.as_str() {
                        "valid" => "✓",
                        "warning" => "⚠️",
                        "suspect" => "🚨",
                        _ => "?",
                    };

                    let diff_str = v.diff_pct
                        .map(|d| format!("{:+.2}%", d))
                        .unwrap_or_else(|| "N/A".to_string());

                    lines.push(format!(
                        "{} {} [{}] diff: {} ({})",
                        status_icon, symbol, v.status, diff_str, age_str
                    ));
                }
            }
        }

        if !self.suspect_instruments.is_empty() {
            lines.push(String::new());
            lines.push("🚨 SUSPECT INSTRUMENTS (no new positions):".to_string());
            for (symbol, since) in &self.suspect_instruments {
                let duration = Utc::now() - *since;
                lines.push(format!("  {} (suspect for {}m)", symbol, duration.num_minutes()));
            }
        }

        lines.join("\n")
    }
}

impl Default for DataSourceValidator {
    fn default() -> Self {
        Self::new()
    }
}

// ==================== LLM Fallback Manager ====================

/// Which LLM source was used
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LlmSource {
    /// Local Ollama
    Ollama,
    /// Mistral API fallback
    MistralApi,
    /// LLM skipped
    Skipped,
}

impl std::fmt::Display for LlmSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LlmSource::Ollama => write!(f, "Ollama"),
            LlmSource::MistralApi => write!(f, "Mistral"),
            LlmSource::Skipped => write!(f, "Skipped"),
        }
    }
}

/// Manages LLM fallback to secondary provider
#[derive(Debug, Clone)]
pub struct LlmFallbackManager {
    /// Mistral API key (if configured)
    mistral_api_key: Option<String>,
    /// Current active source
    current_source: LlmSource,
    /// Fallback events
    fallback_events: VecDeque<(DateTime<Utc>, String)>,
    /// Ollama consecutive failures
    ollama_failures: u32,
    /// Mistral consecutive failures
    mistral_failures: u32,
    /// Failure threshold before fallback
    failure_threshold: u32,
    /// Stats by source
    source_stats: HashMap<String, (u64, u64)>, // (successes, failures)
}

impl LlmFallbackManager {
    pub fn new() -> Self {
        Self {
            mistral_api_key: None,
            current_source: LlmSource::Ollama,
            fallback_events: VecDeque::with_capacity(100),
            ollama_failures: 0,
            mistral_failures: 0,
            failure_threshold: 3,
            source_stats: HashMap::new(),
        }
    }

    /// Configure Mistral API key
    pub fn set_mistral_key(&mut self, key: Option<String>) {
        self.mistral_api_key = key;
        if self.mistral_api_key.is_some() {
            info!("Mistral API fallback configured");
        }
    }

    /// Check if Mistral fallback is available
    pub fn has_fallback(&self) -> bool {
        self.mistral_api_key.is_some()
    }

    /// Get current recommended source
    pub fn get_source(&self) -> LlmSource {
        self.current_source
    }

    /// Record Ollama failure and check if should fallback
    pub fn record_ollama_failure(&mut self, reason: &str) -> bool {
        self.ollama_failures += 1;
        let stats = self.source_stats.entry("ollama".to_string()).or_insert((0, 0));
        stats.1 += 1;

        if self.ollama_failures >= self.failure_threshold && self.has_fallback() {
            self.current_source = LlmSource::MistralApi;
            self.fallback_events.push_back((
                Utc::now(),
                format!("Fallback to Mistral: {} (Ollama failures: {})", reason, self.ollama_failures)
            ));
            if self.fallback_events.len() > 100 {
                self.fallback_events.pop_front();
            }
            warn!("LLM fallback triggered: Ollama -> Mistral ({})", reason);
            return true;
        }

        if self.ollama_failures >= self.failure_threshold && !self.has_fallback() {
            self.current_source = LlmSource::Skipped;
            warn!("LLM disabled: No fallback available after {} failures", self.ollama_failures);
        }

        false
    }

    /// Record Ollama success
    pub fn record_ollama_success(&mut self) {
        self.ollama_failures = 0;
        self.current_source = LlmSource::Ollama;
        let stats = self.source_stats.entry("ollama".to_string()).or_insert((0, 0));
        stats.0 += 1;
    }

    /// Record Mistral failure
    pub fn record_mistral_failure(&mut self, reason: &str) {
        self.mistral_failures += 1;
        let stats = self.source_stats.entry("mistral".to_string()).or_insert((0, 0));
        stats.1 += 1;

        if self.mistral_failures >= self.failure_threshold {
            self.current_source = LlmSource::Skipped;
            self.fallback_events.push_back((
                Utc::now(),
                format!("Mistral also failed: {} - LLM disabled", reason)
            ));
            warn!("LLM disabled: Both Ollama and Mistral failed");
        }
    }

    /// Record Mistral success
    pub fn record_mistral_success(&mut self) {
        self.mistral_failures = 0;
        let stats = self.source_stats.entry("mistral".to_string()).or_insert((0, 0));
        stats.0 += 1;
    }

    /// Reset to Ollama (periodic retry)
    pub fn reset_to_ollama(&mut self) {
        if self.current_source != LlmSource::Ollama {
            info!("Resetting to Ollama (periodic retry)");
            self.current_source = LlmSource::Ollama;
            self.ollama_failures = 0;
            self.mistral_failures = 0;
        }
    }

    /// Get status summary
    pub fn status_summary(&self) -> String {
        let ollama_stats = self.source_stats.get("ollama").copied().unwrap_or((0, 0));
        let mistral_stats = self.source_stats.get("mistral").copied().unwrap_or((0, 0));

        let fallback_status = if self.has_fallback() {
            "available"
        } else {
            "not configured"
        };

        format!(
            "LLM Source: {} | Ollama: {}/{} | Mistral: {}/{} | Fallback: {}",
            self.current_source,
            ollama_stats.0, ollama_stats.0 + ollama_stats.1,
            mistral_stats.0, mistral_stats.0 + mistral_stats.1,
            fallback_status
        )
    }

    /// Get recent fallback events
    pub fn recent_fallbacks(&self, count: usize) -> Vec<(DateTime<Utc>, String)> {
        self.fallback_events.iter().rev().take(count).cloned().collect()
    }
}

impl Default for LlmFallbackManager {
    fn default() -> Self {
        Self::new()
    }
}

// ==================== Backtest Validator ====================

/// Result of a single decision analysis
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecisionAnalysis {
    pub timestamp: DateTime<Utc>,
    pub symbol: String,
    pub llm_recommendation: String,  // "long", "short", "flat"
    pub actual_signal: String,       // What the system wanted to do
    pub action_taken: String,        // What actually happened
    pub outcome_price: Option<f64>,  // Price after some period
    pub entry_price: f64,
    pub was_correct: Option<bool>,   // Did LLM make right call?
    pub hindsight_optimal: String,   // What would have been best
}

/// Daily backtest result
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DailyBacktestResult {
    pub date: chrono::NaiveDate,
    pub total_decisions: u32,
    pub llm_correct: u32,
    pub llm_incorrect: u32,
    pub llm_neutral: u32,  // Could go either way
    pub accuracy_pct: f64,
    pub decisions: Vec<DecisionAnalysis>,
}

/// Validates trading decisions against outcomes
#[derive(Debug, Clone)]
pub struct BacktestValidator {
    /// Pending decisions awaiting outcome
    pending_decisions: HashMap<String, DecisionAnalysis>,
    /// Completed daily results
    daily_results: VecDeque<DailyBacktestResult>,
    /// Rolling 7-day accuracy
    rolling_accuracy: VecDeque<f64>,
    /// Alert threshold (50%)
    accuracy_alert_threshold: f64,
    /// Pending alerts
    pending_alerts: Vec<String>,
    /// Log file path
    log_path: String,
}

impl BacktestValidator {
    pub fn new(log_path: &str) -> Self {
        Self {
            pending_decisions: HashMap::new(),
            daily_results: VecDeque::with_capacity(90),  // 90 days
            rolling_accuracy: VecDeque::with_capacity(7),
            accuracy_alert_threshold: 0.50,
            pending_alerts: Vec::new(),
            log_path: log_path.to_string(),
        }
    }

    /// Record a decision for later analysis
    pub fn record_decision(
        &mut self,
        symbol: &str,
        llm_recommendation: &str,
        actual_signal: &str,
        action_taken: &str,
        entry_price: f64,
    ) {
        let key = format!("{}_{}", symbol, Utc::now().timestamp());
        let analysis = DecisionAnalysis {
            timestamp: Utc::now(),
            symbol: symbol.to_string(),
            llm_recommendation: llm_recommendation.to_string(),
            actual_signal: actual_signal.to_string(),
            action_taken: action_taken.to_string(),
            outcome_price: None,
            entry_price,
            was_correct: None,
            hindsight_optimal: String::new(),
        };
        self.pending_decisions.insert(key, analysis);
    }

    /// Update a decision with outcome
    pub fn record_outcome(&mut self, symbol: &str, outcome_price: f64) {
        // Find matching pending decision for this symbol
        let mut to_complete = Vec::new();
        for (key, decision) in &self.pending_decisions {
            if decision.symbol == symbol && decision.outcome_price.is_none() {
                to_complete.push(key.clone());
            }
        }

        for key in to_complete {
            if let Some(mut decision) = self.pending_decisions.remove(&key) {
                decision.outcome_price = Some(outcome_price);

                // Determine if LLM was correct
                let price_change = (outcome_price - decision.entry_price) / decision.entry_price;
                let was_profitable_long = price_change > 0.001;  // > 0.1%
                let was_profitable_short = price_change < -0.001;

                let llm_rec = decision.llm_recommendation.to_lowercase();
                decision.was_correct = Some(match llm_rec.as_str() {
                    "long" | "buy" => was_profitable_long,
                    "short" | "sell" => was_profitable_short,
                    "flat" | "hold" => price_change.abs() < 0.005, // Flat was right if < 0.5% move
                    _ => false,
                });

                decision.hindsight_optimal = if was_profitable_long {
                    "long".to_string()
                } else if was_profitable_short {
                    "short".to_string()
                } else {
                    "flat".to_string()
                };

                // We'd need to store this for nightly analysis
                // For now, just log it
                info!("Decision outcome: {} {} -> {:.2}% (LLM: {}, correct: {:?})",
                    decision.symbol,
                    decision.llm_recommendation,
                    price_change * 100.0,
                    decision.llm_recommendation,
                    decision.was_correct
                );
            }
        }
    }

    /// Run nightly analysis (call at midnight EST)
    pub fn run_nightly_analysis(&mut self) -> Option<DailyBacktestResult> {
        let today = Utc::now().date_naive();

        // Collect all completed decisions from today
        let mut decisions = Vec::new();
        let mut correct = 0u32;
        let mut incorrect = 0u32;
        let mut neutral = 0u32;

        // In a real implementation, we'd pull from the pending decisions
        // that have outcomes recorded. For now, use placeholder logic.
        let total = decisions.len() as u32;
        let accuracy = if total > 0 {
            correct as f64 / total as f64 * 100.0
        } else {
            50.0  // Default to 50% if no data
        };

        let result = DailyBacktestResult {
            date: today,
            total_decisions: total,
            llm_correct: correct,
            llm_incorrect: incorrect,
            llm_neutral: neutral,
            accuracy_pct: accuracy,
            decisions,
        };

        // Update rolling accuracy
        self.rolling_accuracy.push_back(accuracy);
        if self.rolling_accuracy.len() > 7 {
            self.rolling_accuracy.pop_front();
        }

        // Check 7-day rolling accuracy
        if self.rolling_accuracy.len() >= 7 {
            let avg_accuracy: f64 = self.rolling_accuracy.iter().sum::<f64>()
                / self.rolling_accuracy.len() as f64;
            if avg_accuracy < self.accuracy_alert_threshold * 100.0 {
                self.pending_alerts.push(format!(
                    "⚠️ LLM ACCURACY ALERT: 7-day accuracy is {:.1}% (threshold: {:.0}%)",
                    avg_accuracy, self.accuracy_alert_threshold * 100.0
                ));
            }
        }

        // Store result
        self.daily_results.push_back(result.clone());
        if self.daily_results.len() > 90 {
            self.daily_results.pop_front();
        }

        // Write to log file
        self.write_result(&result);

        Some(result)
    }

    /// Write result to JSONL file
    fn write_result(&self, result: &DailyBacktestResult) {
        if let Ok(json) = serde_json::to_string(result) {
            use std::fs::OpenOptions;
            use std::io::Write;

            let filename = format!("{}/backtest_results.jsonl", self.log_path);
            if let Ok(mut file) = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&filename)
            {
                let _ = writeln!(file, "{}", json);
            }
        }
    }

    /// Get rolling 7-day accuracy
    pub fn rolling_accuracy(&self) -> f64 {
        if self.rolling_accuracy.is_empty() {
            50.0
        } else {
            self.rolling_accuracy.iter().sum::<f64>() / self.rolling_accuracy.len() as f64
        }
    }

    /// Get and clear pending alerts
    pub fn drain_alerts(&mut self) -> Vec<String> {
        std::mem::take(&mut self.pending_alerts)
    }

    /// Get summary for /backtest command
    pub fn summary(&self) -> String {
        let mut lines = vec![
            "LLM Backtest Results:".to_string(),
            String::new(),
        ];

        let rolling = self.rolling_accuracy();
        lines.push(format!("7-Day Rolling Accuracy: {:.1}%", rolling));

        if rolling < self.accuracy_alert_threshold * 100.0 {
            lines.push("⚠️ BELOW THRESHOLD - Consider disabling LLM".to_string());
        }

        lines.push(String::new());
        lines.push("Recent Daily Results:".to_string());

        if self.daily_results.is_empty() {
            lines.push("  No results yet".to_string());
        } else {
            for result in self.daily_results.iter().rev().take(7) {
                lines.push(format!(
                    "  {}: {:.1}% ({}/{} correct)",
                    result.date, result.accuracy_pct,
                    result.llm_correct, result.total_decisions
                ));
            }
        }

        lines.join("\n")
    }
}

impl Default for BacktestValidator {
    fn default() -> Self {
        Self::new("./logs")
    }
}

// ==================== Auto Rule Generator ====================

/// A proposed rule from failure pattern analysis
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProposedRule {
    pub id: String,
    pub created_at: DateTime<Utc>,
    pub pattern_description: String,
    pub proposed_action: String,
    pub failure_count: u32,
    pub example_failures: Vec<String>,
    pub approved: Option<bool>,
    pub approved_at: Option<DateTime<Utc>>,
}

/// Failure pattern detected during analysis
#[derive(Debug, Clone)]
pub struct FailurePattern {
    pub pattern_type: String,  // "time_of_day", "regime", "instrument", "error_type"
    pub pattern_value: String, // e.g., "9:30-9:35 AM", "volatile", "EURUSD", "timeout"
    pub failure_count: u32,
    pub failures: Vec<String>,
}

/// Generates rules from failure patterns
#[derive(Debug, Clone)]
pub struct AutoRuleGenerator {
    /// Pending rule proposals
    pending_proposals: HashMap<String, ProposedRule>,
    /// Historical proposals
    historical_proposals: VecDeque<ProposedRule>,
    /// Minimum failures to trigger proposal
    min_failure_threshold: u32,
    /// Last analysis time
    last_analysis: Option<DateTime<Utc>>,
    /// Pending alerts
    pending_alerts: Vec<String>,
}

impl AutoRuleGenerator {
    pub fn new() -> Self {
        Self {
            pending_proposals: HashMap::new(),
            historical_proposals: VecDeque::with_capacity(100),
            min_failure_threshold: 5,
            last_analysis: None,
            pending_alerts: Vec::new(),
        }
    }

    /// Check if it's time for weekly analysis (Sunday midnight EST)
    pub fn should_run_analysis(&self) -> bool {
        let now = Utc::now();
        // Sunday = 0 in chrono
        if now.weekday() != chrono::Weekday::Sun {
            return false;
        }

        // Check if we already ran today
        if let Some(last) = self.last_analysis {
            if last.date_naive() == now.date_naive() {
                return false;
            }
        }

        // Run at midnight-1AM EST (5-6 AM UTC)
        let hour = now.hour();
        hour >= 5 && hour < 6
    }

    /// Analyze failures and generate rule proposals
    pub fn analyze_failures(&mut self, failures: &[&FailureRecord]) -> Vec<ProposedRule> {
        self.last_analysis = Some(Utc::now());
        let mut proposals = Vec::new();

        // Cluster by time of day
        let mut time_clusters: HashMap<String, Vec<&FailureRecord>> = HashMap::new();
        for failure in failures {
            let hour = failure.timestamp.hour();
            let minute = failure.timestamp.minute();
            // Group into 5-minute windows
            let window = format!("{:02}:{:02}-{:02}:{:02}",
                hour, (minute / 5) * 5,
                hour, ((minute / 5) + 1) * 5);
            time_clusters.entry(window).or_default().push(failure);
        }

        // Check time clusters
        for (time_window, cluster_failures) in &time_clusters {
            if cluster_failures.len() >= self.min_failure_threshold as usize {
                let proposal = self.create_time_based_proposal(time_window, cluster_failures);
                proposals.push(proposal);
            }
        }

        // Cluster by component
        let mut component_clusters: HashMap<String, Vec<&FailureRecord>> = HashMap::new();
        for failure in failures {
            component_clusters.entry(failure.component.clone())
                .or_default()
                .push(failure);
        }

        // Check component clusters
        for (component, cluster_failures) in &component_clusters {
            if cluster_failures.len() >= self.min_failure_threshold as usize {
                // Check for specific error types within component
                let mut error_types: HashMap<String, u32> = HashMap::new();
                for f in cluster_failures {
                    *error_types.entry(f.error_type.clone()).or_insert(0) += 1;
                }

                for (error_type, count) in error_types {
                    if count >= self.min_failure_threshold {
                        let proposal = self.create_error_based_proposal(
                            component,
                            &error_type,
                            count,
                            cluster_failures
                        );
                        proposals.push(proposal);
                    }
                }
            }
        }

        // Store proposals and send alerts
        for proposal in &proposals {
            self.pending_proposals.insert(proposal.id.clone(), proposal.clone());
            self.pending_alerts.push(format!(
                "📋 RULE PROPOSAL [{}]:\n{}\nAction: {}\nUse /approve {} or /reject {}",
                proposal.id,
                proposal.pattern_description,
                proposal.proposed_action,
                proposal.id,
                proposal.id
            ));
        }

        proposals
    }

    fn create_time_based_proposal(&self, time_window: &str, failures: &[&FailureRecord]) -> ProposedRule {
        let id = format!("rule_{}", Utc::now().timestamp());

        // Determine most common failure type
        let mut types: HashMap<String, u32> = HashMap::new();
        for f in failures {
            *types.entry(format!("{}/{}", f.component, f.error_type)).or_insert(0) += 1;
        }
        let common_type = types.iter()
            .max_by_key(|(_, count)| *count)
            .map(|(t, _)| t.clone())
            .unwrap_or_else(|| "unknown".to_string());

        let examples: Vec<String> = failures.iter()
            .take(3)
            .map(|f| truncate_str(&f.message, 50))
            .collect();

        ProposedRule {
            id,
            created_at: Utc::now(),
            pattern_description: format!(
                "{} failures ({}) cluster at {} UTC",
                failures.len(), common_type, time_window
            ),
            proposed_action: format!(
                "Skip {} operations during {} UTC",
                common_type.split('/').next().unwrap_or("affected"),
                time_window
            ),
            failure_count: failures.len() as u32,
            example_failures: examples,
            approved: None,
            approved_at: None,
        }
    }

    fn create_error_based_proposal(
        &self,
        component: &str,
        error_type: &str,
        count: u32,
        failures: &[&FailureRecord]
    ) -> ProposedRule {
        let id = format!("rule_{}", Utc::now().timestamp());

        let examples: Vec<String> = failures.iter()
            .filter(|f| f.error_type == error_type)
            .take(3)
            .map(|f| truncate_str(&f.message, 50))
            .collect();

        ProposedRule {
            id,
            created_at: Utc::now(),
            pattern_description: format!(
                "{} {} errors from {} component",
                count, error_type, component
            ),
            proposed_action: format!(
                "Add circuit breaker for {} {} operations",
                component, error_type
            ),
            failure_count: count,
            example_failures: examples,
            approved: None,
            approved_at: None,
        }
    }

    /// Approve a proposal
    pub fn approve(&mut self, rule_id: &str) -> Option<ProposedRule> {
        if let Some(mut proposal) = self.pending_proposals.remove(rule_id) {
            proposal.approved = Some(true);
            proposal.approved_at = Some(Utc::now());
            info!("Rule {} approved: {}", rule_id, proposal.proposed_action);
            self.historical_proposals.push_back(proposal.clone());
            if self.historical_proposals.len() > 100 {
                self.historical_proposals.pop_front();
            }
            return Some(proposal);
        }
        None
    }

    /// Reject a proposal
    pub fn reject(&mut self, rule_id: &str) -> bool {
        if let Some(mut proposal) = self.pending_proposals.remove(rule_id) {
            proposal.approved = Some(false);
            proposal.approved_at = Some(Utc::now());
            info!("Rule {} rejected: {}", rule_id, proposal.proposed_action);
            self.historical_proposals.push_back(proposal);
            if self.historical_proposals.len() > 100 {
                self.historical_proposals.pop_front();
            }
            return true;
        }
        false
    }

    /// Get pending proposals
    pub fn get_pending(&self) -> Vec<&ProposedRule> {
        self.pending_proposals.values().collect()
    }

    /// Get and clear pending alerts
    pub fn drain_alerts(&mut self) -> Vec<String> {
        std::mem::take(&mut self.pending_alerts)
    }

    /// Get summary
    pub fn summary(&self) -> String {
        let mut lines = vec![
            "Auto Rule Generator:".to_string(),
            String::new(),
        ];

        if self.pending_proposals.is_empty() {
            lines.push("No pending proposals".to_string());
        } else {
            lines.push("Pending Proposals:".to_string());
            for proposal in self.pending_proposals.values() {
                lines.push(format!("  [{}] {}", proposal.id, proposal.pattern_description));
                lines.push(format!("    Action: {}", proposal.proposed_action));
                lines.push(format!("    /approve {} or /reject {}", proposal.id, proposal.id));
            }
        }

        if let Some(last) = self.last_analysis {
            let age = Utc::now() - last;
            lines.push(String::new());
            lines.push(format!("Last analysis: {}h ago", age.num_hours()));
        }

        lines.join("\n")
    }
}

impl Default for AutoRuleGenerator {
    fn default() -> Self {
        Self::new()
    }
}

// ==================== Tests ====================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_trading_state() {
        assert!(TradingState::Running.allows_new_entries());
        assert!(TradingState::Running.allows_exits());

        assert!(!TradingState::Paused.allows_new_entries());
        assert!(TradingState::Paused.allows_exits());

        assert!(!TradingState::Halted.allows_new_entries());
        assert!(!TradingState::Halted.allows_exits());
    }

    #[test]
    fn test_degradation_levels() {
        let mut tracker = ErrorTracker::new();

        assert_eq!(tracker.level(), DegradationLevel::Healthy);

        // Record 3 errors -> CAUTION
        for _ in 0..3 {
            tracker.record_error("test");
        }
        assert_eq!(tracker.level(), DegradationLevel::Caution);

        // Record 2 more -> DEFENSIVE (5 total)
        for _ in 0..2 {
            tracker.record_error("test");
        }
        assert_eq!(tracker.level(), DegradationLevel::Defensive);

        // Record 5 more -> SAFE_MODE (10 total)
        for _ in 0..5 {
            tracker.record_error("test");
        }
        assert_eq!(tracker.level(), DegradationLevel::SafeMode);
    }

    #[test]
    fn test_circuit_breaker() {
        let mut cb = CircuitBreaker::new();

        assert_eq!(cb.state(), CircuitState::Closed);
        assert!(cb.can_attempt());

        // Record failures up to threshold
        for _ in 0..3 {
            cb.record_failure();
        }
        assert_eq!(cb.state(), CircuitState::Open);
        assert!(!cb.can_attempt());

        // Success resets
        cb.record_success();
        assert_eq!(cb.state(), CircuitState::Closed);
        assert!(cb.can_attempt());
    }

    #[test]
    fn test_bar_validation() {
        use rust_decimal_macros::dec;

        let mut validator = BarValidator::new();

        // Valid bar
        let result = validator.validate(
            "AAPL",
            dec!(150.0), dec!(151.0), dec!(149.0), dec!(150.5),
            1000000,
            Some(Utc::now()),
        );
        assert!(matches!(result, BarValidation::Valid));

        // Invalid price (zero)
        let result = validator.validate(
            "AAPL",
            dec!(0.0), dec!(151.0), dec!(149.0), dec!(150.5),
            1000000,
            None,
        );
        assert!(matches!(result, BarValidation::Rejected(BarRejectionReason::InvalidPrice { .. })));

        // Excessive price change (>20%)
        let result = validator.validate(
            "AAPL",
            dec!(200.0), dec!(201.0), dec!(199.0), dec!(200.5),  // 33% jump from 150.5
            1000000,
            None,
        );
        assert!(matches!(result, BarValidation::Rejected(BarRejectionReason::ExcessivePriceChange { .. })));
    }

    #[test]
    fn test_resilience_controller() {
        let mut ctrl = ResilienceController::new();

        assert!(ctrl.can_enter());
        assert_eq!(ctrl.position_size_multiplier(), 1.0);

        // Stop trading
        ctrl.stop("Manual stop");
        assert!(!ctrl.can_enter());
        assert!(ctrl.can_exit());

        // Resume
        ctrl.resume();
        assert!(ctrl.can_enter());

        // Kill
        ctrl.kill("Emergency");
        assert!(!ctrl.can_enter());
        assert!(!ctrl.can_exit());
        assert!(ctrl.should_close_all());
    }
}
