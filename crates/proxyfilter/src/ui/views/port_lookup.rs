//! Read-only local socket/port lookup and independent offline network tools.
//! The page owns only window drafts and one bounded kernel snapshot; it never
//! opens sockets, resolves names, terminates processes or changes system state.
mod filters;
mod model;
mod offline;
mod page;
mod state;
mod table;

pub(crate) use crate::i18n::port_lookup as tr;
pub(in crate::ui) use offline::render::{endpoint, subnet};
pub(in crate::ui) use page::render;
pub(in crate::ui) use state::{ReadError, State};
