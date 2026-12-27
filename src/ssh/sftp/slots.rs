//! Several files at once, but not more than a server puts up with.

use std::sync::Arc;

use futures::{StreamExt as _, TryStreamExt as _, stream};
use tokio::sync::Semaphore;

/// How many files are transferred at once over one connection.
const MAX_FILES: usize = 8;

/// The clones share the places.
#[derive(Clone)]
pub struct Slots(Arc<Semaphore>);

impl Slots {
    pub fn new() -> Self {
        Self(Arc::new(Semaphore::new(MAX_FILES)))
    }

    /// Runs every job, each in a place of its own. The first error drops what
    /// is under way and leaves out the rest.
    pub async fn run<E>(
        &self,
        jobs: impl IntoIterator<Item = impl Future<Output = Result<(), E>>>,
    ) -> Result<(), E> {
        let jobs = jobs.into_iter().map(|job| {
            let places = self.0.clone();
            async move {
                // Places are given in turn, so a large folder does not keep a
                // later transfer waiting until its end.
                let _place = places.acquire().await.expect("the places are never closed");
                job.await
            }
        });
        stream::iter(jobs).buffer_unordered(MAX_FILES).try_collect().await
    }
}

#[cfg(test)]
mod tests {
    use std::{
        cell::{Cell, RefCell},
        time::Duration,
    };

    use super::*;

    #[tokio::test(start_paused = true)]
    async fn transfers_share_the_places() {
        let slots = Slots::new();
        let (active, most, finished) = (Cell::new(0), Cell::new(0), Cell::new(0));
        let work = async |_: i32| {
            active.set(active.get() + 1);
            most.set(most.get().max(active.get()));
            tokio::time::sleep(Duration::from_secs(1)).await;
            active.set(active.get() - 1);
            finished.set(finished.get() + 1);
            Ok::<_, ()>(())
        };
        let other = slots.clone();
        let (one, two) = tokio::join!(slots.run((0..30).map(work)), other.run((0..30).map(work)));
        assert_eq!((one, two), (Ok(()), Ok(())));
        assert_eq!((most.get(), finished.get()), (MAX_FILES, 60));
    }

    #[tokio::test(start_paused = true)]
    async fn a_later_transfer_does_not_wait_for_the_whole_first_one() {
        let slots = Slots::new();
        let order = RefCell::new(Vec::new());
        let work = async |name: &'static str| {
            tokio::time::sleep(Duration::from_secs(1)).await;
            order.borrow_mut().push(name);
            Ok::<_, ()>(())
        };
        let (one, two) =
            tokio::join!(slots.run(["large"; 100].map(work)), slots.run(["small"].map(work)));
        assert_eq!((one, two), (Ok(()), Ok(())));
        let place = order.borrow().iter().position(|name| *name == "small");
        assert!(place.is_some_and(|place| place < 3 * MAX_FILES), "{place:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn an_error_stops_the_rest_and_frees_the_places() {
        let slots = Slots::new();
        let started = Cell::new(0);
        let work = async |number: u64| {
            started.set(started.get() + 1);
            tokio::time::sleep(Duration::from_secs(number + 1)).await;
            if number == 0 { Err("broken") } else { Ok(()) }
        };
        let result = slots.run((0..100).map(work)).await;
        assert_eq!(result, Err("broken"));
        assert_eq!(started.get(), MAX_FILES);
        assert_eq!(slots.0.available_permits(), MAX_FILES);
    }
}
