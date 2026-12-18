use super::*;
use canvas::Point;
use graphics::Scene;
use std::sync::{Arc, mpsc};

type Pending = (Point, mpsc::Receiver<Result<Arc<Scene>>>);

#[derive(Default)]
pub(super) struct Movement {
    pending: Option<Pending>,
    shown: Option<(Point, Arc<Scene>)>,
    pub(super) released: Option<Point>,
}

impl Movement {
    pub(super) fn offset(&self) -> Point {
        self.shown.as_ref().map_or((0., 0.), |(p, _)| *p)
    }

    pub(super) fn scene<'a>(&'a self, committed: &'a Scene) -> &'a Scene {
        self.shown.as_ref().map_or(committed, |(_, scene)| scene)
    }

    fn poll(&mut self) -> Result<()> {
        if let Some((delta, reply)) = &self.pending {
            match reply.try_recv() {
                Ok(result) => self.shown = Some((*delta, result?)),
                Err(mpsc::TryRecvError::Empty) => return Ok(()),
                Err(mpsc::TryRecvError::Disconnected) => anyhow::bail!("拖动预览已中断"),
            }
            self.pending = None;
        }
        Ok(())
    }
}

impl Workbench {
    pub(super) fn update_movement(&mut self, ui: &Ui<'_>) {
        let delta = self.canvas.delta();
        if delta == (0., 0.) || self.canvas.selected.is_empty() {
            self.cancel_movement(ui);
            return;
        }
        if let Err(err) = self.stage.movement.poll() {
            self.notice = err.to_string();
            self.canvas.cancel();
            self.cancel_movement(ui);
            return;
        }
        // Coalesce pointer updates. When the outstanding scene arrives, use the latest delta.
        if self.stage.movement.pending.is_none() && self.stage.movement.offset() != delta {
            let (reply, rx) = mpsc::channel();
            self.send(ui, Command::PreviewMove(self.selection(), delta, reply));
            self.stage.movement.pending = Some((delta, rx));
        }
    }

    pub(crate) fn cancel_movement(&mut self, ui: &Ui<'_>) {
        let movement = std::mem::take(&mut self.stage.movement);
        if movement.released.is_none() && (movement.pending.is_some() || movement.shown.is_some()) {
            self.send(ui, Command::CancelMove);
        }
    }
}
