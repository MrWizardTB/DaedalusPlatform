//! The text of one file: a rope with undo, any number of carets, and the
//! editing commands of an IDE. Positions are character offsets.

mod buffer;
mod caret;
pub mod ops;
pub mod search;

pub use buffer::{Buffer, Change, Edit, EditKind};
pub use caret::{Caret, Carets};
pub use ropey::Rope;
