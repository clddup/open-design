//! One independent worker per user request. Network, credentials, and persistence stay in the host.
use anyhow::{Result, ensure};
use design_api::{Answer, RunStart, TOOLS, ToolReceipt, WIRE_LIMIT, Worker};
use rig_agent::run::{
    AgentRun, AgentRunStep, ModelTurn, ModelTurnOutcome, PendingToolCall, PromptError, TurnPolicy,
};
use rig_core::message::{AssistantContent, AssistantMessage, ToolCall, ToolFunction, ToolName};
use rig_core::tool::{ToolExecutionError, ToolOutput, ToolResult};
use serde::de::DeserializeOwned;
use std::io::{BufRead, Read, Write};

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
    for (index, call) in answer.calls.into_iter().enumerate() {
        let function = ToolFunction::new(ToolName::new(call.name)?, call.arguments.into());
        choice.push(AssistantContent::ToolCall(ToolCall::from_wire(
            format!("design-{turn}-{index}"),
            function,
        )));
    }
    ensure!(!choice.is_empty(), "empty response");
    let policy = TurnPolicy::new(TOOLS.iter().map(|s| s.name.clone()).collect(), None, None)?;
    Ok(ModelTurn::new(
        AssistantMessage::default(),
        choice,
        Default::default(),
        policy,
        serde_json::Value::Null,
    ))
}

fn execute(
    run: &mut AgentRun,
    calls: Vec<PendingToolCall>,
    reader: &mut impl BufRead,
    writer: &mut impl Write,
) -> Result<bool> {
    let mut pending = Vec::new();
    let mut batch = Vec::new();
    for item in calls {
        let PendingToolCall::Execute(call) = item else {
            anyhow::bail!("unexpected operation")
        };
        let args = call.arguments();
        batch.push(design_api::Call {
            name: call.name().as_str().into(),
            arguments: serde_json::from_value(args)?,
        });
        pending.push(call);
    }
    ensure!(design_api::valid_group(&batch), "invalid tool group");
    send(writer, Worker::Execute { calls: batch })?;
    let ToolReceipt { results } = receive(reader)?;
    ensure!(pending.len() == results.len(), "missing tool receipts");
    let passed = results.iter().any(|result| {
        result["ok"] == true
            && result["result"]["review_status"] == "pass"
            && result["result"]["review_explicit"] == true
    });
    for (index, (call, result)) in pending.into_iter().zip(results).enumerate() {
        ensure!(
            result["index"] == index && result["tool"] == call.name().as_str(),
            "mismatched receipt"
        );
        let answer = if result["ok"] == true {
            ToolResult::success(ToolOutput::json(result))
        } else {
            ToolResult::failed(
                ToolExecutionError::refused("operation rejected")
                    .with_model_output(ToolOutput::json(result)),
            )
        };
        run.answer(call.answer(answer))?;
    }
    Ok(passed)
}

pub fn run(mut reader: impl BufRead, mut writer: impl Write) -> Result<()> {
    let start: RunStart = receive(&mut reader)?;
    let mut run = AgentRun::new(start.prompt).max_turns(start.max_turns);

    loop {
        match run.next_step() {
            Ok(AgentRunStep::CallModel { turn, .. }) => {
                let instructions = include_str!("../../../skills/foundation.md").into();
                send(&mut writer, Worker::Generate { instructions })?;
                let outcome = run.model_response(model_turn(turn, receive(&mut reader)?)?)?;
                ensure!(
                    matches!(outcome, ModelTurnOutcome::Continue { .. }),
                    "invalid model turn"
                );
            }
            Ok(AgentRunStep::CallTools { calls }) => {
                if execute(&mut run, calls, &mut reader, &mut writer)? {
                    return send(&mut writer, Worker::Finish);
                }
            }
            Ok(AgentRunStep::Done(_)) => return send(&mut writer, Worker::Finish),
            Err(PromptError::MaxTurns { .. }) => return send(&mut writer, Worker::BudgetReached),
            Err(_) => anyhow::bail!("agent step failed"),
        }
    }
}
