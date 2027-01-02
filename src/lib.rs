//! Objects that AI agents share as Markdown files, and that fit together like a puzzle.
//!
//! Each layer uses only those below it:
//!
//! - `main`: the commands
//! - `enforce` and `hook` make agents keep a record, `gate` runs an agent so that only what it says in pieces comes
//!   back, and `report` writes a page for people
//! - `audit` puts all checks together
//! - `changes` finds changed files that no piece names, `prove` finds proofs that show nothing, `seal` adds to the record
//! - `puzzle` checks a folder of pieces, `sign` handles signatures
//! - `piece` reads one piece, `record` is the chain of hashes, `shell` runs commands, `mutate` breaks code,
//!   `ask` knows which inputs often show a mistake, `scan` runs other tools that look for mistakes
//! - `policy` has the rules of a project, `hidden` finds what a page does not show, `files` talks to git
//!
//! SPEC.md defines the format.

pub mod ask;
pub mod audit;
pub mod changes;
pub(crate) mod danger;
pub mod enforce;
pub mod files;
pub mod gate;
pub(crate) mod given;
pub mod hidden;
pub mod hook;
pub mod mutate;
pub mod piece;
pub mod policy;
pub mod prove;
pub mod puzzle;
pub mod record;
pub mod report;
pub(crate) mod scan;
pub mod seal;
pub(crate) mod shell;
pub mod sign;
