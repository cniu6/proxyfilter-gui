//! On-demand pickers shared by the list page and the rule editor. Every
//! panel is user-triggered, generation-guarded and cleared on navigation.
pub(in crate::ui) mod conn_actions;
pub(in crate::ui) mod conn_bar;
pub(in crate::ui) mod conn_data;
pub(in crate::ui) mod conn_rows;
pub(in crate::ui) mod conn_view;
pub(in crate::ui) mod connections;
#[cfg(test)]
pub(in crate::ui) mod proc_rows;
