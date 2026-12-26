//! What the board draws from its tickets, computed once per change instead of once per frame.

/// Cached per `NativeKanbanState::revision`; see `NativeKanbanState::derived`.
pub struct KanbanDerived {
    pub revision: u64,
    /// The lanes drawn, as indices into `columns` (a hidden lane is left out while it is empty).
    pub shown: Vec<usize>,
    /// Per shown lane, in order: indices into `tickets`, filtered and sorted.
    pub lanes: Vec<Vec<usize>>,
    pub filter_count: usize,
    pub nothing_matches: bool,
}
