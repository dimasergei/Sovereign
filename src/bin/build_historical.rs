//! Historical Intelligence Index Builder
//!
//! Offline tool to build all historical indices from Dukascopy tick data.
//! Run this before using V4 to pre-compute:
//! - S/R Statistics Database
//! - Pattern Matching Index
//! - Tick Embeddings Index
//!
//! Usage:
//!   cargo run --release --bin build_historical [data_dir] [output_dir]

use anyhow::Result;
use std::time::Instant;

use sovereign::historical::{
    // Data loading
    TickStreamer, OHLCVLoader, supported_symbols, tick_data_path, ohlcv_data_path, pip_value,
    // S/R Stats
    SRStatsBuilder, HistoricalSRDatabase,
    // Pattern Matcher
    PatternExtractor, PatternIndex,
    // Embeddings
    TickEncoder, TickEmbeddingIndex, EmbeddingBuilder,
    TICK_WINDOW_SIZE,
};

/// Default data directory (Dukascopy data location)
const DEFAULT_DATA_DIR: &str = "/Users/dimitrischiau/Downloads/sovereign-v5/dukascopy/data/dukascopy";

/// Default output directory
const DEFAULT_OUTPUT_DIR: &str = "/Users/dimitrischiau/sovereign-v4/data";

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();

    let data_dir = args.get(1).map(|s| s.as_str()).unwrap_or(DEFAULT_DATA_DIR);
    let output_dir = args.get(2).map(|s| s.as_str()).unwrap_or(DEFAULT_OUTPUT_DIR);

    println!("╔══════════════════════════════════════════════════════════════╗");
    println!("║           Historical Intelligence Index Builder              ║");
    println!("╠══════════════════════════════════════════════════════════════╣");
    println!("║ Data source: {}", data_dir);
    println!("║ Output dir:  {}", output_dir);
    println!("╚══════════════════════════════════════════════════════════════╝");
    println!();

    // Ensure output directory exists
    std::fs::create_dir_all(output_dir)?;

    let symbols = supported_symbols();
    let total_start = Instant::now();

    // ═══════════════════════════════════════════════════════════════════════
    // Stage 1: S/R Statistics Database
    // ═══════════════════════════════════════════════════════════════════════
    println!("┌──────────────────────────────────────────────────────────────┐");
    println!("│ Stage 1/3: Building S/R Statistics Database                 │");
    println!("└──────────────────────────────────────────────────────────────┘");

    let sr_start = Instant::now();
    let mut sr_db = HistoricalSRDatabase::new();

    for symbol in &symbols {
        let tick_path = tick_data_path(data_dir, symbol);

        if !std::path::Path::new(&tick_path).exists() {
            println!("  [SKIP] {} - tick file not found at {}", symbol, tick_path);
            continue;
        }

        println!("  [{}] Processing ticks...", symbol);
        let symbol_start = Instant::now();

        // Determine granularity (10 pips)
        let granularity = pip_value(symbol) * 10.0;
        let mut builder = SRStatsBuilder::new(symbol, granularity);

        // Stream and process ticks
        let mut streamer = match TickStreamer::new(&tick_path, symbol) {
            Ok(s) => s,
            Err(e) => {
                println!("    Error opening {}: {}", tick_path, e);
                continue;
            }
        };

        let batch_size = 100_000;
        let mut last_progress = 0u64;

        loop {
            let batch = streamer.next_batch(batch_size);
            if batch.is_empty() {
                break;
            }

            builder.process_ticks(&batch);

            let (processed, levels) = builder.progress();
            if processed - last_progress >= 10_000_000 {
                println!("    {} ticks processed, {} levels tracked", processed, levels);
                last_progress = processed;
            }
        }

        let symbol_db = builder.build();
        let (ticks, levels) = (symbol_db.total_ticks_processed, symbol_db.levels.len());
        println!("    ✓ {} ticks -> {} S/R levels ({:.1}s)",
                 ticks, levels, symbol_start.elapsed().as_secs_f64());

        sr_db.add_symbol(symbol_db);
    }

    // Save S/R database
    let sr_path = format!("{}/sovereign_historical_stats.json", output_dir);
    let sr_json = serde_json::to_string_pretty(&sr_db)?;
    std::fs::write(&sr_path, &sr_json)?;
    println!("\n  Saved: {} ({} symbols, {} total levels)",
             sr_path, sr_db.symbols.len(), sr_db.total_levels());
    println!("  Stage 1 completed in {:.1}s\n", sr_start.elapsed().as_secs_f64());

    // ═══════════════════════════════════════════════════════════════════════
    // Stage 2: Pattern Matching Index
    // ═══════════════════════════════════════════════════════════════════════
    println!("┌──────────────────────────────────────────────────────────────┐");
    println!("│ Stage 2/3: Building Pattern Matching Index                  │");
    println!("└──────────────────────────────────────────────────────────────┘");

    let pattern_start = Instant::now();
    let mut pattern_index = PatternIndex::new();

    for symbol in &symbols {
        let h1_path = ohlcv_data_path(data_dir, symbol, "H1");
        let h4_path = ohlcv_data_path(data_dir, symbol, "H4");
        let d1_path = ohlcv_data_path(data_dir, symbol, "D1");

        // Check if at least H4 exists
        if !std::path::Path::new(&h4_path).exists() {
            println!("  [SKIP] {} - H4 OHLCV not found at {}", symbol, h4_path);
            continue;
        }

        println!("  [{}] Extracting patterns...", symbol);
        let symbol_start = Instant::now();

        // Load OHLCV data
        let h1_bars = OHLCVLoader::load(&h1_path).unwrap_or_default();
        let h4_bars = match OHLCVLoader::load(&h4_path) {
            Ok(bars) => bars,
            Err(e) => {
                println!("    Error loading H4: {}", e);
                continue;
            }
        };
        let d1_bars = OHLCVLoader::load(&d1_path).unwrap_or_default();

        println!("    Loaded {} H1, {} H4, {} D1 bars", h1_bars.len(), h4_bars.len(), d1_bars.len());

        // Extract patterns
        let extractor = PatternExtractor::new(symbol);
        let patterns = extractor.extract_patterns(&h1_bars, &h4_bars, &d1_bars);

        println!("    ✓ {} patterns extracted ({:.1}s)",
                 patterns.len(), symbol_start.elapsed().as_secs_f64());

        pattern_index.add_patterns(symbol, patterns);
    }

    // Save pattern index
    let pattern_path = format!("{}/sovereign_patterns.bin", output_dir);
    let pattern_data = bincode::serialize(&pattern_index)?;
    std::fs::write(&pattern_path, &pattern_data)?;
    println!("\n  Saved: {} ({} patterns)", pattern_path, pattern_index.len());
    println!("  Stage 2 completed in {:.1}s\n", pattern_start.elapsed().as_secs_f64());

    // ═══════════════════════════════════════════════════════════════════════
    // Stage 3: Tick Embeddings Index
    // ═══════════════════════════════════════════════════════════════════════
    println!("┌──────────────────────────────────────────────────────────────┐");
    println!("│ Stage 3/3: Building Tick Embeddings Index                   │");
    println!("└──────────────────────────────────────────────────────────────┘");

    let embedding_start = Instant::now();

    // Create and save encoder (with random initialization for now)
    let encoder = TickEncoder::new();
    let encoder_path = format!("{}/sovereign_encoder.bin", output_dir);
    let encoder_data = bincode::serialize(&encoder)?;
    std::fs::write(&encoder_path, &encoder_data)?;
    println!("  Encoder saved: {}", encoder_path);

    let mut embedding_index = TickEmbeddingIndex::new();

    // Sample interval: every 1000 ticks to keep index manageable
    let sample_interval = 1000;

    for symbol in &symbols {
        let tick_path = tick_data_path(data_dir, symbol);

        if !std::path::Path::new(&tick_path).exists() {
            println!("  [SKIP] {} - tick file not found", symbol);
            continue;
        }

        println!("  [{}] Building embeddings (sample every {} ticks)...", symbol, sample_interval);
        let symbol_start = Instant::now();

        // Load encoder fresh for each symbol
        let encoder: TickEncoder = bincode::deserialize(&encoder_data)?;
        let mut builder = EmbeddingBuilder::new(symbol, encoder, sample_interval);

        // Stream and process ticks in larger batches for embedding
        let mut streamer = match TickStreamer::new(&tick_path, symbol) {
            Ok(s) => s,
            Err(e) => {
                println!("    Error opening {}: {}", tick_path, e);
                continue;
            }
        };

        // Need to accumulate enough ticks for window + future outcome
        let min_batch = TICK_WINDOW_SIZE + 64 + sample_interval;
        let mut tick_buffer = Vec::with_capacity(min_batch * 2);

        let batch_size = 100_000;
        let mut total_ticks = 0u64;

        loop {
            let batch = streamer.next_batch(batch_size);
            if batch.is_empty() {
                break;
            }

            tick_buffer.extend(batch);
            total_ticks += batch_size as u64;

            // Process when buffer is large enough
            if tick_buffer.len() >= min_batch {
                builder.process_ticks(&tick_buffer);
                // Keep last TICK_WINDOW_SIZE + 64 ticks for continuity
                let keep = TICK_WINDOW_SIZE + 64;
                if tick_buffer.len() > keep {
                    tick_buffer.drain(..tick_buffer.len() - keep);
                }
            }

            // Progress update
            if total_ticks % 10_000_000 == 0 {
                println!("    {} ticks processed, {} embeddings", total_ticks, builder.progress());
            }
        }

        let embeddings = builder.build();
        println!("    ✓ {} embeddings ({:.1}s)",
                 embeddings.len(), symbol_start.elapsed().as_secs_f64());

        embedding_index.add_embeddings(symbol, embeddings);
    }

    // Save embedding index
    let embedding_path = format!("{}/sovereign_embeddings.bin", output_dir);
    let embedding_data = bincode::serialize(&embedding_index)?;
    std::fs::write(&embedding_path, &embedding_data)?;
    println!("\n  Saved: {} ({} embeddings)", embedding_path, embedding_index.len());
    println!("  Stage 3 completed in {:.1}s\n", embedding_start.elapsed().as_secs_f64());

    // ═══════════════════════════════════════════════════════════════════════
    // Summary
    // ═══════════════════════════════════════════════════════════════════════
    let total_time = total_start.elapsed().as_secs_f64();
    println!("╔══════════════════════════════════════════════════════════════╗");
    println!("║                    Build Complete                            ║");
    println!("╠══════════════════════════════════════════════════════════════╣");
    println!("║ Total time: {:.1}s", total_time);
    println!("║");
    println!("║ Output files:");
    println!("║   - {}/sovereign_historical_stats.json", output_dir);
    println!("║   - {}/sovereign_patterns.bin", output_dir);
    println!("║   - {}/sovereign_encoder.bin", output_dir);
    println!("║   - {}/sovereign_embeddings.bin", output_dir);
    println!("║");
    println!("║ To use in V4:");
    println!("║   let historical = HistoricalIntelligence::load(\"{}\")?;", output_dir);
    println!("╚══════════════════════════════════════════════════════════════╝");

    Ok(())
}
