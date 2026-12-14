// SPDX-License-Identifier: BUSL-1.1
//! Testing a side without time: two sides over a session in memory, and helpers for a clock that
//! moves only when every task waits.
//!
//! Run each test on one thread with Tokio's clock paused, `#[tokio::test(start_paused = true)]`.
//! Nothing in the library reads the clock, so the paused clock moves only when every task
//! waits: waiting on it is waiting until the sides have nothing left to do ([`idle`]), and a
//! timeout on it fires only when what is awaited can no longer happen ([`within`]). What a test
//! needs to happen in an order, it orders with gates it opens, not with time.

use std::future::Future;
use std::time::Duration;

use contracts::check::{Contract, Session as Settings, Side};
use contracts_portal::Contracted;
use contracts_portal::StartError;
use contracts_portal::memory::{self, Memory};

pub use contracts_portal::memory::lose;

/// Awaits `what`, panicking if every task comes to wait before it happens: on a paused clock,
/// the timeout fires only then.
///
/// # Panics
///
/// When every task waits and `what` has not happened, as when the sides deadlock.
pub async fn within<T>(what: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(3600), what)
        .await
        .expect("happens before every task waits")
}

/// Returns once no task can go on: the sides have done all they can until something outside
/// them, such as a gate the test opens, changes. On a paused clock it waits for that and no
/// longer.
pub async fn idle() {
    tokio::time::sleep(Duration::from_secs(1)).await;
}

/// Both sides of `contract` over one session in memory, with default session settings: side
/// zero, side one, and a handle on the session that [`lose`] ends.
///
/// # Errors
///
/// As the Portal adapter's `start`.
pub async fn sides(
    contract: &Contract,
) -> Result<(Contracted<Memory>, Contracted<Memory>, Memory), StartError> {
    let (zero, one) = memory::pair();
    let handle = zero.handle();
    let settings = Settings::default();
    let zero = Contracted::start(zero, contract.clone(), Side::Zero, &settings).await?;
    let one = Contracted::start(one, contract.clone(), Side::One, &settings).await?;
    Ok((zero, one, handle))
}
