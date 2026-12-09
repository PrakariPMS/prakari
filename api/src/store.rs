use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Instant;

use prakari::backup::ServerLock;
use prakari::db::{Clock, Db, DbError};
use tokio::sync::{broadcast, oneshot, watch};

use crate::metrics::{self, RouteMetricsSnapshot, StoreLane, StoreMetrics};

const CHANGE_CHANNEL_CAPACITY: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommitSignal {
    pub version: u64,
    pub cursor: i64,
}

type Reply = Box<dyn FnOnce() + Send>;
type Job = Box<dyn FnOnce(&mut Db) -> Reply + Send>;
type ReportJob = Box<dyn FnOnce(&ReportSource) -> Reply + Send>;

struct TimedJob {
    enqueued_at: Instant,
    route: Arc<str>,
    lane: StoreLane,
    work: Job,
}

struct TimedReportJob {
    enqueued_at: Instant,
    route: Arc<str>,
    work: ReportJob,
}

enum WriterJob {
    Office(TimedJob),
    Report(TimedJob),
}

enum ReportSource {
    File(Box<Db>),
    PrivateMemory(mpsc::Sender<WriterJob>),
}

#[derive(Debug)]
pub struct StoreStopped;

#[derive(Clone)]
pub struct Store {
    jobs: mpsc::Sender<WriterJob>,
    reports: mpsc::Sender<TimedReportJob>,
    auth: Option<mpsc::Sender<TimedJob>>,
    stopped: watch::Receiver<()>,
    changes: broadcast::Sender<CommitSignal>,
    latest_commit: watch::Receiver<CommitSignal>,
    metrics: StoreMetrics,
}

fn open_file_readers(db: &Db, path: &Path) -> Result<(Db, Db), DbError> {
    db.tune_for_server()?;
    let reader = db.report_reader(path)?;
    reader.tune_for_server()?;
    let auth = db.auth_reader(path)?;
    Ok((reader, auth))
}

impl Store {
    pub fn spawn(db: Db) -> Self {
        let file_path = db
            .conn()
            .path()
            .filter(|path| !path.is_empty())
            .map(PathBuf::from);
        let (reader, auth) = match file_path {
            Some(path) => {
                let (reader, auth) = open_file_readers(&db, &path).expect("open store readers");
                (Some(reader), Some(auth))
            }
            None => (None, None),
        };
        Self::start(db, reader, auth, ())
    }

    pub fn spawn_holding(db: Db, lock: ServerLock, path: &Path) -> Result<Self, DbError> {
        let (reader, auth) = open_file_readers(&db, path)?;
        Ok(Self::start(db, Some(reader), Some(auth), lock))
    }

    pub(crate) fn spawn_demo(
        db: Db,
        directory: tempfile::TempDir,
        path: &Path,
    ) -> Result<Self, DbError> {
        let (reader, auth) = open_file_readers(&db, path)?;
        Ok(Self::start(db, Some(reader), Some(auth), directory))
    }

