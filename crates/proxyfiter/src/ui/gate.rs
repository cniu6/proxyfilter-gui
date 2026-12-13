//! Only atomic core reads are allowed before admitting a window action.
use crate::core::CommandState;

/// A button belongs to the page visit and operation that displayed it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Frame {
    visit: u64,
    operation: u64,
    revision: u64,
}

#[derive(Default)]
pub(super) struct Gate {
    visit: u64,
    operation: u64,
    pending: Option<CommandState>,
}

impl Gate {
    pub(super) fn frame(&self, revision: u64) -> Frame {
        Frame {
            visit: self.visit,
            operation: self.operation,
            revision,
        }
    }

    pub(super) fn navigate(&mut self) {
        self.visit = self.visit.wrapping_add(1);
        self.invalidate();
    }

    pub(super) fn invalidate(&mut self) {
        self.operation = self.operation.wrapping_add(1);
    }

    /// The worker may release its permit before GPUI receives the result.
    pub(super) fn busy(&self, state: CommandState) -> Option<CommandState> {
        match state {
            CommandState::Idle => self.pending,
            other => Some(other),
        }
    }

    pub(super) fn allows(&self, frame: Frame, state: CommandState, revision: u64) -> bool {
        self.busy(state).is_none() && frame == self.frame(revision)
    }
}

#[cfg(test)]
mod tests;
