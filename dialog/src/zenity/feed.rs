//! What a dialog reads from stdin.

#[derive(Clone, Debug, PartialEq)]
#[allow(dead_code, reason = "Task 7 reads them")]
pub enum Stdin {
    None,
    Progress,
    ListCells { columns: usize },
    Text,
    Notify,
}
