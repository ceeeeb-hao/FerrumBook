use std::cmp::Ordering;

/// Same-price amendment rules, fixed at session creation.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum AmendPolicy {
    /// A reduction keeps its place. An increase joins the tail.
    #[default]
    ReduceKeeps,
    /// Any actual change joins the tail.
    ChangeRequeues,
}

impl AmendPolicy {
    /// Revision of the decision table used by both named policies.
    pub const VERSION: u32 = 1;

    pub(crate) fn decide(self, before: i64, after: i64) -> AmendDecision {
        match after.cmp(&before) {
            Ordering::Equal => AmendDecision::Unchanged,
            Ordering::Greater => AmendDecision::IncreaseRequeued,
            Ordering::Less => match self {
                Self::ReduceKeeps => AmendDecision::ReductionKept,
                Self::ChangeRequeues => AmendDecision::ReductionRequeued,
            },
        }
    }
}

/// Why an accepted amendment kept or changed priority.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AmendDecision {
    Unchanged,
    ReductionKept,
    ReductionRequeued,
    IncreaseRequeued,
}

impl AmendDecision {
    pub fn requeues(self) -> bool {
        matches!(self, Self::ReductionRequeued | Self::IncreaseRequeued)
    }
}

/// The input that acquired the current (or last) queue position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Priority {
    pub seq: u64,
    pub command_id: u64,
}

/// A frozen decision, including successful no-ops. Retries reuse this record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Amendment {
    pub seq: u64,
    pub command_id: u64,
    pub order_id: u64,
    pub previous_remaining: i64,
    pub remaining: i64,
    pub previous_priority: Priority,
    pub priority: Priority,
    pub decision: AmendDecision,
}

impl Amendment {
    /// Positive for an increase, negative for a reduction.
    pub fn delta(&self) -> i64 {
        self.remaining - self.previous_remaining
    }
}
