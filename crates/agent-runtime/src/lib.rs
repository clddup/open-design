//! One independent worker per user request. Network, credentials, and persistence stay in the host.
use anyhow::{Result, ensure};
use design_api::{Answer, Domain, Input, RunStart, Tool, ToolReceipt, WIRE_LIMIT, Worker};
use rig_agent::run::{
    AgentRun, AgentRunStep, ModelTurn, ModelTurnOutcome, PendingToolCall, PromptError, TurnPolicy,
};
use rig_core::message::{AssistantContent, AssistantMessage, ToolCall, ToolFunction, ToolName};
use rig_core::tool::{ToolExecutionError, ToolOutput, ToolResult};
use serde::de::DeserializeOwned;
use std::io::{BufRead, Read, Write};

fn knowledge(domain: Domain) -> &'static str {
    match domain {
        Domain::Web => include_str!("../../../skills/web.md"),
        Domain::Mobile => include_str!("../../../skills/mobile.md"),
        Domain::Logo => include_str!("../../../skills/logo.md"),
        Domain::Poster => include_str!("../../../skills/poster.md"),
    }
}

fn send(out: &mut impl Write, event: Worker) -> Result<()> {
    serde_json::to_writer(&mut *out, &event)?;
    out.write_all(b"\n")?;
    out.flush()?;
    Ok(())
}

fn receive<T: DeserializeOwned>(reader: &mut impl BufRead) -> Result<T> {
    let mut line = String::new();
    reader
        .by_ref()
        .take(WIRE_LIMIT as u64)
        .read_line(&mut line)?;
    ensure!(line.ends_with('\n'), "incomplete host response");
    Ok(serde_json::from_str(&line)?)
}

fn model_turn(turn: usize, answer: Answer) -> Result<ModelTurn> {
    let mut choice = Vec::new();
    if !answer.text.trim().is_empty() {
        choice.push(AssistantContent::text(answer.text));
    }
    if let Some(args) = answer.arguments {
        // Only the validated design call crosses the process boundary, not provider identifiers.
        let function = ToolFunction::new(ToolName::new("design")?, serde_json::from_str(&args)?);
        choice.push(AssistantContent::ToolCall(ToolCall::from_wire(
            format!("design-{turn}"),
            function,
        )));
    }
    ensure!(!choice.is_empty(), "empty response");
    let policy = TurnPolicy::new(["design".to_owned()].into(), None, None)?;
    Ok(ModelTurn::new(
        AssistantMessage::default(),
        choice,
        Default::default(),
        policy,
        serde_json::Value::Null,
    ))
}

fn execute(args: serde_json::Value, guidance: &mut &'static str) -> Worker {
    match serde_json::from_value::<Input>(args) {
        Ok(input) => {
            if let Tool::Guidance { domain } = &input.operation {
                *guidance = knowledge(*domain);
            }
            Worker::Execute {
                operation: input.operation,
            }
        }
        Err(error) => Worker::Retry {
            problem: error.to_string(),
        },
    }
}

pub fn run(mut reader: impl BufRead, mut writer: impl Write) -> Result<()> {
    let start: RunStart = receive(&mut reader)?;
    let mut run = AgentRun::new(start.prompt).max_turns(start.max_turns);
    let mut guidance = "";
    loop {
        match run.next_step() {
            Ok(AgentRunStep::CallModel { turn, .. }) => {
                let instructions = format!(
                    "{}\n{}",
                    include_str!("../../../skills/foundation.md"),
                    guidance
                );
                send(&mut writer, Worker::Generate { instructions })?;
                let outcome = run.model_response(model_turn(turn, receive(&mut reader)?)?)?;
                ensure!(
                    matches!(outcome, ModelTurnOutcome::Continue { .. }),
                    "invalid model turn"
                );
            }
            Ok(AgentRunStep::CallTools { mut calls }) => {
                ensure!(calls.len() == 1, "expected one operation");
                let Some(PendingToolCall::Execute(call)) = calls.pop() else {
                    anyhow::bail!("unexpected operation");
                };
                ensure!(call.name().as_str() == "design", "unknown operation");
                send(&mut writer, execute(call.arguments(), &mut guidance))?;
                let ToolReceipt { result } = receive(&mut reader)?;
                let answer = if result.get("failed").is_some() {
                    ToolResult::failed(
                        ToolExecutionError::refused("operation rejected")
                            .with_model_output(ToolOutput::json(result)),
                    )
                } else {
                    ToolResult::success(ToolOutput::json(result))
                };
                run.answer(call.answer(answer))?;
            }
            Ok(AgentRunStep::Done(_)) => return send(&mut writer, Worker::Finish),
            Err(PromptError::MaxTurns { .. }) => return send(&mut writer, Worker::BudgetReached),
            Err(_) => anyhow::bail!("agent step failed"),
        }
    }
}
