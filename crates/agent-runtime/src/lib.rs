//! One independent worker per user request. Network, credentials, and persistence stay in the host.
use anyhow::{Context, Result, ensure};
use design_api::{Answer, Domain, Input, Tool, WIRE_LIMIT, Worker};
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

pub fn run(mut reader: impl BufRead, mut writer: impl Write) -> Result<()> {
    let mut guidance = "";
    let mut previous_error = None;
    for _ in 0..16 {
        let instructions = format!(
            "{}\n{}",
            include_str!("../../../skills/foundation.md"),
            guidance
        );
        send(&mut writer, Worker::Generate { instructions })?;
        let mut line = String::new();
        reader
            .by_ref()
            .take(WIRE_LIMIT as u64)
            .read_line(&mut line)?;
        ensure!(line.ends_with('\n'), "incomplete host response");
        let answer: Answer = serde_json::from_str(&line)?;
        let Some(raw) = answer.arguments else {
            ensure!(!answer.text.trim().is_empty(), "empty response");
            return send(&mut writer, Worker::Finish);
        };
        let request = serde_json::from_str::<Input>(&raw);
        match request {
            Err(e) => {
                let problem = e.to_string();
                ensure!(
                    previous_error.as_ref() != Some(&problem),
                    "repeated invalid operation"
                );
                previous_error = Some(problem.clone());
                send(&mut writer, Worker::Retry { problem })?;
            }
            Ok(input) => {
                previous_error = None;
                if let Tool::Guidance { domain } = &input.operation {
                    guidance = knowledge(*domain);
                }
                send(
                    &mut writer,
                    Worker::Execute {
                        operation: input.operation,
                    },
                )?;
            }
        }
    }
    Err(anyhow::anyhow!("设计任务达到本次调用上限")).context("worker stopped")
}
