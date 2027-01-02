//! Plays melodies on a buzzer that can change its tone.
//!
//! During the setup nothing else runs, so `main` calls [`play_blocking`].
//! Once the tasks run, a sound must not stop them.
//! So one task, [`SoundQueue::run`], owns the buzzer, and anything on the same thread asks for a melody with [`SoundQueue::play`].
//!
//! The library reports events, such as [`wifi::LinkChange`](crate::wifi::LinkChange), and the device chooses the sound of each one.
//!
//! ```no_run
//! # use fak_core::{fault::TaskFault, melody::{Tunable, kirby}};
//! # use fak_esp::{restart, sound::{self, SoundQueue}, tasks, wifi::{self, LinkChange}};
//! # fn device(buzzer: &mut impl Tunable, wifi: &mut esp_idf_svc::wifi::EspWifi<'static>) {
//! sound::play_blocking(buzzer, &kirby::ONE_UP);
//! let sounds = SoundQueue::new();
//! let exit = tasks::run_until_exit([
//!     tasks::forever(TaskFault::Sound, sounds.run(buzzer)),
//!     tasks::until_error(wifi::monitor(wifi, |change| {
//!         sounds.play(match change {
//!             LinkChange::Lost => &kirby::DOOR,
//!             LinkChange::Back => &kirby::HELPER,
//!         });
//!     })),
//! ]);
//! # restart::fail_early(exit)
//! # }
//! ```

use embassy_sync::{blocking_mutex::raw::NoopRawMutex, channel::Channel};
use embassy_time::Timer;
use esp_idf_svc::hal::task::block_on;
use fak_core::melody::{self, Note, Tunable};

/// How many melodies can wait for their turn.
const QUEUE_LEN: usize = 4;

/// Melodies that wait for their turn on the buzzer.
///
/// It is not `Sync`: the tasks that share it run inside one `block_on`, on one thread.
pub struct SoundQueue(Channel<NoopRawMutex, &'static [Note], QUEUE_LEN>);

impl SoundQueue {
    /// Creates an empty queue.
    #[must_use]
    pub const fn new() -> Self {
        Self(Channel::new())
    }

    /// Asks for a melody and returns at once. It sounds after the ones already waiting.
    /// When the queue is full the melody is dropped, with a warning in the log.
    pub fn play(&self, notes: &'static [Note]) {
        if self.0.try_send(notes).is_err() {
            log::warn!("too many sounds are waiting, so one was dropped");
        }
    }

    /// Plays the melodies of the queue forever, in order.
    pub async fn run(&self, buzzer: &mut impl Tunable) {
        loop {
            play(buzzer, self.0.receive().await).await;
        }
    }
}

impl Default for SoundQueue {
    fn default() -> Self {
        Self::new()
    }
}

/// Plays a melody and returns when it ends. Nothing else runs on this thread meanwhile, so use it only during the setup.
pub fn play_blocking(buzzer: &mut impl Tunable, notes: &[Note]) {
    block_on(play(buzzer, notes));
}

/// A sound that fails only logs a warning: it is no reason to stop the device.
async fn play(buzzer: &mut impl Tunable, notes: &[Note]) {
    let wait = async |millis: u32| Timer::after_millis(millis.into()).await;
    if let Err(e) = melody::play(buzzer, notes, wait).await {
        log::warn!("playing a melody: {e:?}");
    }
}
