//! The semantic data and its reverse index, which is built in the background.

#[cfg(any(test, feature = "native"))]
use crate::data::Db;
use crate::semantic::{Progress, Semantic, Thresholds};
use anyhow::Result;
use std::sync::{Arc, OnceLock};
#[cfg(feature = "native")]
use std::thread::JoinHandle;

pub(super) struct SemanticIndex {
    /// `None` when the semantic data couldn't be loaded; `error` says why.
    pub(super) sem: Option<Arc<Semantic>>,
    pub(super) error: Option<String>,
    /// Needed to find a mod's buildings. Empty until the worker has built it.
    thresholds: Arc<OnceLock<Thresholds>>,
    progress: Arc<Progress>,
    /// What `progress` counts up to.
    work: usize,
    #[cfg(feature = "native")]
    worker: Option<JoinHandle<()>>,
}

impl SemanticIndex {
    pub(super) fn new(sem: Result<Semantic>) -> SemanticIndex {
        let (sem, error) = match sem {
            Ok(s) => (Some(Arc::new(s)), None),
            Err(e) => (None, Some(format!("{e:#}"))),
        };
        SemanticIndex {
            work: sem.as_ref().map_or(0, |s| s.threshold_work()),
            sem,
            error,
            thresholds: Arc::new(OnceLock::new()),
            progress: Arc::new(Progress::default()),
            #[cfg(feature = "native")]
            worker: None,
        }
    }

    /// Takes thresholds worked out beforehand, where there is no thread to build them on.
    #[cfg(not(feature = "native"))]
    pub(super) fn set(&self, thresholds: Thresholds) {
        self.thresholds.get_or_init(|| thresholds);
    }

    /// Starts building the thresholds on a background thread.
    #[cfg(feature = "native")]
    pub(super) fn start(&mut self, db: Arc<Db>) {
        let Some(sem) = self.sem.clone() else { return };
        let (slot, progress) = (Arc::clone(&self.thresholds), Arc::clone(&self.progress));
        self.worker = Some(std::thread::spawn(move || {
            // A failure to cache them is not shown: there is no good place for it
            // on screen, and all it costs is the same wait on the next run.
            if let Some(thresholds) = sem.thresholds(&db, &progress) {
                slot.get_or_init(|| thresholds);
            }
        }));
    }

    /// Builds the thresholds before returning: from scratch, or through the
    /// cache as `start` does.
    #[cfg(test)]
    pub(super) fn build_now(&self, db: &Db, cached: bool) {
        let Some(sem) = &self.sem else { return };
        let built = if cached {
            sem.thresholds(db, &self.progress)
        } else {
            sem.compute_thresholds(db, &self.progress)
        };
        if let Some(thresholds) = built {
            self.thresholds.get_or_init(|| thresholds);
        }
    }

    pub(super) fn thresholds(&self) -> Option<&Thresholds> {
        self.thresholds.get()
    }

    /// Percent built so far; `None` once it is ready, or if there is nothing to build.
    pub(super) fn building(&self) -> Option<usize> {
        (self.thresholds.get().is_none() && self.work > 0).then(|| self.progress.done() * 100 / self.work)
    }
}

#[cfg(feature = "native")]
impl Drop for SemanticIndex {
    /// Stops the worker rather than leave it running after the browser has gone.
    fn drop(&mut self) {
        self.progress.cancel();
        if let Some(worker) = self.worker.take() {
            // If it panicked there is nothing left to clean up.
            worker.join().ok();
        }
    }
}