    fn start(
        db: Db,
        reader: Option<Db>,
        auth: Option<Db>,
        lifetime: impl Send + Sync + 'static,
    ) -> Self {
        let initial_cursor = db.latest_domain_event_cursor().unwrap_or(0);
        let initial_signal = CommitSignal {
            version: 0,
            cursor: initial_cursor,
        };
        let (changes, _) = broadcast::channel(CHANGE_CHANNEL_CAPACITY);
        let (commit_tx, latest_commit) = watch::channel(initial_signal);
        let (jobs, queue) = mpsc::channel();
        let (reports, report_queue) = mpsc::channel::<TimedReportJob>();
        let metrics = StoreMetrics::default();
        let source = match reader {
            Some(db) => ReportSource::File(Box::new(db)),
            None => ReportSource::PrivateMemory(jobs.clone()),
        };
        let (signal_stop, stopped) = watch::channel(());
        let lifetime = Arc::new((lifetime, signal_stop));
        let auth_sender = auth.map(|mut auth_db| {
            let (tx, rx) = mpsc::channel::<TimedJob>();
            let auth_lifetime = Arc::clone(&lifetime);
            let auth_metrics = metrics.clone();
            thread::spawn(move || {
                let _hold = auth_lifetime;
                for timed in rx {
                    let started = Instant::now();
                    let queue_wait = started.saturating_duration_since(timed.enqueued_at);
                    let send_reply = (timed.work)(&mut auth_db);
                    let run_time = started.elapsed();
                    auth_metrics.record(timed.lane, timed.route, queue_wait, run_time);
                    send_reply();
                }
            });
            tx
        });
        let report_lifetime = Arc::clone(&lifetime);
        let report_metrics = metrics.clone();
        thread::spawn(move || {
            let _hold = report_lifetime;
            let source = source;
            for timed in report_queue {
                let started = Instant::now();
                let queue_wait = started.saturating_duration_since(timed.enqueued_at);
                let send_reply = (timed.work)(&source);
                let run_time = started.elapsed();
                report_metrics.record(StoreLane::Report, timed.route, queue_wait, run_time);
                send_reply();
            }
        });
        let writer_changes = changes.clone();
        let writer_metrics = metrics.clone();
        thread::spawn(move || {
            let _hold = lifetime;
            run_writer(db, queue, writer_changes, commit_tx, writer_metrics);
        });
        Store {
            jobs,
            reports,
            auth: auth_sender,
            stopped,
            changes,
            latest_commit,
            metrics,
        }
    }

    pub fn metrics_snapshot(&self) -> Vec<RouteMetricsSnapshot> {
        self.metrics.snapshot()
    }

    pub fn reset_metrics(&self) {
        self.metrics.reset();
    }

    pub fn commit_signal(&self) -> CommitSignal {
        *self.latest_commit.borrow()
    }

    pub fn subscribe_changes(&self) -> broadcast::Receiver<CommitSignal> {
        self.changes.subscribe()
    }

    pub fn workers_stopped(&self) -> impl Future<Output = ()> + use<> {
        let mut stopped = self.stopped.clone();
        async move {
            let _ = stopped.changed().await;
        }
    }

    pub async fn call<T, F>(&self, work: F) -> Result<T, StoreStopped>
    where
        T: Send + 'static,
        F: FnOnce(&Db) -> T + Send + 'static,
    {
        self.submit(work, WriterJob::Office, StoreLane::Writer)
            .await
    }

    pub async fn report_write<T, F>(&self, work: F) -> Result<T, StoreStopped>
    where
        T: Send + 'static,
        F: FnOnce(&Db) -> T + Send + 'static,
    {
        self.submit(work, WriterJob::Report, StoreLane::ReportWrite)
            .await
    }

    pub async fn read_auth<T, F>(&self, low_priority: bool, work: F) -> Result<T, StoreStopped>
    where
        T: Send + 'static,
        F: FnOnce(&Db) -> T + Send + 'static,
    {
        if let Some(auth) = &self.auth {
            let (reply, answer) = oneshot::channel();
            auth.send(TimedJob {
                enqueued_at: Instant::now(),
                route: metrics::current_route(),
                lane: StoreLane::Auth,
                work: Box::new(move |db| {
                    let outcome = work(db);
                    Box::new(move || {
                        let _ = reply.send(outcome);
                    })
                }),
            })
            .map_err(|_| StoreStopped)?;
            return answer.await.map_err(|_| StoreStopped);
        }
        let priority = if low_priority {
            WriterJob::Report
        } else {
            WriterJob::Office
        };
        self.submit(work, priority, StoreLane::Auth).await
    }

    async fn submit<T, F>(
        &self,
        work: F,
        priority: fn(TimedJob) -> WriterJob,
        lane: StoreLane,
    ) -> Result<T, StoreStopped>
    where
        T: Send + 'static,
        F: FnOnce(&Db) -> T + Send + 'static,
    {
        let (reply, answer) = oneshot::channel();
        self.jobs
            .send(priority(TimedJob {
                enqueued_at: Instant::now(),
                route: metrics::current_route(),
                lane,
                work: Box::new(move |db| {
                    let outcome = work(db);
                    Box::new(move || {
                        let _ = reply.send(outcome);
                    })
                }),
            }))
            .map_err(|_| StoreStopped)?;
        answer.await.map_err(|_| StoreStopped)
    }

