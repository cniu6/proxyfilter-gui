//! Only atomic core reads are allowed before admitting a window action.
use crate::core::{AppCommand, CommandState};
use crate::{i18n::shell, problem::Problem};
use anyhow::{ensure, Result};
use proxyfilter_core::AppConfig;

/// A button belongs to the page visit and operation that displayed it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Frame {
    visit: u64,
    operation: u64,
    pub revision: u64,
}

/// Keep the raw value private to the window, including whitespace and IME checks.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Edit {
    pub field: u64,
    pub generation: u64,
    pub raw: String,
}

struct Pending {
    id: u64,
    source: Frame,
    state: CommandState,
    /// An edit that leaves the engines alone, so the page stays on screen.
    in_place: bool,
}

pub(super) struct Delivery {
    pub same_visit: bool,
    pub changed: bool,
    pub result: Result<()>,
}

#[derive(Default)]
pub(super) struct Gate {
    visit: u64,
    operation: u64,
    pending: Option<Pending>,
}

impl Gate {
    pub(super) fn frame(&self, revision: u64) -> Frame {
        Frame {
            visit: self.visit,
            operation: self.operation,
            revision,
        }
    }

    pub(super) fn same_visit(&self, frame: Frame) -> bool {
        self.visit == frame.visit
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
            CommandState::Idle => self.pending.as_ref().map(|pending| pending.state),
            other => Some(other),
        }
    }

    pub(super) fn allows(&self, frame: Frame, state: CommandState, revision: u64) -> bool {
        self.busy(state).is_none() && frame == self.frame(revision)
    }

    /// The UI thread invokes `start` exactly once, never on a busy or stale frame.
    pub(super) fn submit<T>(
        &mut self,
        frame: Frame,
        current: CommandState,
        revision: u64,
        command: AppCommand,
        start: impl FnOnce(AppCommand, u64) -> Result<T>,
    ) -> Result<Option<(u64, T)>> {
        if !self.allows(frame, current, revision) {
            return Ok(None);
        }
        let state = match &command {
            AppCommand::Start => CommandState::Starting,
            AppCommand::Stop => CommandState::Stopping,
            AppCommand::Switch(_) => CommandState::Switching,
            AppCommand::Apply(_) => CommandState::Applying,
        };
        self.invalidate();
        let task = start(command, frame.revision)?;
        let id = self.operation;
        self.pending = Some(Pending {
            id,
            source: frame,
            state,
            in_place: false,
        });
        Ok(Some((id, task)))
    }

    /// Mark the pending operation as one that leaves the engines running.
    pub(super) fn keep_page(&mut self) {
        if let Some(pending) = &mut self.pending {
            pending.in_place = true;
        }
    }

    /// Whether the window's own pending operation replaces what engines do.
    pub(super) fn swaps_engines(&self) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|pending| !pending.in_place)
    }

    /// A stale delivery must never consume a newer operation's slot.
    pub(super) fn finish(
        &mut self,
        id: u64,
        current: CommandState,
        revision: u64,
        result: Result<u64>,
    ) -> Option<Delivery> {
        if self.pending.as_ref()?.id != id {
            return None;
        }
        let pending = self.pending.take()?;
        if current != CommandState::Idle {
            return None;
        }
        let base = pending.source.revision;
        let publishes = matches!(
            pending.state,
            CommandState::Applying | CommandState::Switching
        );
        let result = result.and_then(|published| {
            ensure!(
                revision == published && Some(published) == base.checked_add(u64::from(publishes)),
                Problem::new(shell::changed, "PF8001")
            );
            Ok(())
        });
        Some(Delivery {
            same_visit: self.visit == pending.source.visit,
            changed: base != revision,
            result,
        })
    }
}

/// Whether an edit leaves every engine and its listener where they are: rules,
/// nodes, forwards and switches that are swapped into what already runs.
pub(super) fn engines_stay(old: &AppConfig, new: &AppConfig) -> bool {
    old.active_engine == new.active_engine
        && old.stacked_engines == new.stacked_engines
        && old.mixed_listen_addr == new.mixed_listen_addr
}

#[cfg(test)]
mod tests;
