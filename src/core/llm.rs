//! LLM-based trading decision engine
//!
//! Interfaces with a local Ollama instance for trading decisions.
//! Default model: deepseek-r1:14b (optimized for financial reasoning)
//!
//! To change the model, run: ollama pull <model-name>
//! Recommended models for 16GB RAM:
//!   - deepseek-r1:14b (best for finance)
//!   - qwen2.5:14b (good all-rounder)
//!   - mistral:7b (fast and efficient)

use anyhow::{anyhow, Result};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::regime::Regime;
use super::historical::{HistoricalContext, AggregateSignal};

/// Default LLM model for trading decisions
/// Change this to use a different Ollama model
/// Recommended for 16GB RAM: deepseek-r1:14b, qwen2.5:14b, mistral:7b
pub const DEFAULT_LLM_MODEL: &str = "deepseek-r1:14b";

/// Market state sent to the LLM for analysis
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarketState {
    /// Current price
    pub price: Decimal,
    /// Relative Strength Index (0-100)
    pub rsi: f64,
    /// Average True Range (volatility measure)
    pub atr: Decimal,
    /// Current market regime
    pub regime: Regime,
    /// Current volume
    pub volume: u64,
    /// Symbol being analyzed
    pub symbol: String,
}

/// Trading direction from the LLM
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Direction {
    Long,
    Short,
    Flat,
}

impl std::fmt::Display for Direction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Direction::Long => write!(f, "LONG"),
            Direction::Short => write!(f, "SHORT"),
            Direction::Flat => write!(f, "FLAT"),
        }
    }
}

impl Direction {
    /// Parse direction from string (case-insensitive)
    pub fn from_str(s: &str) -> Option<Self> {
        match s.to_uppercase().trim() {
            "LONG" | "BUY" => Some(Direction::Long),
            "SHORT" | "SELL" => Some(Direction::Short),
            "FLAT" | "HOLD" | "NEUTRAL" | "NONE" => Some(Direction::Flat),
            _ => None,
        }
    }
}

/// Structured trading decision from the LLM
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TradingDecision {
    /// Trading direction
    pub direction: Direction,
    /// Position size as fraction of Kelly criterion (0.0 to 1.0)
    pub kelly_fraction: f64,
    /// Stop loss price
    pub stop_loss: Option<Decimal>,
    /// Confidence level (0.0 to 1.0)
    pub confidence: f64,
    /// Reasoning from the model
    pub reasoning: String,
}

impl TradingDecision {
    /// Create a flat/no-trade decision
    pub fn flat(reasoning: &str) -> Self {
        Self {
            direction: Direction::Flat,
            kelly_fraction: 0.0,
            stop_loss: None,
            confidence: 0.0,
            reasoning: reasoning.to_string(),
        }
    }
}

/// Ollama API request format
#[derive(Debug, Serialize)]
struct OllamaRequest {
    model: String,
    prompt: String,
    stream: bool,
    options: OllamaOptions,
}

#[derive(Debug, Serialize)]
struct OllamaOptions {
    temperature: f32,
    num_predict: i32,
}

/// Ollama API response format
#[derive(Debug, Deserialize)]
struct OllamaResponse {
    response: String,
    done: bool,
}

/// LLM client for trading decisions
#[derive(Clone)]
pub struct LlmClient {
    client: reqwest::Client,
    base_url: String,
    model: String,
}

impl LlmClient {
    /// Create a new LLM client with default Ollama settings
    pub fn new() -> Self {
        Self {
            client: reqwest::Client::new(),
            base_url: "http://localhost:11434".to_string(),
            model: DEFAULT_LLM_MODEL.to_string(),
        }
    }

    /// Create a new LLM client with custom URL and model
    pub fn with_config(base_url: &str, model: &str) -> Self {
        Self {
            client: reqwest::Client::new(),
            base_url: base_url.to_string(),
            model: model.to_string(),
        }
    }

    /// Generate a trading decision from market state
    pub async fn get_decision(&self, state: &MarketState) -> Result<TradingDecision> {
        let prompt = self.build_prompt(state);
        let response = self.query_ollama(&prompt).await?;
        self.parse_response(&response, state)
    }

