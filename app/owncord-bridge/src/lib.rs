//! `owncord-bridge` (L4).
//!
//! Owns: The tokio `Runtime` as a GPUI global, `spawn_tokio` returning GPUI
//! tasks that abort on drop, [`ask()`] for a call with its answer, [`follow()`]
//! for a value that changes, the event pump and the coalescing mailbox,
//! shutdown sequencing and the quit path.
//!
//! Never: No domain logic.
//!
//! Layer rules: `docs/architecture.md` section 2.3 and 2.4. Concurrency
//! notes: `docs/architecture-notes/session.md`.
//!
//! Everything but [`Tokio`], [`spawn_tokio`], [`ask()`], [`follow()`] and
//! [`Quit`] is executor-agnostic, so it is tested without a GPUI app; the GPUI
//! glue is a thin layer over it.

mod ask;
mod follow;
pub mod mailbox;
pub mod pump;
pub mod quit;
pub mod runtime;
pub mod shutdown;

pub use ask::ask;
pub use follow::follow;
pub use mailbox::{Mailbox, MailboxSender};
pub use pump::{EventPump, PumpBudget, PumpSource, TurnOutcome, Wake};
pub use quit::{ClientStep, Quit, QuitPhase, QuitSteps, StepFuture};
pub use runtime::{Cancelled, RuntimeSlot, Tokio, TokioTask, spawn_tokio};
pub use shutdown::{CLIENT_BACKSTOP, ShutdownPlan, ShutdownReport, Watchdog, run_shutdown};
