//! Work off the UI thread. A job returns what to do with its result, and
//! the owner of the state does it on its own thread.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

pub type Then<S> = Box<dyn FnOnce(&mut S) + Send>;

pub struct Jobs<S> {
    tx: Sender<Then<S>>,
    rx: Receiver<Then<S>>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

/// Sends results from any thread.
pub struct Post<S> {
    tx: Sender<Then<S>>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl<S> Clone for Post<S> {
    fn clone(&self) -> Self {
        Self {
            tx: self.tx.clone(),
            wake: self.wake.clone(),
        }
    }
}

impl<S> Post<S> {
    /// `false` once the app is gone.
    pub fn send(&self, then: impl FnOnce(&mut S) + Send + 'static) -> bool {
        let ok = self.tx.send(Box::new(then)).is_ok();
        (self.wake)();
        ok
    }
}

impl<S: 'static> Jobs<S> {
    /// `wake` makes the UI look at the results.
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        let (tx, rx) = channel();
        Self {
            tx,
            rx,
            wake: Arc::new(wake),
        }
    }

    pub fn post(&self) -> Post<S> {
        Post {
            tx: self.tx.clone(),
            wake: self.wake.clone(),
        }
    }

    /// Runs `work` on a thread, then `then` with its result.
    pub fn run<R: Send + 'static>(
        &self,
        work: impl FnOnce() -> R + Send + 'static,
        then: impl FnOnce(&mut S, R) + Send + 'static,
    ) {
        let post = self.post();
        std::thread::spawn(move || {
            let r = work();
            post.send(move |s| then(s, r));
        });
    }

    pub fn ready(&self) -> Vec<Then<S>> {
        self.rx.try_iter().collect()
    }
}
