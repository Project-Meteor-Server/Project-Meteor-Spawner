// A load running off the main thread, of the server data or of a zone: which step it is on, how
// far through that step it is, and whether the person has moved on, so it should stop and free
// what it read.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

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
}
