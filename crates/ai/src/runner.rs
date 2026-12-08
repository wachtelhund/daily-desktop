//! Background job queue: a fixed pool of worker threads runs AI jobs with a
//! concurrency limit; each job can be cancelled and reports progress
//! (including streamed partial text) on its own channel.
//!
//! The UI thread only calls [`AiRunner::submit`] (a channel send) and reads
//! [`JobEvent`]s; all subprocess work happens on `daily-ai-*` threads.

use crate::cli::{ClaudeCli, RunCtl};
use crate::error::{AiError, AiResult};
use crate::exec::CancelToken;
use crate::jobs::{Job, JobKind, JobOutput};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

pub type JobId = u64;

/// Default number of concurrent `claude` processes.
pub const DEFAULT_CONCURRENCY: usize = 2;

/// Progress of one job, in order: `Started`, any number of `Partial`, then
/// exactly one of `Done` / `Failed`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobEvent {
    Started,
    /// A streamed text delta (draft replies). Append to what you have.
    Partial(String),
    Done(JobOutput),
    Failed(AiError),
}

impl JobEvent {
    pub fn is_final(&self) -> bool {
        matches!(self, JobEvent::Done(_) | JobEvent::Failed(_))
    }
}

/// Optional global observer, e.g. to forward every job's events to the UI bus.
pub type EventSink = Arc<dyn Fn(JobId, JobKind, &JobEvent) + Send + Sync>;

struct Queued {
    id: JobId,
    job: Job,
    fresh: bool,
    cancel: CancelToken,
    tx: Sender<JobEvent>,
}

/// Handle to a submitted job.
pub struct JobHandle {
    id: JobId,
    kind: JobKind,
    cancel: CancelToken,
    rx: Receiver<JobEvent>,
}

impl JobHandle {
    pub fn id(&self) -> JobId {
        self.id
    }

    pub fn kind(&self) -> JobKind {
        self.kind
    }

    /// Cancel: a queued job never starts; a running one has its process killed.
    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    /// A cancel token that can be moved elsewhere (e.g. into UI state).
    pub fn cancel_token(&self) -> CancelToken {
        self.cancel.clone()
    }

    /// Events for this job (non-blocking use: `try_recv`).
    pub fn events(&self) -> &Receiver<JobEvent> {
        &self.rx
    }

    /// Block until the job finishes (worker threads / tests only).
    pub fn wait(self) -> AiResult<JobOutput> {
        for ev in self.rx.iter() {
            match ev {
                JobEvent::Done(o) => return Ok(o),
                JobEvent::Failed(e) => return Err(e),
                _ => {}
            }
        }
        Err(AiError::Cancelled)
    }
}

/// The AI job queue.
pub struct AiRunner {
    tx: Option<Sender<Box<Queued>>>,
    next_id: AtomicU64,
    workers: Vec<JoinHandle<()>>,
}

impl AiRunner {
    /// Start `concurrency` worker threads (at least 1) sharing one queue.
    pub fn new(cli: ClaudeCli, concurrency: usize, sink: Option<EventSink>) -> Self {
        let (tx, rx) = mpsc::channel::<Box<Queued>>();
        let rx = Arc::new(Mutex::new(rx));
        let cli = Arc::new(cli);
        let workers = (0..concurrency.max(1))
            .map(|n| {
                let rx = Arc::clone(&rx);
                let cli = Arc::clone(&cli);
                let sink = sink.clone();
                std::thread::Builder::new()
                    .name(format!("daily-ai-{n}"))
                    .spawn(move || worker(&cli, &rx, sink.as_ref()))
                    .expect("spawn ai worker")
            })
            .collect();
        Self {
            tx: Some(tx),
            next_id: AtomicU64::new(1),
            workers,
        }
    }

    /// Queue a job (cached answers are reused).
    pub fn submit(&self, job: Job) -> JobHandle {
        self.enqueue(job, false)
    }

    /// Queue a job that ignores cached answers ("generate again").
    pub fn submit_fresh(&self, job: Job) -> JobHandle {
        self.enqueue(job, true)
    }

    fn enqueue(&self, job: Job, fresh: bool) -> JobHandle {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let kind = job.kind();
        let cancel = CancelToken::new();
        let (tx, rx) = mpsc::channel();
        let q = Box::new(Queued {
            id,
            job,
            fresh,
            cancel: cancel.clone(),
            tx,
        });
        if let Some(Err(mpsc::SendError(q))) = self.tx.as_ref().map(|t| t.send(q)) {
            let _ = q.tx.send(JobEvent::Failed(AiError::Cancelled));
        }
        JobHandle {
            id,
            kind,
            cancel,
            rx,
        }
    }
}

impl Drop for AiRunner {
    /// Stop accepting jobs; workers finish what is queued and exit. Does not
    /// block: callers that want running jobs gone should cancel them first.
    fn drop(&mut self) {
        self.tx.take();
        self.workers.clear();
    }
}

fn worker(cli: &ClaudeCli, rx: &Mutex<Receiver<Box<Queued>>>, sink: Option<&EventSink>) {
    loop {
        let q = {
            let Ok(guard) = rx.lock() else { return };
            match guard.recv() {
                Ok(q) => q,
                Err(_) => return,
            }
        };
        let kind = q.job.kind();
        let emit = |ev: JobEvent| {
            if let Some(s) = sink {
                s(q.id, kind, &ev);
            }
            let _ = q.tx.send(ev);
        };
        if q.cancel.is_cancelled() {
            emit(JobEvent::Failed(AiError::Cancelled));
            continue;
        }
        emit(JobEvent::Started);
        let mut on_partial = |d: &str| emit(JobEvent::Partial(d.to_owned()));
        let mut ctl = RunCtl {
            cancel: q.cancel.clone(),
            fresh: q.fresh,
            on_partial: Some(&mut on_partial),
        };
        let result = cli.run(&q.job, &mut ctl);
        emit(match result {
            Ok(o) => JobEvent::Done(o),
            Err(e) => JobEvent::Failed(e),
        });
    }
}