    /// Generate a trading decision with historical context
    pub async fn get_decision_with_history(
        &self,
        state: &MarketState,
        historical: &HistoricalContext,
    ) -> Result<TradingDecision> {
        let prompt = self.build_prompt_with_history(state, historical);
        let response = self.query_ollama(&prompt).await?;
        self.parse_response(&response, state)
    }

    /// Build the prompt for the LLM
    fn build_prompt(&self, state: &MarketState) -> String {
        format!(
            r#"You are a trading decision engine. Analyze the following market state and provide a trading decision.

MARKET STATE:
- Symbol: {}
- Price: {}
- RSI: {:.2}
- ATR: {}
- Regime: {}
- Volume: {}

Based on this market state, provide your trading decision in the following JSON format:
{{
    "direction": "LONG" | "SHORT" | "FLAT",
    "kelly_fraction": <float 0.0-1.0>,
    "stop_loss": <price or null>,
    "confidence": <float 0.0-1.0>,
    "reasoning": "<brief explanation>"
}}

Rules:
- kelly_fraction is the fraction of the Kelly criterion to use (0.25 = quarter Kelly, 0.5 = half Kelly, etc.)
- stop_loss should be based on ATR (typically 2-3x ATR from entry)
- For FLAT direction, kelly_fraction should be 0.0
- Confidence reflects how certain you are in this decision

Respond ONLY with the JSON object, no additional text."#,
            state.symbol,
            state.price,
            state.rsi,
            state.atr,
            state.regime,
            state.volume
        )
    }

    /// Build prompt with historical intelligence context
    fn build_prompt_with_history(&self, state: &MarketState, historical: &HistoricalContext) -> String {
        format!(
            r#"You are a trading decision engine with access to 10 years of historical market intelligence.

CURRENT MARKET STATE:
- Symbol: {}
- Price: {}
- RSI: {:.2}
- ATR: {}
- Regime: {}
- Volume: {}

=== HISTORICAL INTELLIGENCE ===

{}

{}

{}

AGGREGATE HISTORICAL SIGNAL:
- Bullish probability: {:.1}%
- Signal confidence: {:.1}%
- Based on {} pattern matches and {} similar tick states
- Direction: {}

Based on the current market state AND the historical intelligence, provide your trading decision.
Consider:
1. Historical S/R level behavior (bounce rates, session biases)
2. Similar pattern outcomes from the past 10 years
3. Tick-level embedding similarity for regime prediction

Provide your decision in JSON format:
{{
    "direction": "LONG" | "SHORT" | "FLAT",
    "kelly_fraction": <float 0.0-1.0>,
    "stop_loss": <price or null>,
    "confidence": <float 0.0-1.0>,
    "reasoning": "<explanation incorporating historical evidence>"
}}

Rules:
- Use historical win rates to inform position sizing (kelly_fraction)
- Factor in S/R bounce rates for stop loss placement
- If historical signal and current setup align, increase confidence
- If they conflict, reduce confidence or stay FLAT

Respond ONLY with the JSON object."#,
            state.symbol,
            state.price,
            state.rsi,
            state.atr,
            state.regime,
            state.volume,
            historical.sr_context,
            historical.pattern_context,
            historical.embedding_context,
            historical.aggregate_signal.bullish_probability * 100.0,
            historical.aggregate_signal.confidence * 100.0,
            historical.aggregate_signal.pattern_matches,
            historical.aggregate_signal.similar_states,
            historical.aggregate_signal.direction(),
        )
    }

    /// Query the Ollama API
    async fn query_ollama(&self, prompt: &str) -> Result<String> {
        let request = OllamaRequest {
            model: self.model.clone(),
            prompt: prompt.to_string(),
            stream: false,
            options: OllamaOptions {
                temperature: 0.1, // Low temperature for consistent decisions
                num_predict: 256,
            },
        };

        let response = self
            .client
            .post(format!("{}/api/generate", self.base_url))
            .json(&request)
            .send()
            .await?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(anyhow!("Ollama API error: {} - {}", status, body));
        }

