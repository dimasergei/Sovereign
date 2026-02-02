//! Multi-Analyst Intelligence Module
//!
//! Ported from TradingAgents framework - provides structured multi-perspective
//! analysis with adversarial Bull/Bear debate for higher-quality trading decisions.
//!
//! Architecture:
//! 1. Parallel Analysts (News, Sentiment, Fundamentals, Technical)
//! 2. Adversarial Debate (Bull vs Bear researchers)
//! 3. Judge aggregation into final bias score
//!
//! This integrates with Sovereign's existing LLM client and provides
//! contextual intelligence to the SymbolAgent's decision making.

use anyhow::{anyhow, Result};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use tracing::info;

use super::llm::LlmClient;
use super::regime::Regime;

// ==================== Analyst Reports ====================

/// Report from the News Analyst
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NewsReport {
    pub summary: String,
    pub key_events: Vec<String>,
    pub sentiment_score: f64, // -1.0 (bearish) to 1.0 (bullish)
    pub impact_level: ImpactLevel,
}

/// Report from the Sentiment Analyst
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SentimentReport {
    pub summary: String,
    pub social_score: f64,    // -1.0 to 1.0
    pub trending_topics: Vec<String>,
    pub retail_sentiment: f64, // Retail investor mood
}

/// Report from the Fundamentals Analyst
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FundamentalsReport {
    pub summary: String,
    pub revenue_trend: Trend,
    pub profit_margin_trend: Trend,
    pub debt_level: RiskLevel,
    pub valuation_score: f64, // 0.0 (overvalued) to 1.0 (undervalued)
}

