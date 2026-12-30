//! Lets long work be stopped on the way, and tells how far it has got.
//!
//! The work itself only says where it is, with `check`. If it has to stop, that
//! doesn't come back: it unwinds up to whoever began it, and nothing that was
//! made so far is kept.

use manifold_rust::cancel::CancelToken;
use manifold_rust::manifold::Manifold;
use manifold_rust::types::{BooleanConfig, OpType, WindingRule};
use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

/// Something that is being worked on.
#[derive(Default)]
pub struct Job {
    token: CancelToken,
    /// In thousandths.
    done: AtomicU32,
}

impl Job {
    /// Asks it to stop, which it does as soon as it can.
    pub fn stop(&self) {
        self.token.cancel();
    }

    pub fn stopped(&self) -> bool {
        self.token.is_cancelled()
    }

    /// How much is done, up to 1. It never goes back.
    pub fn done(&self) -> f32 {
        self.done.load(Ordering::Relaxed) as f32 / 1000.0
    }
}

/// What a thread works on, and which stretch of that.
#[derive(Clone)]
pub struct Place {
    job: Arc<Job>,
    from: f32,
    to: f32,
}

impl Place {
    pub fn job(&self) -> Arc<Job> {
        self.job.clone()
    }
}

thread_local! {
    static HERE: RefCell<Option<Place>> = const { RefCell::new(None) };
}

/// What unwinds when work is stopped.
struct Stopped;

/// Puts back what was there, also when unwinding.
struct Before(Option<Place>);

impl Drop for Before {
    fn drop(&mut self) {
        HERE.with(|h| *h.borrow_mut() = self.0.take());
    }
}

/// Where this thread is, to go on from there on others.
pub fn here() -> Option<Place> {
    HERE.with(|h| h.borrow().clone())
}

/// Works at a place that another thread was at.
pub fn at<R>(place: &Option<Place>, work: impl FnOnce() -> R) -> R {
    let _before = Before(HERE.with(|h| h.replace(place.clone())));
    work()
}

/// Works on a job.
pub fn run<R>(job: &Arc<Job>, work: impl FnOnce() -> R) -> R {
    at(&Some(Place { job: job.clone(), from: 0.0, to: 1.0 }), work)
}

/// Does a part of the work, from one share of it to another.
pub fn within<R>(from: f32, to: f32, work: impl FnOnce() -> R) -> R {
    let place = here().map(|p| {
        let long = p.to - p.from;
        Place { from: p.from + long * from, to: p.from + long * to, ..p }
    });
    at(&place, work)
}

/// Says that this share of the work is done, and stops here if it has to.
pub fn check(done: f32) {
    let Some(p) = here() else { return };
    if p.job.stopped() {
        std::panic::resume_unwind(Box::new(Stopped));
    }
    let now = p.from + (p.to - p.from) * done.clamp(0.0, 1.0);
    p.job.done.fetch_max((now * 1000.0) as u32, Ordering::Relaxed);
}

/// The same as `Manifold::boolean`, but it can be stopped.
pub fn boolean(a: &Manifold, b: &Manifold, op: OpType) -> Manifold {
    let Some(place) = here() else { return a.boolean(b, op) };
    let engine = BooleanConfig::default_engine();
    let made = a.boolean_with_engine_and_token(b, op, engine, Some(&place.job.token));
    check(0.0);
    made
}

/// The same as `Manifold::rebuild_solid`, but it can be stopped.
pub fn rebuild_solid(solid: &Manifold, rule: WindingRule) -> Manifold {
    let place = here();
    let made = solid.rebuild_solid_with_token(rule, place.as_ref().map(|p| &p.job.token));
    check(0.0);
    made
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    #[test]
    fn shares_add_up_and_never_go_back() {
        let job = Arc::new(Job::default());
        run(&job, || {
            check(0.1);
            within(0.5, 0.9, || {
                within(0.5, 1.0, || check(0.5));
                assert!((job.done() - 0.8).abs() < 0.002);
            });
            check(0.2);
            assert!((job.done() - 0.8).abs() < 0.002);
        });
        assert!(here().is_none());
    }

    #[test]
    fn stops_on_other_threads_too() {
        let job = Arc::new(Job::default());
        let work = || {
            run(&job, || {
                crate::around::side_by_side(&[1, 2, 3], |n| {
                    if *n == 2 {
                        job.stop();
                    }
                    let ball = Manifold::sphere(5.0, 32);
                    boolean(&ball, &Manifold::sphere(4.0, 32), OpType::Subtract).volume()
                })
            })
        };
        assert!(catch_unwind(AssertUnwindSafe(work)).is_err());
        assert!(here().is_none());
        // Without a job nothing stops.
        check(1.0);
    }
}