        let ollama_response: OllamaResponse = response.json().await?;
        Ok(ollama_response.response)
    }

    /// Parse the LLM response into a TradingDecision
    fn parse_response(&self, response: &str, state: &MarketState) -> Result<TradingDecision> {
        // Try to extract JSON from the response
        let json_str = self.extract_json(response)?;

        // Parse the JSON
        let parsed: serde_json::Value = serde_json::from_str(&json_str)
            .map_err(|e| anyhow!("Failed to parse LLM response as JSON: {}", e))?;

        // Extract direction
        let direction_str = parsed["direction"]
            .as_str()
            .ok_or_else(|| anyhow!("Missing 'direction' field"))?;
        let direction = Direction::from_str(direction_str)
            .ok_or_else(|| anyhow!("Invalid direction: {}", direction_str))?;

        // Extract kelly_fraction
        let kelly_fraction = parsed["kelly_fraction"]
            .as_f64()
            .unwrap_or(0.0)
            .clamp(0.0, 1.0);

        // Extract stop_loss
        let stop_loss = if parsed["stop_loss"].is_null() {
            None
        } else if let Some(sl) = parsed["stop_loss"].as_f64() {
            Some(Decimal::try_from(sl).unwrap_or(state.price))
        } else if let Some(sl_str) = parsed["stop_loss"].as_str() {
            sl_str.parse::<Decimal>().ok()
        } else {
            None
        };

        // Extract confidence
        let confidence = parsed["confidence"]
            .as_f64()
            .unwrap_or(0.5)
            .clamp(0.0, 1.0);

        // Extract reasoning
        let reasoning = parsed["reasoning"]
            .as_str()
            .unwrap_or("No reasoning provided")
            .to_string();

        Ok(TradingDecision {
            direction,
            kelly_fraction,
            stop_loss,
            confidence,
            reasoning,
        })
    }

    /// Extract JSON from potentially noisy LLM output
    fn extract_json(&self, text: &str) -> Result<String> {
        // Try to find JSON object in the response
        let text = text.trim();

        // If it starts with {, try parsing directly
        if text.starts_with('{') {
            if let Some(end) = find_matching_brace(text) {
                return Ok(text[..=end].to_string());
            }
        }

        // Look for JSON in markdown code blocks
        if let Some(start) = text.find("```json") {
            let json_start = start + 7;
            if let Some(end) = text[json_start..].find("```") {
                return Ok(text[json_start..json_start + end].trim().to_string());
            }
        }

        // Look for JSON in generic code blocks
        if let Some(start) = text.find("```") {
            let code_start = start + 3;
            // Skip language identifier if present
            let content_start = text[code_start..]
                .find('\n')
                .map(|i| code_start + i + 1)
                .unwrap_or(code_start);
            if let Some(end) = text[content_start..].find("```") {
                return Ok(text[content_start..content_start + end].trim().to_string());
            }
        }

        // Last resort: find first { and last }
        if let (Some(start), Some(end)) = (text.find('{'), text.rfind('}')) {
            if start < end {
                return Ok(text[start..=end].to_string());
            }
        }

        Err(anyhow!("Could not extract JSON from response: {}", text))
    }

    /// Check if Ollama is available
    pub async fn health_check(&self) -> Result<bool> {
        let response = self
            .client
            .get(format!("{}/api/tags", self.base_url))
            .send()
            .await;

        match response {
            Ok(resp) => Ok(resp.status().is_success()),
            Err(_) => Ok(false),
        }
    }

    /// Check if the model is available
    pub async fn model_available(&self) -> Result<bool> {
        #[derive(Deserialize)]
        struct TagsResponse {
            models: Vec<ModelInfo>,
        }

        #[derive(Deserialize)]
        struct ModelInfo {
            name: String,
        }

        let response = self
            .client
            .get(format!("{}/api/tags", self.base_url))
            .send()
            .await?;

        if !response.status().is_success() {
            return Ok(false);
        }

        let tags: TagsResponse = response.json().await?;
        Ok(tags.models.iter().any(|m| m.name.starts_with(&self.model)))
    }
}

impl Default for LlmClient {
    fn default() -> Self {
        Self::new()
    }
}

