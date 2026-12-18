use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Effort {
    #[default]
    Default,
    Low,
    Medium,
    High,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelOptions {
    pub effort: Effort,
    pub window: usize,
    pub max_output: Option<usize>,
    pub max_turns: usize,
}

impl Default for ModelOptions {
    fn default() -> Self {
        Self {
            effort: Effort::Default,
            window: 131072,
            max_output: None,
            max_turns: 32,
        }
    }
}

impl ModelOptions {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            (1..=64).contains(&self.max_turns),
            "调用上限应在 1–64 次之间"
        );
        ensure!(
            (1024..=16_777_216).contains(&self.window),
            "上下文窗口超出范围"
        );
        ensure!(
            self.max_output
                .is_none_or(|n| (1..=131072).contains(&n) && n < self.window),
            "上下文不足，请选择更大的模型窗口"
        );
        Ok(())
    }

    pub(super) fn for_model(mut self, model: &Model) -> Self {
        if let Some(limit) = model.max_output {
            let automatic = (self.window / 4).min(131072);
            self.max_output = Some(self.max_output.unwrap_or(automatic).min(limit));
        }
        self
    }

    // Reserve space for compaction even when the provider chooses the output budget.
    pub(super) fn output_reserve(&self) -> usize {
        self.max_output
            .unwrap_or_else(|| (self.window / 4).min(16_000))
    }
}

impl Gateway {
    pub fn options(&self) -> ModelOptions {
        self.options
    }

    pub fn with_options(mut self, options: ModelOptions) -> Result<Self> {
        options.validate()?;
        self.options = options;
        Ok(self)
    }

    pub(super) fn parameters(&self, limit: Option<usize>) -> Value {
        let mut params = match self.provider {
            Provider::Responses => json!({"store":false}),
            _ => json!({}),
        };
        if let Some(limit) = limit {
            match self.provider {
                Provider::OpenAi => params["max_completion_tokens"] = json!(limit),
                Provider::Responses => params["max_output_tokens"] = json!(limit),
                Provider::Anthropic => {}
            }
        }
        let effort = match self.options.effort {
            Effort::Default => return params,
            Effort::Low => "low",
            Effort::Medium => "medium",
            Effort::High => "high",
        };
        match self.provider {
            Provider::OpenAi => params["reasoning_effort"] = json!(effort),
            Provider::Responses => params["reasoning"] = json!({"effort":effort,"summary":"auto"}),
            Provider::Anthropic => {
                params["thinking"] = json!({"type":"adaptive"});
                params["output_config"] = json!({"effort":effort});
            }
        }
        params
    }
}
