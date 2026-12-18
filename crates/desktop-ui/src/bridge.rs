use anyhow::{Context, Result};
use application::{Command, Host, Snapshot, Target};
use std::sync::mpsc::{self, Receiver, Sender};

type Request = (Target, Command, cpui::Waker);

pub struct Bridge {
    tx: Sender<Request>,
    pub rx: Receiver<Result<Snapshot>>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl Bridge {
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

fn serve(mut host: Host, commands: Receiver<Request>, events: Sender<Result<Snapshot>>) {
    use mpsc::RecvTimeoutError;
    let mut wake = None;
    loop {
        let next = if host.running() {
            commands.recv_timeout(std::time::Duration::from_millis(30))
        } else {
            commands.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        let mut changed = false;
        match next {
            Ok((target, cmd, waker)) => {
                wake = Some(waker);
                changed = !matches!(cmd, Command::View(..));
                if let Err(e) = host.dispatch(target, cmd) {
                    changed = true;
                    if events.send(Err(e)).is_err() {
                        break;
                    }
                }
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
            if events.send(host.snapshot()).is_err() {
                break;
            }
            if let Some(w) = &wake {
                w.wake();
            }
        }
    }
}
