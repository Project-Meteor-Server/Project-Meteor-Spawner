// A load running off the main thread, of the server data or of a zone: which step it is on, how
// far through that step it is, and whether the person has moved on, so it should stop and free
// what it read.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Data,
    Zones,
    Collision,
    Layout,
    Sky,
    Parts,
    Programs,
    Navmesh,
}

impl Step {
    const CATALOG: [Step; 2] = [Step::Data, Step::Zones];
    const ZONE: [Step; 6] = [
        Step::Collision,
        Step::Layout,
        Step::Sky,
        Step::Parts,
        Step::Programs,
        Step::Navmesh,
    ];

    // The steps of the load this step is part of.
    pub fn steps(self) -> &'static [Step] {
        if Step::CATALOG.contains(&self) {
            &Step::CATALOG
        } else {
            &Step::ZONE
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Step::Data => "Server data",
            Step::Zones => "Zones and layouts",
            Step::Collision => "Collision and regions",
            Step::Layout => "Zone layout",
            Step::Sky => "Weather and sky",
            Step::Parts => "Map parts",
            Step::Programs => "Material programs",
            Step::Navmesh => "Navmesh",
        }
    }

    pub fn index(self) -> usize {
        self.steps().iter().position(|&s| s == self).unwrap_or(0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Status {
    pub step: Step,
    pub done: usize,
    // Zero while the step can't say how much there is.
    pub total: usize,
}

impl Status {
    // How far the whole load is, 0 to 1, counting every step as the same length.
    pub fn fraction(&self) -> f32 {
        let within = if self.total == 0 {
            0.0
        } else {
            self.done.min(self.total) as f32 / self.total as f32
        };
        (self.step.index() as f32 + within) / self.step.steps().len() as f32
    }
}

#[derive(Clone)]
pub struct Job {
    cancelled: Arc<AtomicBool>,
    report: Arc<dyn Fn(Status) + Send + Sync>,
}

impl Job {
    pub fn new(report: impl Fn(Status) + Send + Sync + 'static) -> Job {
        Job {
            cancelled: Arc::new(AtomicBool::new(false)),
            report: Arc::new(report),
        }
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    pub fn step(&self, step: Step) {
        self.count(step, 0, 0);
    }

    pub fn count(&self, step: Step, done: usize, total: usize) {
        if !self.cancelled() {
            (self.report)(Status { step, done, total });
        }
    }

    // The same job, but silent until `open` is set. For work that runs beside the step the
    // loading card is showing. Cancelling either one cancels both.
    pub fn held(&self, open: Arc<AtomicBool>) -> Job {
        let report = Arc::clone(&self.report);
        Job {
            cancelled: Arc::clone(&self.cancelled),
            report: Arc::new(move |status| {
                if open.load(Ordering::Relaxed) {
                    report(status);
                }
            }),
        }
    }

    // Does `work` to every item, on all cores, and gives the results back in the items' order,
    // counting them off as `step`. An item not reached before the job was cancelled is `None`.
    pub fn each<T: Sync, R: Send>(
        &self,
        step: Step,
        items: &[T],
        work: impl Fn(&T) -> R + Sync,
    ) -> Vec<Option<R>> {
        let next = AtomicUsize::new(0);
        let made: Mutex<(Vec<Option<R>>, usize)> =
            Mutex::new((items.iter().map(|_| None).collect(), 0));
        let cores = std::thread::available_parallelism().map_or(1, usize::from);
        std::thread::scope(|scope| {
            for _ in 0..cores.min(items.len()) {
                scope.spawn(|| loop {
                    let at = next.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = items.get(at).filter(|_| !self.cancelled()) else {
                        break;
                    };
                    let result = work(item);
                    let mut made = made.lock().unwrap_or_else(PoisonError::into_inner);
                    made.0[at] = Some(result);
                    made.1 += 1;
                    // Counted under the lock, so the counts arrive in order.
                    self.count(step, made.1, items.len());
                });
            }
        });
        made.into_inner().unwrap_or_else(PoisonError::into_inner).0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn progress_runs_through_the_steps_in_order() {
        let at = |step, done, total| Status { step, done, total }.fraction();
        assert!(at(Step::Collision, 0, 0).abs() < 1e-6);
        assert!((at(Step::Parts, 50, 100) - 3.5 / 6.0).abs() < 1e-6);
        assert!((at(Step::Navmesh, 9, 9) - 1.0).abs() < 1e-6);
        assert!(
            (at(Step::Parts, 500, 100) - 4.0 / 6.0).abs() < 1e-6,
            "a count past its total stops at the end of its step"
        );
        assert!(
            (at(Step::Zones, 0, 0) - 0.5).abs() < 1e-6,
            "a load counts only its own steps"
        );
    }

    #[test]
    fn a_cancelled_job_reports_nothing_more() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let job = Job::new({
            let seen = Arc::clone(&seen);
            move |s| seen.lock().unwrap().push(s.step)
        });
        job.step(Step::Collision);
        job.clone().cancel();
        job.step(Step::Layout);
        assert!(job.cancelled());
        assert_eq!(*seen.lock().unwrap(), vec![Step::Collision]);
    }

    #[test]
    fn work_on_all_cores_comes_back_in_order_and_is_counted() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let job = Job::new({
            let seen = Arc::clone(&seen);
            move |s: Status| seen.lock().unwrap().push((s.step, s.done, s.total))
        });
        let items: Vec<usize> = (0..100).collect();
        let doubled = job.each(Step::Programs, &items, |n| n * 2);
        let want: Vec<Option<usize>> = items.iter().map(|n| Some(n * 2)).collect();
        assert_eq!(doubled, want);
        let want: Vec<_> = (1..=100).map(|n| (Step::Programs, n, 100)).collect();
        assert_eq!(*seen.lock().unwrap(), want);
        assert_eq!(
            job.each(Step::Programs, &[], |n: &usize| *n),
            [] as [Option<usize>; 0]
        );
    }

    #[test]
    fn work_stops_once_the_job_is_cancelled() {
        let job = Job::new(|_| {});
        let items: Vec<usize> = (0..1000).collect();
        // The first item cancels the job; the others wait for that, so none is done before it.
        let got = job.each(Step::Programs, &items, |&n| {
            if n == 0 {
                job.cancel();
            }
            while !job.cancelled() {
                std::thread::yield_now();
            }
            n
        });
        assert_eq!(got.len(), items.len());
        assert_eq!(got[0], Some(0));
        assert!(got.iter().flatten().count() < items.len());
        assert!(got.iter().flatten().all(|&n| got[n] == Some(n)));
    }

    #[test]
    fn a_held_job_is_silent_until_it_is_let_go() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let job = Job::new({
            let seen = Arc::clone(&seen);
            move |s: Status| seen.lock().unwrap().push(s.done)
        });
        let open = Arc::new(AtomicBool::new(false));
        let held = job.held(Arc::clone(&open));
        held.count(Step::Navmesh, 1, 9);
        job.count(Step::Parts, 2, 9);
        open.store(true, Ordering::Relaxed);
        held.count(Step::Navmesh, 3, 9);
        assert_eq!(*seen.lock().unwrap(), vec![2, 3]);
        held.cancel();
        assert!(job.cancelled(), "the two share one stop switch");
    }
}
