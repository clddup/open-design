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
    pub max_output: usize,
    pub max_turns: usize,
}

impl Default for ModelOptions {
    fn default() -> Self {
        Self {
            effort: Effort::Default,
            window: 131072,
            max_output: 16000,
            max_turns: 16,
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
            (1024..=131072).contains(&self.max_output) && self.max_output < self.window,
            "上下文不足，请选择更大的模型窗口"
        );
        Ok(())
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

    pub(super) fn parameters(&self) -> Value {
        let limit = self.options.max_output;
        let mut params = match self.provider {
            Provider::OpenAi => json!({"max_completion_tokens":limit}),
            Provider::Responses => json!({"store":false,"max_output_tokens":limit}),
            Provider::Anthropic => json!({}),
        };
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
