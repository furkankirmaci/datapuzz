//! Objects that AI agents share as Markdown files, and that fit together like a puzzle.
//!
//! `piece` reads one file. `puzzle` checks a folder of them, `audit` runs tests and
//! finds what is not shown, and `sign` handles signatures. SPEC.md defines the format.

pub mod audit;
pub mod piece;
pub mod puzzle;
pub mod sign;
