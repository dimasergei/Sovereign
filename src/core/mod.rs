//! Core trading logic
//!
//! This module implements the "lossless" trading algorithm based on
//! pftq's Tech Trader philosophy:
//!
//! - No parameters, no thresholds
//! - Pure counting-based S/R detection
//! - Volume capitulation for entry signals
//! - One independent agent per symbol

pub mod types;
pub mod sr;
pub mod capitulation;
pub mod agent;
pub mod health;
pub mod regime;
pub mod metalearner;
pub mod learner;
pub mod transfer;
pub mod moe;
pub mod weakness;
pub mod causality;
pub mod worldmodel;
pub mod counterfactual;
pub mod monitor;
pub mod sequence;
pub mod embeddings;
pub mod consolidation;
pub mod transferability;
pub mod selfmod;
pub mod codegen;
pub mod foundation;
pub mod sharded_memory;
pub mod streaming;
pub mod llm;
pub mod resilience;
pub mod historical;
pub mod intelligence;

// Re-export commonly used types
pub use agent::{SymbolAgent, AgentSignal, Signal, Side, Position, EntryContext};
pub use health::HealthMonitor;
pub use regime::{Regime, RegimeDetector};
pub use metalearner::{MetaLearner, AdaptationResult};
pub use learner::{Calibrator, ConfidenceCalibrator, TradeOutcome};
pub use transfer::{TransferManager, AssetCluster, get_cluster};
pub use moe::{MixtureOfExperts, Expert};
pub use weakness::{WeaknessAnalyzer, Weakness, WeaknessType};
pub use causality::{
    CausalAnalyzer, CausalGraph, CausalRelationship, CausalDirection,
    // Do-calculus types
    InterventionType, CausalQuery, QueryResult, EstimationMethod,
    CausalModel, StructuralEquation, DoCalculusEngine, DoRule,
    blocks_backdoor, find_minimal_adjustment,
};
pub use worldmodel::{WorldModel, MarketState, TransitionModel, Action, SimPosition, SimulationResult, PriceForecast, PositionDirection};
pub use counterfactual::{CounterfactualAnalyzer, CounterfactualResult, TradingInsight, InsightType, TradeForAnalysis, Direction};
pub use monitor::{AGIMonitor, AGIMetrics, AGIReport, PerformanceMetrics, SystemHealth, ExpertStats};
pub use sequence::{LSTMCell, SequenceEncoder, MarketFeatures, RegimePredictor};
pub use embeddings::{VectorIndex, TradeEmbedding, TradeContext, EmbeddingModel, IndexType, cosine_similarity};
pub use consolidation::{MemoryConsolidator, MemoryTier, Episode, EpisodeContext, Pattern, MemoryStats, ImportanceScorer, PatternExtractor};
pub use transferability::{
    TransferabilityPredictor, TransferabilityScore, SymbolProfile, TransferOutcome,
    // Negative transfer detection
    PerformanceSnapshot, TransferImpact, GraylistEntry, TransferImpactPredictor,
    TransferVerdict, MetricsChange, BlockReason, TransferEvaluation, NegativeTransferDetector,
};
pub use selfmod::{
    SelfModificationEngine, Constitution, ConstitutionalGuard, RuleEngine,
    TradingRule, RuleCondition, RuleAction, RuleContext, RulePerformance,
    ModificationType, Creator, ApprovalStatus, PendingModification, AppliedModification,
};
pub use codegen::{
    CodeDeployer, CodeGenerator, GeneratedCode, CodeType, Expression, EvalContext,
    Sandbox, SafetyViolation, CompareOp, evaluate, evaluate_bool,
    TestResults, BacktestResults, CodePerformance, DeploymentStatus, DeploymentRecord,
};
pub use foundation::{
    TimeSeriesFoundation, FoundationModelType, TimeSeriesTokenizer,
    FoundationWeights, TransformerLayer, MultiHeadAttention, FeedForward, LayerNorm,
    ForecastDistribution, FoundationTransfer,
};
pub use sharded_memory::{
    ShardConfig, ShardKey, ShardingStrategy, ShardRouter,
    MemoryShard, MemoryEntry, EntryType, MemoryQuery, QueryOrder,
    ShardedMemory, GlobalIndex, WriteBuffer, QueryCache,
    ImportanceUpdater, ShardedMemoryStats,
};
pub use streaming::{
    StreamingUpdate, UpdateType, UpdatePayload, StreamBuffer,
    OnlineLearner, WALEntry, WALOperation, WriteAheadLog,
    StreamingMemory, RealTimeIndex, BloomFilter, FastRetrieval,
    StreamingCoordinator, StreamingStats,
    TradeContext as StreamingTradeContext, TradeOutcome as StreamingTradeOutcome,
    Direction as StreamingDirection, PriceData, SignalData, ExitReason,
};
pub use llm::{
    LlmClient, MarketState as LlmMarketState, TradingDecision,
    Direction as LlmDirection, DEFAULT_LLM_MODEL,
};
pub use resilience::{
    TradingState, DegradationLevel, ErrorTracker,
    CircuitBreaker, CircuitState,
    BarValidator, BarValidation, BarRejectionReason,
    ResilienceController,
    // Resilience features
    LlmCircuitBreaker, AutoRecovery,
    AnomalyTracker, AnomalyStats,
    ExposureMonitor,
    FailureDatabase, FailureRecord, FailureContext,
    // Additional features
    SlippageTracker, FillRecord,
    GapRiskManager, GapRiskLevel,
    LiquidityMonitor,
    DecisionLogger, DecisionRecord,
    DailyDigest, DailyStats,
    LlmParseTracker,
    // Advanced features
    DataSourceValidator, DataValidationStatus, PriceValidation,
    LlmFallbackManager, LlmSource,
    BacktestValidator, DailyBacktestResult, DecisionAnalysis,
    AutoRuleGenerator, ProposedRule, FailurePattern,
};
pub use historical::{
    HistoricalIntelligence, HistoricalContext, AggregateSignal,
};
pub use intelligence::{
    IntelligenceEngine, MarketIntelligence,
    NewsReport, SentimentReport, FundamentalsReport, TechnicalReport,
    DebateState, DebateArgument, DebateSide, DebateJudgment,
    ImpactLevel, Trend, RiskLevel,
};
