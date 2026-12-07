//! Token counting and cost estimation per session (plan §4.8.B).
//!
//! Counts come from the provider when it reports them; cost is estimated from a
//! small per-model price table. Prices change, so an unknown model yields
//! `None` (cost "unavailable") rather than a wrong number — the same honesty
//! rule the monitor follows for missing metrics.

use crate::provider::ProviderKind;

/// Prompt and completion token counts from one response.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TokenUsage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
}

impl TokenUsage {
    pub fn new(prompt_tokens: u64, completion_tokens: u64) -> TokenUsage {
        TokenUsage {
            prompt_tokens,
            completion_tokens,
        }
    }

    pub fn total(&self) -> u64 {
        self.prompt_tokens + self.completion_tokens
    }
}

/// Running token and cost totals for one agent/chat session.
#[derive(Debug, Clone, Default)]
pub struct SessionUsage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    /// Estimated cost in USD when prices are known for the model, else `None`.
    pub cost_usd: Option<f64>,
}

impl SessionUsage {
    pub fn new() -> SessionUsage {
        SessionUsage::default()
    }

    /// Fold in a usage report, adding its estimated cost when `prices` are known.
    pub fn add(&mut self, usage: TokenUsage, prices: Option<ModelPrices>) {
        self.prompt_tokens += usage.prompt_tokens;
        self.completion_tokens += usage.completion_tokens;
        if let Some(p) = prices {
            let delta = p.cost_of(usage);
            self.cost_usd = Some(self.cost_usd.unwrap_or(0.0) + delta);
        }
    }

    pub fn total_tokens(&self) -> u64 {
        self.prompt_tokens + self.completion_tokens
    }

    /// A one-line summary for the panel. Cost is shown only when known.
    pub fn summary(&self) -> String {
        match self.cost_usd {
            Some(c) => format!(
                "{} tokens (prompt {}, completion {}) ~ ${:.4}",
                self.total_tokens(),
                self.prompt_tokens,
                self.completion_tokens,
                c
            ),
            None => format!(
                "{} tokens (prompt {}, completion {}) ~ cost unavailable",
                self.total_tokens(),
                self.prompt_tokens,
                self.completion_tokens
            ),
        }
    }
}

/// Per-model prices in USD per 1,000 tokens (input, output).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModelPrices {
    pub input_per_1k: f64,
    pub output_per_1k: f64,
}

impl ModelPrices {
    pub fn cost_of(&self, usage: TokenUsage) -> f64 {
        (usage.prompt_tokens as f64 / 1000.0) * self.input_per_1k
            + (usage.completion_tokens as f64 / 1000.0) * self.output_per_1k
    }
}

/// Look up published prices for a model, or `None` if unknown (cost is then
/// reported as unavailable). The table is a convenience, not a source of truth —
/// callers may override it from config.
pub fn model_prices(kind: ProviderKind, model: &str) -> Option<ModelPrices> {
    let m = model.to_ascii_lowercase();
    match kind {
        ProviderKind::OpenAi => {
            if m.contains("gpt-4o-mini") {
                Some(ModelPrices {
                    input_per_1k: 0.00015,
                    output_per_1k: 0.0006,
                })
            } else if m.contains("gpt-4o") {
                Some(ModelPrices {
                    input_per_1k: 0.005,
                    output_per_1k: 0.015,
                })
            } else {
                None
            }
        }
        ProviderKind::Anthropic => {
            if m.contains("haiku") {
                Some(ModelPrices {
                    input_per_1k: 0.0008,
                    output_per_1k: 0.004,
                })
            } else if m.contains("sonnet") {
                Some(ModelPrices {
                    input_per_1k: 0.003,
                    output_per_1k: 0.015,
                })
            } else {
                None
            }
        }
        ProviderKind::Gemini => {
            if m.contains("flash") {
                Some(ModelPrices {
                    input_per_1k: 0.000075,
                    output_per_1k: 0.0003,
                })
            } else {
                None
            }
        }
        // Local and compatible servers are usually free / unknown.
        ProviderKind::Local | ProviderKind::OpenAiCompatible => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn total_is_prompt_plus_completion() {
        assert_eq!(TokenUsage::new(10, 5).total(), 15);
    }

    #[test]
    fn cost_math_is_per_thousand() {
        let p = ModelPrices {
            input_per_1k: 0.005,
            output_per_1k: 0.015,
        };
        // 2000 in * 0.005 + 1000 out * 0.015 = 0.01 + 0.015 = 0.025
        let cost = p.cost_of(TokenUsage::new(2000, 1000));
        assert!((cost - 0.025).abs() < 1e-9, "cost was {cost}");
    }

    #[test]
    fn session_accumulates_tokens_and_cost() {
        let mut s = SessionUsage::new();
        let prices = model_prices(ProviderKind::OpenAi, "gpt-4o");
        s.add(TokenUsage::new(1000, 500), prices);
        s.add(TokenUsage::new(1000, 500), prices);
        assert_eq!(s.total_tokens(), 3000);
        // 2x (1000*0.005/1000 + 500*0.015/1000) = 2x(0.005+0.0075)=0.025
        assert!((s.cost_usd.unwrap() - 0.025).abs() < 1e-9);
    }

    #[test]
    fn unknown_model_reports_cost_unavailable() {
        let mut s = SessionUsage::new();
        s.add(
            TokenUsage::new(100, 50),
            model_prices(ProviderKind::Local, "llama3"),
        );
        assert_eq!(s.cost_usd, None);
        assert!(s.summary().contains("cost unavailable"));
    }
}
