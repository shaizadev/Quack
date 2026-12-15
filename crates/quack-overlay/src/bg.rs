//! Work that must not block the UI: run a closure on a thread, poll for its answer each frame.
use std::sync::mpsc::{self, Receiver, TryRecvError};

use eframe::egui;

pub struct Job<T>(Receiver<T>);

pub enum Poll<T> {
    Running,
    Done(T),
    /// The thread ended without answering (it panicked).
    Lost,
}

impl<T: Send + 'static> Job<T> {
    /// Run `f` on its own thread and repaint when it is done.
    pub fn spawn(ctx: &egui::Context, f: impl FnOnce() -> T + Send + 'static) -> Self {
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(f());
            ctx.request_repaint();
        });
        Job(rx)
    }
}

impl<T> Job<T> {
    pub fn poll(&mut self) -> Poll<T> {
        match self.0.try_recv() {
            Ok(v) => Poll::Done(v),
            Err(TryRecvError::Empty) => Poll::Running,
            Err(TryRecvError::Disconnected) => Poll::Lost,
        }
    }
}