    pub async fn restore_from_file(
        &self,
        source: PathBuf,
    ) -> Result<Result<(), DbError>, StoreStopped> {
        let (reply, answer) = oneshot::channel();
        self.jobs
            .send(WriterJob::Office(TimedJob {
                enqueued_at: Instant::now(),
                route: metrics::current_route(),
                lane: StoreLane::Writer,
                work: Box::new(move |db| {
                    let outcome = db.restore_from_file(&source);
                    Box::new(move || {
                        let _ = reply.send(outcome);
                    })
                }),
            }))
            .map_err(|_| StoreStopped)?;
        answer.await.map_err(|_| StoreStopped)
    }

    pub async fn report<T, E, F>(&self, work: F) -> Result<Result<T, E>, StoreStopped>
    where
        T: Send + 'static,
        E: From<DbError> + Send + 'static,
        F: FnOnce(&Db) -> Result<T, E> + Send + 'static,
    {
        let (reply, answer) = oneshot::channel();
        let route = metrics::current_route();
        let snapshot_route = Arc::clone(&route);
        self.reports
            .send(TimedReportJob {
                enqueued_at: Instant::now(),
                route,
                work: Box::new(move |source| {
                    let result = match source {
                        ReportSource::File(db) => db.in_transaction(work),
                        ReportSource::PrivateMemory(writer) => {
                            let (send, recv) = mpsc::channel();
                            if writer
                                .send(WriterJob::Report(TimedJob {
                                    enqueued_at: Instant::now(),
                                    route: snapshot_route,
                                    lane: StoreLane::ReportSnapshot,
                                    work: Box::new(move |db| {
                                        let snapshot = db.memory_report_snapshot();
                                        Box::new(move || {
                                            let _ = send.send(snapshot);
                                        })
                                    }),
                                }))
                                .is_err()
                            {
                                return Box::new(|| {});
                            }
                            let Ok(snapshot) = recv.recv() else {
                                return Box::new(|| {});
                            };
                            snapshot
                                .map_err(E::from)
                                .and_then(|db| db.in_transaction(work))
                        }
                    };
                    Box::new(move || {
                        let _ = reply.send(result);
                    })
                }),
            })
            .map_err(|_| StoreStopped)?;
        answer.await.map_err(|_| StoreStopped)
    }

    pub async fn set_clock(&self, clock: Clock) -> Result<(), StoreStopped> {
        self.call(move |db| db.replace_clock(clock)).await?;
        if let Some(auth) = &self.auth {
            let (reply, answer) = oneshot::channel();
            auth.send(TimedJob {
                enqueued_at: Instant::now(),
                route: metrics::current_route(),
                lane: StoreLane::Auth,
                work: Box::new(move |db| {
                    db.replace_clock(clock);
                    Box::new(move || {
                        let _ = reply.send(());
                    })
                }),
            })
            .map_err(|_| StoreStopped)?;
            answer.await.map_err(|_| StoreStopped)?;
        }
        let (reply, answer) = oneshot::channel();
        self.reports
            .send(TimedReportJob {
                enqueued_at: Instant::now(),
                route: metrics::current_route(),
                work: Box::new(move |source| {
                    if let ReportSource::File(db) = source {
                        db.replace_clock(clock);
                    }
                    Box::new(move || {
                        let _ = reply.send(());
                    })
                }),
            })
            .map_err(|_| StoreStopped)?;
        answer.await.map_err(|_| StoreStopped)
    }
}

fn run_writer(
    mut db: Db,
    queue: mpsc::Receiver<WriterJob>,
    changes: broadcast::Sender<CommitSignal>,
    commit_tx: watch::Sender<CommitSignal>,
    metrics: StoreMetrics,
) {
    let mut reports: VecDeque<TimedJob> = VecDeque::new();
    let mut version: u64 = 0;
    loop {
        let job = if reports.is_empty() {
            queue.recv().ok()
        } else {
            queue.try_recv().ok()
        };
        match job {
            Some(WriterJob::Office(job)) => {
                run_writer_job(&mut db, job, &mut version, &changes, &commit_tx, &metrics);
            }
            Some(WriterJob::Report(job)) => reports.push_back(job),
            None => match reports.pop_front() {
                Some(job) => {
                    run_writer_job(&mut db, job, &mut version, &changes, &commit_tx, &metrics);
                }
                None => break,
            },
        }
    }
}

