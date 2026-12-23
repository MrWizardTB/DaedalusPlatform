//! The platform's own tool windows. Plugins add theirs in the same way.

mod code;
mod commit;
mod notes;
mod project;
mod running;
mod tests;
mod todo;

use crate::ext::ToolWindow;

/// In the order of their buttons.
pub fn all() -> Vec<Box<dyn ToolWindow>> {
    vec![
        Box::<project::Tree>::default(),
        Box::<commit::Commit>::default(),
        Box::new(code::Structure),
        Box::new(code::Bookmarks),
        Box::new(running::Run),
        Box::new(tests::Tests),
        Box::<running::Debug>::default(),
        Box::new(running::Terminal),
        Box::new(code::Problems),
        Box::new(code::Find),
        Box::<todo::Todo>::default(),
        Box::new(todo::Preview),
        Box::<commit::Log>::default(),
        Box::new(notes::Notes),
    ]
}
