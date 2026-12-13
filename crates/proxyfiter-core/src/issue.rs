//! Stable structured causes used at the application diagnostic boundary.
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum Position {
    #[error("node position {0}")]
    Node(usize),
    #[error("rule position {0}")]
    Rule(usize),
    #[error("binding position {0}")]
    Binding(usize),
    #[error("default action")]
    Default,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum Issue {
    #[error("reversed ports")]
    ReversedPorts,
    #[error("invalid listener")]
    InvalidListener,
    #[error("invalid node")]
    InvalidNode,
    #[error("invalid rule")]
    InvalidRule,
    #[error("invalid action")]
    InvalidAction,
    #[error("invalid import")]
    InvalidImport,
}

impl Issue {
    pub fn at(self, position: Position) -> anyhow::Error {
        anyhow::Error::new(self).context(position)
    }
}
