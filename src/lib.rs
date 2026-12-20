//! RFC 6901 JSON Pointers, RFC 6902 JSON Patch, and RFC 7396 JSON Merge Patch.

#![forbid(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

mod diff;
mod equality;
mod merge;
mod patch;
mod pointer;

pub use diff::diff;
pub use merge::{MergeDiffError, merge_diff, merge_patch};
pub use patch::{Operation, Patch, PatchError, PatchErrorKind, apply};
pub use pointer::{Pointer, PointerError};