/// Find the matching closing brace for a JSON object
fn find_matching_brace(s: &str) -> Option<usize> {
    let mut depth = 0;
    let mut in_string = false;
    let mut escape_next = false;

    for (i, c) in s.chars().enumerate() {
        if escape_next {
            escape_next = false;
            continue;
        }

        match c {
            '\\' if in_string => escape_next = true,
            '"' => in_string = !in_string,
            '{' if !in_string => depth += 1,
            '}' if !in_string => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    #[test]
    fn test_direction_parsing() {
        assert_eq!(Direction::from_str("LONG"), Some(Direction::Long));
        assert_eq!(Direction::from_str("long"), Some(Direction::Long));
        assert_eq!(Direction::from_str("BUY"), Some(Direction::Long));
        assert_eq!(Direction::from_str("SHORT"), Some(Direction::Short));
        assert_eq!(Direction::from_str("SELL"), Some(Direction::Short));
        assert_eq!(Direction::from_str("FLAT"), Some(Direction::Flat));
        assert_eq!(Direction::from_str("HOLD"), Some(Direction::Flat));
        assert_eq!(Direction::from_str("invalid"), None);
    }

    #[test]
    fn test_flat_decision() {
        let decision = TradingDecision::flat("No clear setup");
        assert_eq!(decision.direction, Direction::Flat);
        assert_eq!(decision.kelly_fraction, 0.0);
        assert!(decision.stop_loss.is_none());
    }

    #[test]
    fn test_extract_json_direct() {
        let client = LlmClient::new();
        let input = r#"{"direction": "LONG", "kelly_fraction": 0.5}"#;
        let result = client.extract_json(input);
        assert!(result.is_ok());
    }

    #[test]
    fn test_extract_json_with_noise() {
        let client = LlmClient::new();
        let input = r#"Here is the decision:
{"direction": "SHORT", "kelly_fraction": 0.25}
That's my analysis."#;
        let result = client.extract_json(input);
        assert!(result.is_ok());
        assert!(result.unwrap().contains("SHORT"));
    }

    #[test]
    fn test_extract_json_code_block() {
        let client = LlmClient::new();
        let input = r#"```json
{"direction": "FLAT", "kelly_fraction": 0.0}
```"#;
        let result = client.extract_json(input);
        assert!(result.is_ok());
        assert!(result.unwrap().contains("FLAT"));
    }

    #[test]
    fn test_parse_response() {
        let client = LlmClient::new();
        let state = MarketState {
            price: dec!(100.0),
            rsi: 45.0,
            atr: dec!(2.5),
            regime: Regime::Ranging,
            volume: 1000000,
            symbol: "AAPL".to_string(),
        };

        let response = r#"{
            "direction": "LONG",
            "kelly_fraction": 0.5,
            "stop_loss": 95.0,
            "confidence": 0.75,
            "reasoning": "RSI neutral, good entry"
        }"#;

        let decision = client.parse_response(response, &state);
        assert!(decision.is_ok());
        let d = decision.unwrap();
        assert_eq!(d.direction, Direction::Long);
        assert_eq!(d.kelly_fraction, 0.5);
        assert_eq!(d.stop_loss, Some(dec!(95)));
        assert_eq!(d.confidence, 0.75);
    }

    #[test]
    fn test_find_matching_brace() {
        assert_eq!(find_matching_brace(r#"{"a": 1}"#), Some(7));
        assert_eq!(find_matching_brace(r#"{"a": {"b": 2}}"#), Some(14));
        assert_eq!(find_matching_brace(r#"{"a": "}"}"#), Some(9));
        assert_eq!(find_matching_brace(r#"{"a": 1"#), None);
    }

    #[test]
    fn test_market_state_serialization() {
        let state = MarketState {
            price: dec!(150.25),
            rsi: 65.5,
            atr: dec!(3.2),
            regime: Regime::TrendingUp,
            volume: 5000000,
            symbol: "TSLA".to_string(),
        };

        let json = serde_json::to_string(&state);
        assert!(json.is_ok());
        let parsed: MarketState = serde_json::from_str(&json.unwrap()).unwrap();
        assert_eq!(parsed.symbol, "TSLA");
    }
}
