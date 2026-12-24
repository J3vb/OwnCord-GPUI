//! `owncord-bridge` (L4).
//!
//! Owns: The tokio `Runtime` as a GPUI global, `spawn_tokio` returning GPUI
//! tasks that abort on drop, [`ask()`] for a call with its answer, [`run()`]
//! for work without one, [`follow()`] for a value that changes, the event
//! pump, shutdown sequencing and the quit path.
//!
//! Never: No domain logic.
//!
//! Layer rules: `docs/architecture/02-crates.md` section 2.3 and 2.4. Concurrency
//! notes: `docs/architecture/session.md`.
//!
//! Everything but [`Tokio`], [`spawn_tokio`], [`ask()`], [`run()`],
//! [`follow()`] and [`Quit`] is executor-agnostic, so it is tested without a
//! GPUI app; the GPUI glue is a thin layer over it.

mod ask;
mod follow;
mod pump;
mod quit;
mod run;
mod runtime;
mod shutdown;

pub use ask::ask;
pub use follow::follow;
pub use pump::{EventPump, PumpBudget, PumpSource, Wake};
pub use quit::{ClientStep, Quit, QuitPhase, QuitSteps, StepFuture};
pub use run::run;
pub use runtime::{Cancelled, RuntimeSlot, Tokio, spawn_tokio};
pub use shutdown::{ShutdownPlan, ShutdownReport};
