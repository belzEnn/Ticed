// Bounded tracing output for profiling runs. The UI only enqueues records.

use std::{
    io::{self, Write},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc::{SyncSender, sync_channel},
    },
    thread::{self, JoinHandle},
};

use tracing_subscriber::fmt::MakeWriter;

const MAX_RECORD_BYTES: usize = 4096;
const QUEUE_CAPACITY: usize = 256;

/// Tracing writer factory with a bounded queue.
#[derive(Clone)]
pub(crate) struct Sink {
    records: SyncSender<Option<Vec<u8>>>,
    dropped: Arc<AtomicUsize>,
}

/// Stops the worker after buffered trace records are written.
pub(crate) struct Drain {
    sink: Sink,
    worker: Option<JoinHandle<()>>,
}

impl Sink {
    pub(crate) fn start() -> io::Result<(Self, Drain)> {
        let (records, queue) = sync_channel::<Option<Vec<u8>>>(QUEUE_CAPACITY);
        let dropped = Arc::new(AtomicUsize::new(0));
        let sink = Self {
            records,
            dropped: Arc::clone(&dropped),
        };
        let worker = thread::Builder::new()
            .name("performance-log".into())
            .spawn(move || {
                let mut stdout = io::stdout().lock();
                while let Ok(Some(record)) = queue.recv() {
                    if stdout.write_all(&record).is_err() {
                        return;
                    }
                    let lost = dropped.swap(0, Ordering::Relaxed);
                    if lost != 0
                        && writeln!(
                            stdout,
                            "tg_desktop_rs::perf: event=\"perf_log_dropped\" count={lost}"
                        )
                        .is_err()
                    {
                        return;
                    }
                }
            })?;
        let drain = Drain {
            sink: sink.clone(),
            worker: Some(worker),
        };
        Ok((sink, drain))
    }
}

impl Drop for Drain {
    fn drop(&mut self) {
        let _ = self.sink.records.send(None);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl<'a> MakeWriter<'a> for Sink {
    type Writer = Record<'a>;

    fn make_writer(&'a self) -> Self::Writer {
        Record {
            sink: self,
            bytes: Vec::new(),
            oversized: false,
        }
    }
}

/// Buffers one formatted tracing record before enqueueing it.
pub(crate) struct Record<'a> {
    sink: &'a Sink,
    bytes: Vec<u8>,
    oversized: bool,
}

impl Write for Record<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.oversized || self.bytes.len() + bytes.len() > MAX_RECORD_BYTES {
            self.oversized = true;
        } else {
            self.bytes.extend_from_slice(bytes);
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for Record<'_> {
    fn drop(&mut self) {
        if self.oversized
            || (!self.bytes.is_empty()
                && self
                    .sink
                    .records
                    .try_send(Some(std::mem::take(&mut self.bytes)))
                    .is_err())
        {
            self.sink.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
}
