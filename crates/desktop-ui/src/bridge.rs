use anyhow::{Context, Result};
use application::{Action, Command, Host, Snapshot, Target};
use std::sync::mpsc::{self, Receiver, Sender};

type Request = (Target, Command, cpui::Waker);

pub enum Response {
    Configured,
    IconifyConfigured,
    Exported(usize),
    Sent(String, String),
    TextSaved(Result<()>),
    State(Box<Snapshot>),
}

pub struct Bridge {
    tx: Sender<Request>,
    pub rx: Receiver<Result<Response>>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl Bridge {
    #[cfg(test)]
    pub(super) fn recording() -> (Self, Receiver<Request>) {
        let (tx, requests) = mpsc::channel();
        let (_, rx) = mpsc::channel();
        (
            Self {
                tx,
                rx,
                worker: None,
            },
            requests,
        )
    }

    pub fn start(host: Host) -> Result<(Self, Snapshot)> {
        let initial = host.snapshot()?;
        let (tx, commands) = mpsc::channel::<Request>();
        let (events, rx) = mpsc::channel();
        let worker = std::thread::Builder::new()
            .name("design-host".into())
            .spawn(move || serve(host, commands, events))?;
        Ok((
            Self {
                tx,
                rx,
                worker: Some(worker),
            },
            initial,
        ))
    }

    pub fn send(&self, ui: &cpui::Ui<'_>, target: Target, cmd: Command) -> Result<()> {
        self.tx
            .send((target, cmd, ui.waker()))
            .ok()
            .context("设计宿主已退出")
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        let (closed, _) = mpsc::channel();
        drop(std::mem::replace(&mut self.tx, closed));
        if let Some(worker) = self.worker.take()
            && worker.join().is_err()
        {
            eprintln!("design host failed during shutdown");
        }
    }
}

fn serve(mut host: Host, commands: Receiver<Request>, events: Sender<Result<Response>>) {
    use mpsc::RecvTimeoutError;
    let mut wake = None;
    let mut view = None;
    loop {
        let next = receive(&commands, host.running(), &mut view);
        let mut changed = false;
        match next {
            Ok((target, cmd, waker)) => {
                let preview = matches!(cmd, Command::PreviewMove(..));
                let Some(update) = dispatch(&mut host, target, cmd, &events) else {
                    break;
                };
                changed = update;
                if preview && !changed {
                    waker.wake();
                }
                wake = Some(waker);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        // Even a continuous stream of pan events must leave time for agent updates.
        match host.poll() {
            Ok(updated) => changed |= updated,
            Err(e) => {
                changed = true;
                if events.send(Err(e)).is_err() {
                    break;
                }
            }
        }
        if changed {
            if events
                .send(host.snapshot().map(Box::new).map(Response::State))
                .is_err()
            {
                break;
            }
            if let Some(w) = &wake {
                w.wake();
            }
        }
    }
}

// Keep only the final view in a burst. Flush before switching, editing, or shutting down.
fn receive(
    commands: &Receiver<Request>,
    running: bool,
    pending: &mut Option<Request>,
) -> Result<Request, mpsc::RecvTimeoutError> {
    use mpsc::RecvTimeoutError;
    if let Some((_, cmd, _)) = pending
        && !matches!(cmd, Command::View(..))
    {
        return pending.take().ok_or(RecvTimeoutError::Disconnected);
    }
    let next = if running || pending.is_some() {
        commands.recv_timeout(std::time::Duration::from_millis(35))
    } else {
        commands.recv().map_err(|_| RecvTimeoutError::Disconnected)
    };
    let request = match next {
        Ok(request) => request,
        Err(e) => return pending.take().ok_or(e),
    };
    let replace = match (&pending, &request.1) {
        (Some((_, Command::View(last, _), _)), Command::View(id, _)) => last == id,
        (None, Command::View(..)) => true,
        (None, _) => return Ok(request),
        _ => false,
    };
    pending
        .replace(request)
        .filter(|_| !replace)
        .ok_or(RecvTimeoutError::Timeout)
}

fn dispatch(
    host: &mut Host,
    target: Target,
    cmd: Command,
    events: &Sender<Result<Response>>,
) -> Option<bool> {
    let changed = !matches!(
        cmd,
        Command::View(..) | Command::PreviewMove(..) | Command::CancelMove
    );
    let ack = match &cmd {
        Command::Change(_, Action::Text(_) | Action::AddText(_)) => {
            events
                .send(Ok(Response::TextSaved(host.dispatch(target, cmd))))
                .ok()?;
            return Some(true);
        }
        Command::Configure(_) => Some(Response::Configured),
        Command::ConfigureIconify(_) => Some(Response::IconifyConfigured),
        Command::ExportFromDialog(_, format) => Some(Response::Exported(match format {
            application::Format::BoardsPng(ids) | application::Format::BoardsSvg(ids) => ids.len(),
            _ => 1,
        })),
        Command::Send(r) | Command::Redirect(_, r) => {
            Some(Response::Sent(r.conversation.clone(), r.text.clone()))
        }
        _ => None,
    };
    if let Err(e) = host.dispatch(target, cmd) {
        events.send(Err(e)).ok()?;
        return Some(true);
    }
    if let Some(sent) = ack {
        events.send(Ok(sent)).ok()?;
    }
    Some(changed)
}
