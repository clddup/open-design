use anyhow::{Context, Result};
use application::{Command, Host, Snapshot};
use std::sync::mpsc::{self, Receiver, Sender};

pub struct Bridge {
    tx: Sender<(Command, cpui::Waker)>,
    pub rx: Receiver<Result<Snapshot>>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl Bridge {
    pub fn start() -> Result<(Self, Snapshot)> {
        let mut host = Host::open(&storage::home()?)?;
        let initial = host.snapshot()?;
        let (tx, commands) = mpsc::channel::<(Command, cpui::Waker)>();
        let (events, rx) = mpsc::channel();
        let worker = std::thread::Builder::new()
            .name("design-host".into())
            .spawn(move || {
                let mut wake: Option<cpui::Waker> = None;
                loop {
                    let result = if host.running() {
                        match commands.recv_timeout(std::time::Duration::from_millis(30)) {
                            Ok((cmd, waker)) => {
                                wake = Some(waker);
                                host.handle(cmd)
                            }
                            Err(mpsc::RecvTimeoutError::Timeout) => match host.poll() {
                                Ok(false) => continue,
                                status => status.map(|_| ()),
                            },
                            Err(_) => break,
                        }
                    } else {
                        let Ok((cmd, waker)) = commands.recv() else {
                            break;
                        };
                        wake = Some(waker);
                        let silent = matches!(cmd, Command::View(..));
                        let result = host.handle(cmd);
                        if silent && result.is_ok() {
                            continue;
                        }
                        result
                    };
                    if events.send(result.and_then(|_| host.snapshot())).is_err() {
                        break;
                    }
                    if let Some(w) = &wake {
                        w.wake();
                    }
                }
            })?;
        Ok((
            Self {
                tx,
                rx,
                worker: Some(worker),
            },
            initial,
        ))
    }

    pub fn send(&self, ui: &cpui::Ui<'_>, cmd: Command) -> Result<()> {
        self.tx
            .send((cmd, ui.waker()))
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
