use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::thread;

use prakari::backup::ServerLock;
use prakari::db::{Clock, Db, DbError};
use tokio::sync::{oneshot, watch};

type Job = Box<dyn FnOnce(&mut Db) + Send>;
type ReportJob = Box<dyn FnOnce(&ReportSource) + Send>;

enum WriterJob {
    Office(Job),
    Report(Job),
}

enum ReportSource {
    File(Db),
    PrivateMemory(mpsc::Sender<WriterJob>),
}

#[derive(Debug)]
pub struct StoreStopped;

#[derive(Clone)]
pub struct Store {
    jobs: mpsc::Sender<WriterJob>,
    reports: mpsc::Sender<ReportJob>,
    stopped: watch::Receiver<()>,
}

impl Store {
    pub fn spawn(db: Db) -> Self {
        let reader = db
            .conn()
            .path()
            .filter(|path| !path.is_empty())
            .map(|path| {
                db.report_reader(Path::new(path))
                    .expect("open report reader")
            });
        Self::start(db, reader, ())
    }

    pub fn spawn_holding(db: Db, lock: ServerLock, path: &Path) -> Result<Self, DbError> {
        let reader = db.report_reader(path)?;
        Ok(Self::start(db, Some(reader), lock))
    }

    pub(crate) fn spawn_demo(
        db: Db,
        directory: tempfile::TempDir,
        path: &Path,
    ) -> Result<Self, DbError> {
        let reader = db.report_reader(path)?;
        Ok(Self::start(db, Some(reader), directory))
    }

    fn start(db: Db, reader: Option<Db>, lifetime: impl Send + Sync + 'static) -> Self {
        let (jobs, queue) = mpsc::channel();
        let (reports, report_queue) = mpsc::channel::<ReportJob>();
        let source = match reader {
            Some(db) => ReportSource::File(db),
            None => ReportSource::PrivateMemory(jobs.clone()),
        };
        let (signal_stop, stopped) = watch::channel(());
        let lifetime = Arc::new((lifetime, signal_stop));
        let report_lifetime = Arc::clone(&lifetime);
        thread::spawn(move || {
            let _hold = report_lifetime;
            let source = source;
            for job in report_queue {
                job(&source);
            }
        });
        thread::spawn(move || {
            let _hold = lifetime;
            run_writer(db, queue);
        });
        Store {
            jobs,
            reports,
            stopped,
        }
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
        self.submit(work, WriterJob::Office).await
    }

    pub async fn report_write<T, F>(&self, work: F) -> Result<T, StoreStopped>
    where
        T: Send + 'static,
        F: FnOnce(&Db) -> T + Send + 'static,
    {
        self.submit(work, WriterJob::Report).await
    }

    async fn submit<T, F>(&self, work: F, priority: fn(Job) -> WriterJob) -> Result<T, StoreStopped>
    where
        T: Send + 'static,
        F: FnOnce(&Db) -> T + Send + 'static,
    {
        let (reply, answer) = oneshot::channel();
        self.jobs
            .send(priority(Box::new(move |db| {
                let _ = reply.send(work(db));
            })))
            .map_err(|_| StoreStopped)?;
        answer.await.map_err(|_| StoreStopped)
    }

    pub async fn restore_from_file(
        &self,
        source: PathBuf,
    ) -> Result<Result<(), DbError>, StoreStopped> {
        let (reply, answer) = oneshot::channel();
        self.jobs
            .send(WriterJob::Office(Box::new(move |db| {
                let outcome = db.restore_from_file(&source);
                let _ = reply.send(outcome);
            })))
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
        self.reports
            .send(Box::new(move |source| {
                let result = match source {
                    ReportSource::File(db) => db.in_transaction(work),
                    ReportSource::PrivateMemory(writer) => {
                        let (send, recv) = mpsc::channel();
                        if writer
                            .send(WriterJob::Report(Box::new(move |db| {
                                let _ = send.send(db.memory_report_snapshot());
                            })))
                            .is_err()
                        {
                            return;
                        }
                        let Ok(snapshot) = recv.recv() else {
                            return;
                        };
                        snapshot
                            .map_err(E::from)
                            .and_then(|db| db.in_transaction(work))
                    }
                };
                let _ = reply.send(result);
            }))
            .map_err(|_| StoreStopped)?;
        answer.await.map_err(|_| StoreStopped)
    }

    pub async fn set_clock(&self, clock: Clock) -> Result<(), StoreStopped> {
        self.call(move |db| db.replace_clock(clock)).await?;
        let (reply, answer) = oneshot::channel();
        self.reports
            .send(Box::new(move |source| {
                if let ReportSource::File(db) = source {
                    db.replace_clock(clock);
                }
                let _ = reply.send(());
            }))
            .map_err(|_| StoreStopped)?;
        answer.await.map_err(|_| StoreStopped)
    }
}

fn run_writer(mut db: Db, queue: mpsc::Receiver<WriterJob>) {
    let mut reports: VecDeque<Job> = VecDeque::new();
    loop {
        let job = if reports.is_empty() {
            queue.recv().ok()
        } else {
            queue.try_recv().ok()
        };
        match job {
            Some(WriterJob::Office(job)) => job(&mut db),
            Some(WriterJob::Report(job)) => reports.push_back(job),
            None => match reports.pop_front() {
                Some(job) => job(&mut db),
                None => break,
            },
        }
    }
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
        let store = Store::start(db, Some(reader), (lock, SignalOnDrop(released)));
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
}
