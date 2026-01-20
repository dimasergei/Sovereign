//! Historical Intelligence System
//!
//! This module provides three stages of historical market intelligence:
//!
//! 1. **S/R Statistics** - Historical bounce/breakdown rates for S/R levels
//! 2. **Pattern Matching** - Similar historical setups and their outcomes
//! 3. **Tick Embeddings** - Neural-encoded market states with nearest-neighbor retrieval
//!
//! All data is derived from 10 years of Dukascopy tick data across 8 forex pairs.

pub mod session;
pub mod data_loader;
pub mod sr_stats;
pub mod pattern_matcher;
pub mod tick_embeddings;

// Re-export commonly used types
pub use session::{TradingSession, get_session, get_session_from_hour};
pub use data_loader::{
    Tick, OHLCV, TickStreamer, OHLCVLoader, pip_value,
    supported_symbols, tick_data_path, ohlcv_data_path,
};
pub use sr_stats::{
    SRStatistics, SymbolSRDatabase, HistoricalSRDatabase,
    HistoricalStats, SRStatsBuilder, TouchEvent,
};
pub use pattern_matcher::{
    PatternSignature, PatternOutcome, HistoricalPattern, MarketContext,
    PatternIndex, PatternMatcher, HistoricalMatch, PatternMatchSummary,
    PatternExtractor,
};
pub use tick_embeddings::{
    TickWindow, TickEmbedding, FutureOutcome, TickEncoder,
    TickEmbeddingIndex, EmbeddingEngine, SimilarState,
    EmbeddingBuilder, TICK_WINDOW_SIZE, EMBEDDING_DIM,
};
