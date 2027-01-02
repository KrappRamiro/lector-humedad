//! The device's tasks: futures that run forever, side by side on the main thread.
//!
//! A device builds one [`Task`] per job with [`forever`] or [`until_error`], and hands them all to [`run_until_exit`].
//! That function polls them in turn on the current thread with `block_on`, and returns when the first one ends.
//! There is no other executor, so a task that blocks instead of awaiting stops all of them.
//! A task that ends is a fault, so the device then restarts with [`restart::fail`](crate::restart::fail).
//!
//! The project doesn't use `embassy_executor`.
//! Its task functions can't be generic, and each GPIO pin has its own ADC channel type, so every sensor pin would need a copy of its task.
//! Boxing each future into one array lets differently typed tasks share `select_array`, and `block_on` lets them borrow from the stack instead of needing `'static`.
//! `select_array` (not `join_array`) makes a task that ends visible at once.
//! Only a set of tasks that changes at runtime would justify another design, such as `FuturesUnordered` from the `futures` crate.
//!
//! ```no_run
//! # use fak_core::fault::TaskFault;
//! # use fak_esp::{restart, tasks, wifi};
//! # fn device(wifi: &mut esp_idf_svc::wifi::EspWifi<'static>) {
//! let exit = tasks::run_until_exit([
//!     tasks::forever(TaskFault::Sensor, async {
//!         loop {
//!             // Read a sensor, then wait for the next reading.
//!             embassy_time::Timer::after_secs(1).await;
//!         }
//!     }),
//!     tasks::until_error(wifi::monitor(wifi, |change| log::info!("WiFi: {change:?}"))),
//! ]);
//! // The tasks were dropped, so whatever they borrowed is free again.
//! restart::fail_early(exit)
//! # }
//! ```

use std::{convert::Infallible, pin::Pin};

use embassy_futures::select::select_array;
use esp_idf_svc::hal::task::block_on;
use fak_core::fault::{Fault, HasFault, TaskFault};

/// A task as [`run_until_exit`] takes it: a boxed future that borrows for `'a`.
/// Boxing gives futures of different types one type, so they fit in one array.
pub type Task<'a> = Pin<Box<dyn Future<Output = TaskExit> + 'a>>;

/// Why a task stopped.
/// Tasks run forever, so ending is a fault.
///
/// It carries its code ([`HasFault`]) and converts into an `anyhow::Error` with the reason, so it goes straight to [`restart::fail`](crate::restart::fail).
#[derive(Debug)]
pub struct TaskExit {
    fault: Fault,
    reason: anyhow::Error,
}

impl HasFault for TaskExit {
    fn fault(&self) -> Fault {
        self.fault
    }
}

impl From<TaskExit> for anyhow::Error {
    fn from(exit: TaskExit) -> Self {
        exit.reason
    }
}

/// Wraps a future that should never end.
/// If it ends anyway, the task exits with `fault`.
pub fn forever<'a>(fault: TaskFault, future: impl Future<Output = ()> + 'a) -> Task<'a> {
    Box::pin(async move {
        future.await;
        TaskExit {
            fault: Fault::Task(fault),
            reason: anyhow::anyhow!("a task that runs forever ended"),
        }
    })
}

/// Wraps a future that runs until it fails, such as [`wifi::monitor`](crate::wifi::monitor).
/// It can only end with an error, and the task exits with that error's code and reason.
pub fn until_error<'a, E>(future: impl Future<Output = Result<Infallible, E>> + 'a) -> Task<'a>
where
    E: HasFault + Into<anyhow::Error>,
{
    Box::pin(async move {
        let Err(e) = future.await;
        TaskExit {
            fault: e.fault(),
            reason: e.into(),
        }
    })
}

/// Runs every task on the current thread until one ends, and returns why it ended.
///
/// The other tasks are dropped before it returns, so their borrows end.
/// An empty array fails the build: no task would ever end, and the call would block forever.
#[must_use]
pub fn run_until_exit<const N: usize>(tasks: [Task<'_>; N]) -> TaskExit {
    const { assert!(N > 0, "run_until_exit needs at least one task") };
    block_on(select_array(tasks)).0
}
