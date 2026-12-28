//! Objects that AI agents share as Markdown files, and that fit together like a puzzle.
//!
//! `piece` reads one file. `puzzle` checks a folder of them, `audit` runs tests,
//! `hidden` finds what is not shown, `sign` handles signatures, and `gate` runs an agent so that only what it says in
//! pieces comes back. `enforce` and `hook` make agents keep a record. `policy` has the rules of a project. SPEC.md defines the format.

pub mod audit;
pub mod enforce;
pub mod gate;
pub mod hidden;
pub mod hook;
pub mod piece;
pub mod policy;
pub mod puzzle;
pub mod record;
pub mod report;
pub mod sign;