fn run_writer_job(
    db: &mut Db,
    timed: TimedJob,
    version: &mut u64,
    changes: &broadcast::Sender<CommitSignal>,
    commit_tx: &watch::Sender<CommitSignal>,
    metrics: &StoreMetrics,
) {
    let started = Instant::now();
    let queue_wait = started.saturating_duration_since(timed.enqueued_at);
    let before = db.committed_commands();
    let before_cursor = db.latest_domain_event_cursor().unwrap_or(0);
    let send_reply = (timed.work)(db);
    if db.committed_commands() != before {
        let after_cursor = db.latest_domain_event_cursor().unwrap_or(0);
        if after_cursor > before_cursor {
            let _ = prakari::workflows::runner::dispatch_domain_event_range(
                db,
                before_cursor,
                after_cursor,
            );
        }
        *version += 1;
        let cursor = db.latest_domain_event_cursor().unwrap_or(0);
        let signal = CommitSignal {
            version: *version,
            cursor,
        };
        let _ = commit_tx.send(signal);
        let _ = changes.send(signal);
    }
    let run_time = started.elapsed();
    metrics.record(timed.lane, timed.route, queue_wait, run_time);
    send_reply();
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::pin::{Pin, pin};
    use std::task::{Context, Waker};
    use std::time::Duration;

    use super::*;
    use prakari::db::Clock;

    const DEADLINE: Duration = Duration::from_secs(5);

    fn enqueue(future: Pin<&mut impl Future>) {
        assert!(
            future
                .poll(&mut Context::from_waker(Waker::noop()))
                .is_pending()
        );
    }

    #[tokio::test]
    async fn office_jobs_pass_queued_report_writes_and_both_priorities_keep_their_order() {
        let store = Store::spawn(Db::create_prakari_in_memory(Clock::System).unwrap());
        let (release, wait) = mpsc::channel();
        let mut held = pin!(store.call(move |_| wait.recv_timeout(DEADLINE).unwrap()));
        enqueue(held.as_mut());

        let (events, order) = mpsc::channel();
        let record = |name| {
            let events = events.clone();
            move |_: &Db| events.send(name).unwrap()
        };
        let mut report1 = pin!(store.report_write(record("report 1")));
        let mut office1 = pin!(store.call(record("office 1")));
        let mut report2 = pin!(store.report_write(record("report 2")));
        let mut office2 = pin!(store.call(record("office 2")));
        enqueue(report1.as_mut());
        enqueue(office1.as_mut());
        enqueue(report2.as_mut());
        enqueue(office2.as_mut());
        release.send(()).unwrap();

        held.await.unwrap();
        report1.await.unwrap();
        office1.await.unwrap();
        report2.await.unwrap();
        office2.await.unwrap();
        assert_eq!(
            order.try_iter().collect::<Vec<_>>(),
            ["office 1", "office 2", "report 1", "report 2"]
        );
    }

    #[tokio::test]
    async fn file_and_private_memory_reports_refuse_writes_and_preserve_the_office_clock() {
        let clock = Clock::Fixed("2026-11-08T15:30:00-07:00".parse().unwrap());
        let directory = tempfile::tempdir().unwrap();
        for db in [
            Db::create_prakari_in_memory(clock).unwrap(),
            Db::create_prakari_file(directory.path().join("office.sqlite"), clock).unwrap(),
        ] {
            let store = Store::spawn(db);
            let checked = store
                .report(move |db| {
                    assert_eq!(db.now_utc(), clock.now().naive_utc());
                    assert!(!db.conn().is_autocommit());
                    db.conn()
                        .execute_batch("CREATE TABLE report_wrote (id INTEGER)")
                })
                .await
                .unwrap();
            assert!(matches!(checked, Err(DbError::SqliteFailure(_, _))));
            store
                .call(|db| {
                    db.conn()
                        .execute_batch("CREATE TABLE report_wrote (id INTEGER)")
                })
                .await
                .unwrap()
                .unwrap();
            let count = store
                .report(|db| {
                    db.conn()
                        .query_row("SELECT COUNT(*) FROM report_wrote", [], |row| {
                            row.get::<_, i64>(0)
                        })
                })
                .await
                .unwrap()
                .unwrap();
            assert_eq!(count, 0);
        }
    }

    #[test]
    fn the_file_lock_outlives_a_held_report_after_all_store_handles_drop() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("office.sqlite");
        let db = Db::create_prakari_file(&path, Clock::System).unwrap();
        let reader = db.report_reader(&path).unwrap();
        let lock = ServerLock::acquire(&path).unwrap();
        let (released, done) = mpsc::channel();
        struct SignalOnDrop(mpsc::Sender<()>);
        impl Drop for SignalOnDrop {
            fn drop(&mut self) {
                let _ = self.0.send(());
            }
        }
        let store = Store::start(db, Some(reader), None, (lock, SignalOnDrop(released)));
        let (started, running) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        {
            let mut report = pin!(store.report(move |_| {
                started.send(()).unwrap();
                wait.recv_timeout(DEADLINE).unwrap();
                Ok::<_, DbError>(())
            }));
            enqueue(report.as_mut());
        }
        running.recv_timeout(DEADLINE).unwrap();
        drop(store);
        assert!(ServerLock::acquire(&path).is_err());
        release.send(()).unwrap();
        done.recv_timeout(DEADLINE).unwrap();
        ServerLock::acquire(&path).unwrap();
    }

    #[tokio::test]
    async fn outermost_commit_broadcasts_version_and_cursor_while_reads_replays_and_rollbacks_do_not()
     {
        use prakari::web_staging::{NewWebSubmission, WebSubmissionKind, stage_web_submission};
        use tokio::sync::broadcast::error::TryRecvError;

        let db =
            Db::create_prakari_in_memory(Clock::Fixed("2026-11-04T02:00:00Z".parse().unwrap()))
                .unwrap();
        db.conn()
            .execute_batch(
                "INSERT INTO practice (id, name, timezone) VALUES ('P1', 'Test Dental', 'America/Denver');
                 INSERT INTO building (id, street, city, region, postal_code, timezone)
                   VALUES ('B1', '1 Main St', 'Denver', 'CO', '80202', 'America/Denver');
                 INSERT INTO office (id, practice_id, building_id, name) VALUES ('O1', 'P1', 'B1', 'Denver');",
            )
            .unwrap();

        let store = Store::spawn(db);
        assert_eq!(
            store.commit_signal(),
            CommitSignal {
                version: 0,
                cursor: 0
            }
        );
        let mut rx = store.subscribe_changes();

        store
            .call(|db| {
                db.conn()
                    .query_row("SELECT COUNT(*) FROM office", [], |row| {
                        row.get::<_, i64>(0)
                    })
                    .unwrap()
            })
            .await
            .unwrap();
        assert!(matches!(rx.try_recv(), Err(TryRecvError::Empty)));

        let refused = store
            .call(|db| {
                stage_web_submission(
                    db,
                    &NewWebSubmission {
                        office_id: "NO-SUCH-OFFICE",
                        source: "web-form",
                        external_id: "ext-refused",
                        kind: WebSubmissionKind::IntakeForm,
                        raw_json: "{\"name\":\"Jane\"}",
                    },
                )
            })
            .await
            .unwrap();
        assert!(refused.is_err());
        assert!(matches!(rx.try_recv(), Err(TryRecvError::Empty)));

        let rolled_back: Result<(), &'static str> = store
            .call(|db| {
                let res: Result<(), DbError> = db.in_transaction(|db| {
                    stage_web_submission(
                        db,
                        &NewWebSubmission {
                            office_id: "O1",
                            source: "web-form",
                            external_id: "ext-rollback",
                            kind: WebSubmissionKind::IntakeForm,
                            raw_json: "{\"name\":\"Jane\"}",
                        },
                    )
                    .unwrap();
                    Err(DbError::InvalidQuery)
                });
                res.map_err(|_| "rolled_back")
            })
            .await
            .unwrap();
        assert!(rolled_back.is_err());
        assert!(matches!(rx.try_recv(), Err(TryRecvError::Empty)));
        assert_eq!(
            store.commit_signal(),
            CommitSignal {
                version: 0,
                cursor: 0
            }
        );

        let staged = store
            .call(|db| {
                stage_web_submission(
                    db,
                    &NewWebSubmission {
                        office_id: "O1",
                        source: "web-form",
                        external_id: "ext-commit-1",
                        kind: WebSubmissionKind::IntakeForm,
                        raw_json: "{\"name\":\"Jane\"}",
                    },
                )
            })
            .await
            .unwrap()
            .unwrap();
        assert!(!staged.deduplicated);
        let sig = tokio::time::timeout(DEADLINE, rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(sig.version, 1);
        assert!(sig.cursor > 0);
        assert_eq!(store.commit_signal(), sig);

        let replayed = store
            .call(|db| {
                stage_web_submission(
                    db,
                    &NewWebSubmission {
                        office_id: "O1",
                        source: "web-form",
                        external_id: "ext-commit-1",
                        kind: WebSubmissionKind::IntakeForm,
                        raw_json: "{\"name\":\"Jane\"}",
                    },
                )
            })
            .await
            .unwrap()
            .unwrap();
        assert!(replayed.deduplicated);
        assert!(matches!(rx.try_recv(), Err(TryRecvError::Empty)));
        assert_eq!(store.commit_signal(), sig);
    }

    #[tokio::test]
    async fn file_backed_auth_reads_do_not_wait_on_blocked_writer_or_report() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("office.sqlite");
        let db = Db::create_prakari_file(&path, Clock::System).unwrap();
        let store = Store::spawn(db);

        let (writer_started, writer_running) = mpsc::channel();
        let (release_writer, writer_wait) = mpsc::channel();
        let mut held_writer = pin!(store.call(move |_| {
            writer_started.send(()).unwrap();
            writer_wait.recv_timeout(DEADLINE).unwrap();
        }));
        enqueue(held_writer.as_mut());
        writer_running.recv_timeout(DEADLINE).unwrap();

        let (report_started, report_running) = mpsc::channel();
        let (release_report, report_wait) = mpsc::channel();
        let mut held_report = pin!(store.report(move |_| {
            report_started.send(()).unwrap();
            report_wait.recv_timeout(DEADLINE).unwrap();
            Ok::<_, DbError>(())
        }));
        enqueue(held_report.as_mut());
        report_running.recv_timeout(DEADLINE).unwrap();

        let auth_count = store
            .read_auth(true, |db| {
                db.conn()
                    .query_row("SELECT COUNT(*) FROM user", [], |row| row.get::<_, i64>(0))
                    .unwrap()
            })
            .await
            .unwrap();
        assert!(auth_count >= 0);

        release_writer.send(()).unwrap();
        release_report.send(()).unwrap();
        held_writer.await.unwrap();
        held_report.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn metrics_track_route_attribution_queue_wait_and_reset() {
        let store = Store::spawn(Db::create_prakari_in_memory(Clock::System).unwrap());
        store.reset_metrics();

        let (started, running) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let mut blocker = pin!(metrics::scope_route(
            Arc::from("POST /api/blocker"),
            store.call(move |_| {
                started.send(()).unwrap();
                wait.recv_timeout(DEADLINE).unwrap();
            }),
        ));
        enqueue(blocker.as_mut());
        running.recv_timeout(DEADLINE).unwrap();

        let mut queued = pin!(metrics::scope_route(
            Arc::from("GET /api/day-book"),
            store.call(|_| 42_u64),
        ));
        enqueue(queued.as_mut());
        std::thread::sleep(Duration::from_millis(5));
        release.send(()).unwrap();

        blocker.await.unwrap();
        assert_eq!(queued.await.unwrap(), 42);
        store.call(|_| ()).await.unwrap();

        let snap = store.metrics_snapshot();
        let day_book = snap
            .iter()
            .find(|row| row.route == "GET /api/day-book")
            .expect("GET /api/day-book recorded");
        assert_eq!(day_book.count, 1);
        assert!(day_book.queue_wait.max_us >= 1_000);

        let untracked = snap
            .iter()
            .find(|row| row.route == metrics::UNTRACKED_ROUTE)
            .expect("<untracked> recorded");
        assert_eq!(untracked.count, 1);

        store.reset_metrics();
        assert!(store.metrics_snapshot().is_empty());
    }
}