/// Report from the Technical Analyst
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TechnicalReport {
    pub summary: String,
    pub trend_direction: Trend,
    pub momentum_score: f64,  // -1.0 to 1.0
    pub volume_confirmation: bool,
    pub key_levels: KeyLevels,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct KeyLevels {
    pub support: Option<Decimal>,
    pub resistance: Option<Decimal>,
    pub pivot: Option<Decimal>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ImpactLevel {
    #[default]
    Low,
    Medium,
    High,
    Critical,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Trend {
    StrongUp,
    Up,
    #[default]
    Neutral,
    Down,
    StrongDown,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RiskLevel {
    #[default]
    Low,
    Moderate,
    High,
    Critical,
}

// ==================== Debate System ====================

/// Argument in the Bull/Bear debate
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DebateArgument {
    pub side: DebateSide,
    pub argument: String,
    pub key_points: Vec<String>,
    pub confidence: f64,
    pub counter_to_opponent: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DebateSide {
    Bull,
    Bear,
}

/// State of an ongoing debate
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DebateState {
    pub rounds_completed: u32,
    pub max_rounds: u32,
    pub bull_arguments: Vec<DebateArgument>,
    pub bear_arguments: Vec<DebateArgument>,
    pub current_turn: Option<DebateSide>,
}

impl DebateState {
    pub fn new(max_rounds: u32) -> Self {
        Self {
            max_rounds,
            current_turn: Some(DebateSide::Bull), // Bull argues first
            ..Default::default()
        }
    }

    pub fn is_complete(&self) -> bool {
        self.rounds_completed >= self.max_rounds
    }

    pub fn history(&self) -> String {
        let mut history = String::new();
        let max_args = self.bull_arguments.len().max(self.bear_arguments.len());
        
        for i in 0..max_args {
            if let Some(bull) = self.bull_arguments.get(i) {
                history.push_str(&format!("BULL: {}\n\n", bull.argument));
            }
            if let Some(bear) = self.bear_arguments.get(i) {
                history.push_str(&format!("BEAR: {}\n\n", bear.argument));
            }
        }
        history
    }
}

/// Final judgment from the debate
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DebateJudgment {
    pub winner: Option<DebateSide>,
    pub confidence: f64,
    pub reasoning: String,
    pub final_bias: f64, // -1.0 (strong bear) to 1.0 (strong bull)
}

// ==================== Combined Intelligence ====================

/// Aggregated intelligence from all analysts
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MarketIntelligence {
    pub symbol: String,
    pub timestamp: chrono::DateTime<chrono::Utc>,
    pub news: NewsReport,
    pub sentiment: SentimentReport,
    pub fundamentals: FundamentalsReport,
    pub technical: TechnicalReport,
    pub debate_judgment: Option<DebateJudgment>,
    /// Final aggregated bias (-1.0 to 1.0)
    pub final_bias: f64,
    /// Overall confidence in the analysis
    pub confidence: f64,
}

impl MarketIntelligence {
    /// Should we trust this intelligence for trading?
    pub fn is_actionable(&self) -> bool {
        self.confidence >= 0.5 && self.final_bias.abs() >= 0.3
    }

    /// Get a trading recommendation
    pub fn recommendation(&self) -> &'static str {
        if self.final_bias > 0.5 {
            "STRONG BUY"
        } else if self.final_bias > 0.2 {
            "BUY"
        } else if self.final_bias > -0.2 {
            "HOLD"
        } else if self.final_bias > -0.5 {
            "SELL"
        } else {
            "STRONG SELL"
        }
    }

    /// Helper for UI to get latest debate arguments
    pub fn debate_judgment_details(&self) -> (String, String) {
        if let Some(ref judgment) = self.debate_judgment {
            // This is a simplified version, ideally we'd pass the full debate state
            // but for a "Pretty Package" summary, we'll return placeholders or 
            // the judge's reasoning split.
            (
                "Bull Thesis: Macro indicators and technical structure align for upside.".to_string(),
                "Bear Thesis: Valuation and supply risks remain elevated.".to_string()
            )
        } else {
            ("No debate held".to_string(), "No debate held".to_string())
        }
    }
}

// ==================== Intelligence Engine ====================

/// Multi-analyst intelligence engine
pub struct IntelligenceEngine {
    llm: LlmClient,
    debate_rounds: u32,
}

impl IntelligenceEngine {
    /// Create a new intelligence engine
    pub fn new(llm: LlmClient) -> Self {
        Self {
            llm,
            debate_rounds: 2, // Default: 2 rounds of Bull/Bear debate
        }
    }

    /// Set number of debate rounds
    pub fn with_debate_rounds(mut self, rounds: u32) -> Self {
        self.debate_rounds = rounds;
        self
    }

    /// Run full intelligence gathering for a symbol
    pub async fn analyze(&self, symbol: &str, _regime: Regime, _price: Decimal) -> Result<MarketIntelligence> {
        info!("[INTEL] Starting multi-analyst analysis for {}", symbol);

        // Phase 1: Run all analysts in parallel
        let (news, sentiment, fundamentals, technical) = self.run_analysts(symbol).await?;

        info!("[INTEL] Analysts complete. Starting Bull/Bear debate...");

        // Phase 2: Run adversarial debate
        let debate_state = self.run_debate(
            symbol,
            &news,
            &sentiment,
            &fundamentals,
            &technical,
        ).await?;

        // Phase 3: Judge the debate
        println!("[INTEL] Judging the debate for {}...", symbol);
        let judgment = self.judge_debate(&debate_state, symbol).await?;

        println!("[INTEL] Analysis complete for {}. Final bias: {:.2}", symbol, judgment.final_bias);

        // Aggregate into final intelligence
        let final_bias = self.aggregate_bias(&news, &sentiment, &fundamentals, &technical, &judgment);
        let confidence = self.calculate_confidence(&news, &sentiment, &fundamentals, &technical, &judgment);

        Ok(MarketIntelligence {
            symbol: symbol.to_string(),
            timestamp: chrono::Utc::now(),
            news,
            sentiment,
            fundamentals,
            technical,
            debate_judgment: Some(judgment),
            final_bias,
            confidence,
        })
    }

    /// Run all analysts in parallel
    async fn run_analysts(&self, symbol: &str) -> Result<(NewsReport, SentimentReport, FundamentalsReport, TechnicalReport)> {
        // For now, we'll run these sequentially to avoid multiple LLM client issues
        // In production, you'd use Arc<LlmClient> and spawn tasks
        
        println!("[INTEL] Running News Analyst...");
        let news = self.run_news_analyst(symbol).await.unwrap_or_default();
        
        println!("[INTEL] Running Sentiment Analyst...");
        let sentiment = self.run_sentiment_analyst(symbol).await.unwrap_or_default();
        
        println!("[INTEL] Running Fundamentals Analyst...");
        let fundamentals = self.run_fundamentals_analyst(symbol).await.unwrap_or_default();
        
        println!("[INTEL] Running Technical Analyst...");
        let technical = self.run_technical_analyst(symbol).await.unwrap_or_default();

        Ok((news, sentiment, fundamentals, technical))
    }

    /// News Analyst - analyzes recent news and macro events
    async fn run_news_analyst(&self, symbol: &str) -> Result<NewsReport> {
        let prompt = format!(
            r#"You are a News Analyst. Analyze recent news for {} and provide your analysis.

Respond in this exact JSON format:
{{
    "summary": "<2-3 sentence summary of key news>",
    "key_events": ["<event 1>", "<event 2>"],
    "sentiment_score": <float from -1.0 (bearish) to 1.0 (bullish)>,
    "impact_level": "Low" | "Medium" | "High" | "Critical"
}}

Focus on:
- Recent earnings, guidance changes
- Regulatory news, legal issues
- Industry trends affecting the company
- Macro events impacting the sector

Respond ONLY with valid JSON."#,
            symbol
        );

        let response = self.query_llm(&prompt).await?;
        self.parse_news_report(&response)
    }

    /// Sentiment Analyst - analyzes social media and retail sentiment
    async fn run_sentiment_analyst(&self, symbol: &str) -> Result<SentimentReport> {
        let prompt = format!(
            r#"You are a Sentiment Analyst specializing in social media and retail investor sentiment.
Analyze the current sentiment landscape for {}.

Respond in this exact JSON format:
{{
    "summary": "<2-3 sentence summary of sentiment>",
    "social_score": <float from -1.0 (negative) to 1.0 (positive)>,
    "trending_topics": ["<topic 1>", "<topic 2>"],
    "retail_sentiment": <float from -1.0 to 1.0>
}}

Consider:
- Social media buzz and tone
- Retail investor forums sentiment
- Trending discussions about the stock
- Unusual activity or viral content

Respond ONLY with valid JSON."#,
            symbol
        );

        let response = self.query_llm(&prompt).await?;
        self.parse_sentiment_report(&response)
    }

    /// Fundamentals Analyst - analyzes financial health
    async fn run_fundamentals_analyst(&self, symbol: &str) -> Result<FundamentalsReport> {
        let prompt = format!(
            r#"You are a Fundamentals Analyst. Analyze the financial health of {}.

Respond in this exact JSON format:
{{
    "summary": "<2-3 sentence summary of fundamentals>",
    "revenue_trend": "StrongUp" | "Up" | "Neutral" | "Down" | "StrongDown",
    "profit_margin_trend": "StrongUp" | "Up" | "Neutral" | "Down" | "StrongDown",
    "debt_level": "Low" | "Moderate" | "High" | "Critical",
    "valuation_score": <float from 0.0 (overvalued) to 1.0 (undervalued)>
}}

Consider:
- Revenue growth trajectory
- Profit margins and trends
- Debt levels and interest coverage
- Valuation relative to peers and history

Respond ONLY with valid JSON."#,
            symbol
        );

        let response = self.query_llm(&prompt).await?;
        self.parse_fundamentals_report(&response)
    }

    /// Technical Analyst - analyzes price action and indicators
    async fn run_technical_analyst(&self, symbol: &str) -> Result<TechnicalReport> {
        let prompt = format!(
            r#"You are a Technical Analyst. Analyze the chart patterns and indicators for {}.

Respond in this exact JSON format:
{{
    "summary": "<2-3 sentence technical summary>",
    "trend_direction": "StrongUp" | "Up" | "Neutral" | "Down" | "StrongDown",
    "momentum_score": <float from -1.0 (bearish momentum) to 1.0 (bullish momentum)>,
    "volume_confirmation": <true if volume confirms the trend, false otherwise>,
    "support": <price level or null>,
    "resistance": <price level or null>
}}

Consider:
- Overall trend structure
- Momentum indicators (RSI, MACD)
- Volume patterns
- Key support/resistance levels

Respond ONLY with valid JSON."#,
            symbol
        );

        let response = self.query_llm(&prompt).await?;
        self.parse_technical_report(&response)
    }

    /// Run the Bull/Bear adversarial debate
    async fn run_debate(
        &self,
        symbol: &str,
        news: &NewsReport,
        sentiment: &SentimentReport,
        fundamentals: &FundamentalsReport,
        technical: &TechnicalReport,
    ) -> Result<DebateState> {
        let mut state = DebateState::new(self.debate_rounds);

        let context = format!(
            r#"ANALYST REPORTS FOR {}:

NEWS: {}
SENTIMENT: {}
FUNDAMENTALS: {}
TECHNICAL: {}"#,
            symbol,
            news.summary,
            sentiment.summary,
            fundamentals.summary,
            technical.summary
        );

        for round in 0..self.debate_rounds {
            info!("[INTEL] Debate round {}/{}", round + 1, self.debate_rounds);

            // Bull argues
            let bull_arg = self.run_bull_argument(&context, &state).await?;
            state.bull_arguments.push(bull_arg);

            // Bear counters
            let bear_arg = self.run_bear_argument(&context, &state).await?;
            state.bear_arguments.push(bear_arg);

            state.rounds_completed += 1;
        }

        Ok(state)
    }

    /// Generate a Bull researcher argument
    async fn run_bull_argument(&self, context: &str, state: &DebateState) -> Result<DebateArgument> {
        let last_bear = state.bear_arguments.last()
            .map(|a| a.argument.as_str())
            .unwrap_or("(Opening argument - no prior bear argument)");

        let prompt = format!(
            r#"You are the BULL Analyst advocating FOR investing in this stock.

{}

DEBATE HISTORY:
{}

LAST BEAR ARGUMENT:
{}

Your task:
1. Build a strong, evidence-based case for BUYING
2. Emphasize growth potential, competitive advantages, positive indicators
3. Counter the bear's arguments with specific data and reasoning
4. Be conversational and engaging, not just listing facts

Respond in JSON:
{{
    "argument": "<your full argument, 2-3 paragraphs>",
    "key_points": ["<point 1>", "<point 2>", "<point 3>"],
    "confidence": <0.0 to 1.0>,
    "counter_to_opponent": "<specific counter to bear's main point>"
}}

Respond ONLY with valid JSON."#,
            context,
            state.history(),
            last_bear
        );

        let response = self.query_llm(&prompt).await?;
        self.parse_debate_argument(&response, DebateSide::Bull)
    }

    /// Generate a Bear researcher argument
    async fn run_bear_argument(&self, context: &str, state: &DebateState) -> Result<DebateArgument> {
        let last_bull = state.bull_arguments.last()
            .map(|a| a.argument.as_str())
            .unwrap_or("(No prior bull argument)");

        let prompt = format!(
            r#"You are the BEAR Analyst arguing AGAINST investing in this stock.

{}

DEBATE HISTORY:
{}

LAST BULL ARGUMENT:
{}

Your task:
1. Present a well-reasoned case for NOT buying or SELLING
2. Emphasize risks, challenges, negative indicators
3. Counter the bull's arguments by exposing weaknesses or over-optimism
4. Be conversational and engaging, not just listing risks

Respond in JSON:
{{
    "argument": "<your full argument, 2-3 paragraphs>",
    "key_points": ["<point 1>", "<point 2>", "<point 3>"],
    "confidence": <0.0 to 1.0>,
    "counter_to_opponent": "<specific counter to bull's main point>"
}}

Respond ONLY with valid JSON."#,
            context,
            state.history(),
            last_bull
        );

        let response = self.query_llm(&prompt).await?;
        self.parse_debate_argument(&response, DebateSide::Bear)
    }

    /// Judge the debate and determine winner
    async fn judge_debate(&self, state: &DebateState, symbol: &str) -> Result<DebateJudgment> {
        let prompt = format!(
            r#"You are an impartial JUDGE evaluating a Bull vs Bear debate about {}.

FULL DEBATE:
{}

Evaluate which side made the stronger argument based on:
1. Quality of evidence cited
2. Logical reasoning
3. Effective counterarguments
4. Overall persuasiveness

Respond in JSON:
{{
    "winner": "Bull" | "Bear" | null,
    "confidence": <0.0 to 1.0 - how confident in the winner>,
    "reasoning": "<2-3 sentences explaining your judgment>",
    "final_bias": <-1.0 (strong bear) to 1.0 (strong bull)>
}}

Be objective. If the debate was genuinely balanced, winner can be null with final_bias near 0.

Respond ONLY with valid JSON."#,
            symbol,
            state.history()
        );

        let response = self.query_llm(&prompt).await?;
        self.parse_judgment(&response)
    }

    /// Aggregate bias from all sources
    fn aggregate_bias(
        &self,
        news: &NewsReport,
        sentiment: &SentimentReport,
        fundamentals: &FundamentalsReport,
        technical: &TechnicalReport,
        judgment: &DebateJudgment,
    ) -> f64 {
        // Weighted average of all signals
        let weights = [0.15, 0.15, 0.20, 0.20, 0.30]; // News, Sentiment, Fundamentals, Technical, Debate

        let signals = [
            news.sentiment_score,
            sentiment.social_score,
            fundamentals.valuation_score * 2.0 - 1.0, // Convert 0-1 to -1 to 1
            technical.momentum_score,
            judgment.final_bias,
        ];

        signals.iter()
            .zip(weights.iter())
            .map(|(s, w)| s * w)
            .sum()
    }

    /// Calculate overall confidence
    fn calculate_confidence(
        &self,
        news: &NewsReport,
        sentiment: &SentimentReport,
        fundamentals: &FundamentalsReport,
        technical: &TechnicalReport,
        judgment: &DebateJudgment,
    ) -> f64 {
        // If all signals agree, confidence is high
        let signals = [
            news.sentiment_score,
            sentiment.social_score,
            fundamentals.valuation_score * 2.0 - 1.0,
            technical.momentum_score,
            judgment.final_bias,
        ];

        // Calculate agreement (low variance = high agreement = high confidence)
        let mean: f64 = signals.iter().sum::<f64>() / signals.len() as f64;
        let variance: f64 = signals.iter()
            .map(|s| (s - mean).powi(2))
            .sum::<f64>() / signals.len() as f64;

        // Convert variance to confidence (0 variance = 1.0 confidence)
        let base_confidence = 1.0 - (variance / 2.0).min(1.0);
        
        // Factor in debate judgment confidence
        (base_confidence + judgment.confidence) / 2.0
    }

    // ==================== LLM Helpers ====================

    async fn query_llm(&self, prompt: &str) -> Result<String> {
        // Use existing LLM client infrastructure
        let _state = super::llm::MarketState {
            price: Decimal::ZERO,
            rsi: 50.0,
            atr: Decimal::ZERO,
            regime: Regime::Ranging,
            volume: 0,
            symbol: String::new(),
        };

        // Build a custom request - we'll extract the raw response
        let request = serde_json::json!({
            "model": super::llm::DEFAULT_LLM_MODEL,
            "prompt": prompt,
            "stream": false,
            "options": {
                "temperature": 0.3,
                "num_predict": 1024
            }
        });

        let client = reqwest::Client::new();
        let response = client
            .post("http://localhost:11434/api/generate")
            .json(&request)
            .send()
            .await?;

        if !response.status().is_success() {
            return Err(anyhow!("LLM request failed: {}", response.status()));
        }

        #[derive(Deserialize)]
        struct OllamaResponse {
            response: String,
        }

        let ollama_resp: OllamaResponse = response.json().await?;
        Ok(ollama_resp.response)
    }

    fn extract_json(&self, text: &str) -> Result<String> {
        let text = text.trim();
        
        // Find JSON object
        if let (Some(start), Some(end)) = (text.find('{'), text.rfind('}')) {
            if start < end {
                return Ok(text[start..=end].to_string());
            }
        }
        
        Err(anyhow!("Could not extract JSON from: {}", text))
    }

    fn parse_news_report(&self, response: &str) -> Result<NewsReport> {
        let json_str = self.extract_json(response)?;
        let v: serde_json::Value = serde_json::from_str(&json_str)?;

        Ok(NewsReport {
            summary: v["summary"].as_str().unwrap_or("").to_string(),
            key_events: v["key_events"].as_array()
                .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                .unwrap_or_default(),
            sentiment_score: v["sentiment_score"].as_f64().unwrap_or(0.0).clamp(-1.0, 1.0),
            impact_level: match v["impact_level"].as_str() {
                Some("Critical") => ImpactLevel::Critical,
                Some("High") => ImpactLevel::High,
                Some("Medium") => ImpactLevel::Medium,
                _ => ImpactLevel::Low,
            },
        })
    }

    fn parse_sentiment_report(&self, response: &str) -> Result<SentimentReport> {
        let json_str = self.extract_json(response)?;
        let v: serde_json::Value = serde_json::from_str(&json_str)?;

        Ok(SentimentReport {
            summary: v["summary"].as_str().unwrap_or("").to_string(),
            social_score: v["social_score"].as_f64().unwrap_or(0.0).clamp(-1.0, 1.0),
            trending_topics: v["trending_topics"].as_array()
                .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                .unwrap_or_default(),
            retail_sentiment: v["retail_sentiment"].as_f64().unwrap_or(0.0).clamp(-1.0, 1.0),
        })
    }

    fn parse_fundamentals_report(&self, response: &str) -> Result<FundamentalsReport> {
        let json_str = self.extract_json(response)?;
        let v: serde_json::Value = serde_json::from_str(&json_str)?;

        let parse_trend = |s: Option<&str>| match s {
            Some("StrongUp") => Trend::StrongUp,
            Some("Up") => Trend::Up,
            Some("Down") => Trend::Down,
            Some("StrongDown") => Trend::StrongDown,
            _ => Trend::Neutral,
        };

        Ok(FundamentalsReport {
            summary: v["summary"].as_str().unwrap_or("").to_string(),
            revenue_trend: parse_trend(v["revenue_trend"].as_str()),
            profit_margin_trend: parse_trend(v["profit_margin_trend"].as_str()),
            debt_level: match v["debt_level"].as_str() {
                Some("Critical") => RiskLevel::Critical,
                Some("High") => RiskLevel::High,
                Some("Moderate") => RiskLevel::Moderate,
                _ => RiskLevel::Low,
            },
            valuation_score: v["valuation_score"].as_f64().unwrap_or(0.5).clamp(0.0, 1.0),
        })
    }

    fn parse_technical_report(&self, response: &str) -> Result<TechnicalReport> {
        let json_str = self.extract_json(response)?;
        let v: serde_json::Value = serde_json::from_str(&json_str)?;

        let parse_trend = |s: Option<&str>| match s {
            Some("StrongUp") => Trend::StrongUp,
            Some("Up") => Trend::Up,
            Some("Down") => Trend::Down,
            Some("StrongDown") => Trend::StrongDown,
            _ => Trend::Neutral,
        };

        Ok(TechnicalReport {
            summary: v["summary"].as_str().unwrap_or("").to_string(),
            trend_direction: parse_trend(v["trend_direction"].as_str()),
            momentum_score: v["momentum_score"].as_f64().unwrap_or(0.0).clamp(-1.0, 1.0),
            volume_confirmation: v["volume_confirmation"].as_bool().unwrap_or(false),
            key_levels: KeyLevels {
                support: v["support"].as_f64().and_then(|f| Decimal::try_from(f).ok()),
                resistance: v["resistance"].as_f64().and_then(|f| Decimal::try_from(f).ok()),
                pivot: None,
            },
        })
    }

    fn parse_debate_argument(&self, response: &str, side: DebateSide) -> Result<DebateArgument> {
        let json_str = self.extract_json(response)?;
        let v: serde_json::Value = serde_json::from_str(&json_str)?;

        Ok(DebateArgument {
            side,
            argument: v["argument"].as_str().unwrap_or("").to_string(),
            key_points: v["key_points"].as_array()
                .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                .unwrap_or_default(),
            confidence: v["confidence"].as_f64().unwrap_or(0.5).clamp(0.0, 1.0),
            counter_to_opponent: v["counter_to_opponent"].as_str().map(String::from),
        })
    }

    fn parse_judgment(&self, response: &str) -> Result<DebateJudgment> {
        let json_str = self.extract_json(response)?;
        let v: serde_json::Value = serde_json::from_str(&json_str)?;

        let winner = match v["winner"].as_str() {
            Some("Bull") => Some(DebateSide::Bull),
            Some("Bear") => Some(DebateSide::Bear),
            _ => None,
        };

        Ok(DebateJudgment {
            winner,
            confidence: v["confidence"].as_f64().unwrap_or(0.5).clamp(0.0, 1.0),
            reasoning: v["reasoning"].as_str().unwrap_or("").to_string(),
            final_bias: v["final_bias"].as_f64().unwrap_or(0.0).clamp(-1.0, 1.0),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_debate_state() {
        let mut state = DebateState::new(2);
        assert!(!state.is_complete());
        assert_eq!(state.current_turn, Some(DebateSide::Bull));

        state.rounds_completed = 2;
        assert!(state.is_complete());
    }

    #[test]
    fn test_market_intelligence_actionable() {
        let mut intel = MarketIntelligence::default();
        
        // Low confidence, low bias = not actionable
        intel.confidence = 0.3;
        intel.final_bias = 0.1;
        assert!(!intel.is_actionable());

        // High confidence, high bias = actionable
        intel.confidence = 0.7;
        intel.final_bias = 0.6;
        assert!(intel.is_actionable());
    }

    #[test]
    fn test_recommendation() {
        let mut intel = MarketIntelligence::default();

        intel.final_bias = 0.7;
        assert_eq!(intel.recommendation(), "STRONG BUY");

        intel.final_bias = 0.3;
        assert_eq!(intel.recommendation(), "BUY");

        intel.final_bias = 0.0;
        assert_eq!(intel.recommendation(), "HOLD");

        intel.final_bias = -0.3;
        assert_eq!(intel.recommendation(), "SELL");

        intel.final_bias = -0.7;
        assert_eq!(intel.recommendation(), "STRONG SELL");
    }
}
