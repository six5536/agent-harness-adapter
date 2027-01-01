//! Reads an output of a hook's command, and tells what the command itself wrote
//! from what a process that it left running writes later.
//!
//! Such a process can keep the pipe open for as long as it runs, so the end of
//! the pipe doesn't show that the command's own output is complete. Therefore
//! this process also keeps the pipe's write end open, and writes a mark to it
//! after the command has ended. A pipe keeps the order of what is written to it, so
//! everything that the command wrote comes before the mark. A wait for a short
//! time instead could lose a denial on a busy machine.

use std::{
    io::{self, PipeWriter, Write},
    process::Stdio,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError, Weak,
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};

/// The mark. No text contains it, because UTF-8 has no byte `0xFF`. It is short
/// enough that the system writes it in one piece.
const MARK: &[u8] = b"\xFFagent-harness-adapter: the command has ended\xFF";

/// How long [`Output::mark`] tries to write the mark to a full pipe.
const MARK_LIMIT: Duration = Duration::from_secs(1);

/// The output that a thread reads from a pipe.
pub(crate) struct Output {
    bytes: Arc<Mutex<Vec<u8>>>,
    /// Gets the number of bytes before the mark. Its sender is dropped at the
    /// end of the pipe.
    marked: Receiver<usize>,
    /// This process's write end, until it writes the mark.
    end: Option<PipeWriter>,
    /// Whether this process could write the mark.
    has_mark: bool,
}

impl Output {
    /// An output, and the write end of its pipe for a command. The pipe ends
    /// only after the caller has dropped that write end too.
    pub fn new() -> io::Result<(Self, Stdio)> {
        let (mut pipe, end) = io::pipe()?;
        let (marks, marked) = mpsc::channel();
        let bytes = Arc::default();
        let mut sink = Sink {
            bytes: Arc::downgrade(&bytes),
            marks,
        };
        let theirs = end.try_clone()?;
        thread::spawn(move || {
            let _ = io::copy(&mut pipe, &mut sink);
        });
        let output = Self {
            bytes,
            marked,
            end: Some(end),
            has_mark: false,
        };
        Ok((output, theirs.into()))
    }

    /// Write the mark. Call it as soon as the command has ended.
    pub fn mark(&mut self) {
        let Some(mut end) = self.end.take() else {
            return;
        };
        let limit = Instant::now() + MARK_LIMIT;
        // A process with the same pipe, such as Node, can make writes to it fail
        // while it is full, for this process too. The thread soon makes room.
        while let Err(e) = end.write_all(MARK) {
            if e.kind() != io::ErrorKind::WouldBlock || Instant::now() >= limit {
                return;
            }
            thread::sleep(Duration::from_millis(1));
        }
        self.has_mark = true;
    }

    /// What was written before the mark, or, without a mark, what was read so
    /// far. Call it after [`Output::mark`].
    pub fn own(&self) -> String {
        // No limit, because the thread reads until it has found the mark.
        let own = self.has_mark.then(|| self.marked.recv().ok()).flatten();
        let own = own.unwrap_or(usize::MAX);
        let bytes = lock(&self.bytes);
        text(&bytes[..own.min(bytes.len())])
    }

    /// Everything written until each process has closed the pipe, or until
    /// `limit`, if there is one. Call it after [`Output::own`].
    pub fn until(self, limit: Option<Instant>) -> String {
        wait(&self.marked, limit);
        text(&lock(&self.bytes))
    }
}

/// Wait for a message or for the end of the sender, or until `limit`, if there
/// is one.
pub(crate) fn wait<T>(receiver: &Receiver<T>, limit: Option<Instant>) {
    match limit {
        Some(at) => drop(receiver.recv_timeout(at.saturating_duration_since(Instant::now()))),
        None => drop(receiver.recv()),
    }
}

/// Collects the bytes of an [`Output`] without the mark. It fails after the
/// output is dropped, so that the thread doesn't go on to collect what a process
/// left running writes.
struct Sink {
    bytes: Weak<Mutex<Vec<u8>>>,
    marks: Sender<usize>,
}

impl Write for Sink {
    fn write(&mut self, read: &[u8]) -> io::Result<usize> {
        let bytes = self.bytes.upgrade().ok_or(io::ErrorKind::BrokenPipe)?;
        let mut bytes = lock(&bytes);
        // One read can end inside the mark.
        let from = bytes.len().saturating_sub(MARK.len() - 1);
        bytes.extend_from_slice(read);
        let found = bytes[from..].windows(MARK.len()).position(|w| w == MARK);
        if let Some(at) = found.map(|at| from + at) {
            bytes.drain(at..at + MARK.len());
            let _ = self.marks.send(at);
        }
        Ok(read.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn lock(bytes: &Mutex<Vec<u8>>) -> MutexGuard<'_, Vec<u8>> {
    bytes.lock().unwrap_or_else(PoisonError::into_inner)
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mark_split_over_two_reads_is_found_and_left_out() {
        for split in 0..=MARK.len() {
            let (marks, marked) = mpsc::channel();
            let bytes = Arc::default();
            let mut sink = Sink {
                bytes: Arc::downgrade(&bytes),
                marks,
            };
            sink.write_all(b"own").unwrap();
            sink.write_all(&MARK[..split]).unwrap();
            sink.write_all(&MARK[split..]).unwrap();
            sink.write_all(b"late").unwrap();
            assert_eq!(marked.try_recv(), Ok(3), "{split}");
            assert_eq!(text(&lock(&bytes)), "ownlate", "{split}");
        }
    }

    #[test]
    fn a_long_own_output_is_complete_while_the_pipe_stays_open() {
        let (mut output, theirs) = Output::new().unwrap();
        // More than fits in the pipe of any system.
        let long = "x".repeat(1 << 20);
        let mut end = output.end.as_ref().unwrap().try_clone().unwrap();
        end.write_all(long.as_bytes()).unwrap();
        output.mark();
        assert_eq!(output.own(), long);
        end.write_all(b"late").unwrap();
        drop((end, theirs));
        let all = output.until(None);
        assert_eq!(all, long + "late");
    }
}
