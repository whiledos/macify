//! A connected pipe with a thread that reads and a thread that writes. Sending never blocks: a process that stops
//! reading is dropped instead of stalling the sender.

use std::{
    io,
    sync::{
        Arc, Mutex, PoisonError,
        mpsc::{self, SyncSender, TrySendError},
    },
    thread,
};

use crate::{
    frame,
    message::{self, Incoming, Message},
    pipe::Pipe,
};

/// Messages waiting to be written before the other side is given up on.
const QUEUE: usize = 256;

#[derive(Clone)]
pub struct Connection {
    shared: Arc<Shared>,
}

struct Shared {
    pipe: Arc<Pipe>,
    /// `None` once the connection is closing.
    queue: Mutex<Option<SyncSender<Vec<u8>>>>,
}

impl Shared {
    fn queue(&self) -> std::sync::MutexGuard<'_, Option<SyncSender<Vec<u8>>>> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Connection {
    /// `incoming` is called for every message on the reading thread; `closed` once, when no more will come.
    pub fn start(
        pipe: Pipe,
        name: &str,
        mut incoming: impl FnMut(Incoming) + Send + 'static,
        closed: impl FnOnce() + Send + 'static,
    ) -> io::Result<Connection> {
        let pipe = Arc::new(pipe);
        let (queue, outgoing) = mpsc::sync_channel::<Vec<u8>>(QUEUE);
        let shared = Arc::new(Shared { pipe: pipe.clone(), queue: Mutex::new(Some(queue)) });
        thread::Builder::new().name(format!("{name}-write")).spawn({
            let pipe = pipe.clone();
            move || {
                for payload in outgoing {
                    if frame::write(&mut &*pipe, &payload).is_err() {
                        break;
                    }
                }
                // nothing more to send, or the pipe broke: the reader ends too
                pipe.shutdown();
            }
        })?;
        let reading = shared.clone();
        let started = thread::Builder::new().name(format!("{name}-read")).spawn(move || {
            while let Ok(Some(bytes)) = frame::read(&mut &*pipe) {
                match message::decode(&bytes) {
                    Incoming::Garbage => {
                        macify_core::log::warn("ipc: the other process sent something that is no message");
                        break;
                    }
                    other => incoming(other),
                }
            }
            // ends the writer, which may be waiting for something to send
            reading.queue().take();
            pipe.shutdown();
            closed();
        });
        if let Err(error) = started {
            shared.queue().take();
            return Err(error);
        }
        Ok(Connection { shared })
    }

    /// Queue a message. `false` when the connection is closed (or has just been, because the other side does not
    /// read).
    pub fn send(&self, message: &Message) -> bool {
        let mut queue = self.shared.queue();
        let Some(sender) = queue.as_ref() else { return false };
        match sender.try_send(message.encode()) {
            Ok(()) => true,
            Err(TrySendError::Full(_)) => {
                macify_core::log::warn("ipc: the other process does not read; closing the connection");
                queue.take();
                self.shared.pipe.shutdown();
                false
            }
            Err(TrySendError::Disconnected(_)) => false,
        }
    }

    /// Write what is queued, then end the connection.
    pub fn close(&self) {
        self.shared.queue().take();
    }

    /// End the connection now.
    pub fn abort(&self) {
        self.close();
        self.shared.pipe.shutdown();
    }
}
