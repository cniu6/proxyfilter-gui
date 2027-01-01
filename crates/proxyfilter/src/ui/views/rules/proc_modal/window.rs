//! Tab 窗口定位: the program behind the window that was pointed at, plus the
//! processes that belong to it. Helpers often carry the actual traffic, so
//! they are listed and those of the same installation come ticked.
use super::rows::{self, column, Cell, Layout, Sheet};
use super::ruled;
use super::select::Program;
use super::{running, ProcModalState, Source};
use crate::i18n::rules as rtr;
use crate::i18n::rules::programs as tr;
use crate::system::window_pick::Availability;
use crate::ui::widgets::columns;
use crate::ui::widgets::dense_table::{self as dt, Col};
use crate::ui::widgets::pill::{tag_pill, TagTone};
use crate::ui::{app_icons, tokens, ProxyFilterApp};
use gpui_kit::component::{h_flex, theme::ActiveTheme, v_flex, StyledExt};
use gpui_kit::*;
#[cfg(not(target_arch = "wasm32"))]
use proxyfilter_engine::list_process_nodes;
use proxyfilter_engine::{family_of, AppProcessSnapshot, FamilyMember, FamilyRole};
use std::borrow::Cow;
use std::collections::HashMap;

/// All processes running one executable, with their closest relation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FamilyRow {
    pub program: Program,
    pub role: FamilyRole,
    pub pids: Vec<u32>,
}

pub(super) struct Family {
    pid: u32,
    /// The window's title, or `None` when opened from a row's menu.
    title: Option<String>,
    loading: bool,
    rows: Vec<FamilyRow>,
}

/// One row per executable: a browser runs dozens of processes, but a rule
/// names the file only once.
pub(super) fn group(members: Vec<FamilyMember>) -> Vec<FamilyRow> {
    let mut rows: Vec<FamilyRow> = Vec::new();
    let mut place: HashMap<(String, String), usize> = HashMap::new();
    for FamilyMember { node, role } in members {
        let program = Program::new(node.name, node.path);
        let at = *place
            .entry((program.key(), program.path.to_lowercase()))
            .or_insert_with(|| {
                rows.push(FamilyRow {
                    program,
                    role,
                    pids: Vec::new(),
                });
                rows.len() - 1
            });
        rows[at].role = rows[at].role.min(role);
        rows[at].pids.push(node.pid);
    }
    rows.sort_by_key(|row| row.role);
    rows
}

/// Read the family of `pid` afresh; the program may be newer than the last
/// snapshot. Its own installation is ticked, foreign children are not.
pub(super) fn show_family(
    app: &mut ProxyFilterApp,
    pid: u32,
    title: Option<String>,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    let Some(modal) = &mut app.proc_modal else {
        return;
    };
    modal.show_new(Source::Window, window, cx);
    modal.family = Some(Family {
        pid,
        title,
        loading: true,
        rows: Vec::new(),
    });
    let generation = modal.generation;
    #[cfg(target_arch = "wasm32")]
    {
        cx.spawn(async move |weak, cx| {
            let rows = group(family_of(
                &proxyfilter_engine::list_process_nodes_async().await,
                pid,
            ));
            let _ = weak.update(cx, |app, cx| {
                let Some(modal) = app
                    .proc_modal
                    .as_mut()
                    .filter(|m| m.generation == generation)
                else {
                    return;
                };
                let Some(family) = modal.family.as_mut().filter(|f| f.pid == pid) else {
                    return;
                };
                for row in &rows {
                    app_icons::warm_name_index(&row.program.name, &row.program.path);
                    if row.role != FamilyRole::Launched {
                        modal.ticks.add(row.program.clone());
                    }
                }
                family.rows = rows;
                family.loading = false;
                cx.notify();
            });
        })
        .detach();
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let task = cx
            .background_executor()
            .spawn(async move { group(family_of(&list_process_nodes(), pid)) });
        cx.spawn(async move |weak, cx| {
            let rows = task.await;
            let _ = weak.update(cx, |app, cx| {
                let Some(modal) = app
                    .proc_modal
                    .as_mut()
                    .filter(|m| m.generation == generation)
                else {
                    return;
                };
                let Some(family) = modal.family.as_mut().filter(|f| f.pid == pid) else {
                    return;
                };
                for row in &rows {
                    app_icons::warm_name_index(&row.program.name, &row.program.path);
                    if row.role != FamilyRole::Launched {
                        modal.ticks.add(row.program.clone());
                    }
                }
                family.rows = rows;
                family.loading = false;
                cx.notify();
            });
        })
        .detach();
    }
    cx.notify();
}

fn filtered<'a>(modal: &'a ProcModalState, query: &str) -> Vec<&'a FamilyRow> {
    let needle = query.trim().to_lowercase();
    modal
        .family
        .iter()
        .flat_map(|family| &family.rows)
        .filter(|row| {
            needle.is_empty()
                || row.program.named(&needle)
                || row.program.path.to_lowercase().contains(&needle)
                || row.pids.iter().any(|pid| pid.to_string().contains(&needle))
        })
        .collect()
}

pub(super) fn visible(modal: &ProcModalState, query: &str) -> Vec<Program> {
    filtered(modal, query)
        .into_iter()
        .map(|row| row.program.clone())
        .collect()
}

const LAYOUT: Layout = Layout {
    key: "pick_window",
    columns: &[
        column("program", Col::grow_by(170., 1.), 0),
        column("role", Col::fixed(96.), 4),
        column("path", Col::grow_by(150., 1.3), 1),
        column("has_rule", Col::grow_by(120., 0.8), 1),
        column("traffic", Col::fixed(136.), 3),
        column("ports", Col::fixed(160.), 2),
        column("pid", Col::fixed(92.).end(), 5),
    ],
};

fn role_cell(role: FamilyRole, cx: &App) -> Cell {
    let (text, tone) = match role {
        FamilyRole::Origin => (tr::role_origin(), TagTone::Accent),
        FamilyRole::SameApp => (tr::role_same(), TagTone::Neutral),
        FamilyRole::Launched => (tr::role_launched(), TagTone::Warning),
    };
    tag_pill(text, tone, cx).into_any_element()
}

fn live<'a>(modal: &'a ProcModalState, program: &Program) -> Option<&'a AppProcessSnapshot> {
    let listed = |item: &&AppProcessSnapshot| program.same(&super::running::program(item));
    modal.items.iter().find(listed)
}

/// Which window this is, above the list of its programs.
fn heading(family: &Family, cx: &App) -> Div {
    let theme = cx.theme();
    let origin = family
        .rows
        .iter()
        .find(|row| row.role == FamilyRole::Origin)
        .map(|row| &row.program);
    let title = match &family.title {
        Some(title) if title.is_empty() => tr::window_untitled().to_owned(),
        Some(title) => tr::window_found(title),
        None => tr::program_family().to_owned(),
    };
    let detail = match origin {
        Some(program) if program.path.is_empty() => program.name.clone(),
        Some(program) => program.path.clone(),
        None => String::new(),
    };
    h_flex()
        .flex_shrink_0()
        .w_full()
        .min_w_0()
        .items_center()
        .gap_2p5()
        .px_3()
        .py_2()
        .rounded(tokens::SUBCARD_RADIUS)
        .border_1()
        .border_color(theme.primary.opacity(0.45))
        .bg(theme.primary.opacity(0.08))
        .children(origin.map(|p| app_icons::app_icon(&p.path, &p.name, 24., cx)))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .text_size(tokens::BODY)
                        .font_semibold()
                        .child(title),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(tokens::CAPTION)
                        .text_color(theme.muted_foreground)
                        .child(detail),
                ),
        )
}

pub(super) fn table(
    app: &ProxyFilterApp,
    modal: &ProcModalState,
    query: &str,
    room: f32,
    cx: &Context<ProxyFilterApp>,
) -> AnyElement {
    let Some(family) = &modal.family else {
        let (title, detail) = match modal.access {
            Availability::Ready => (tr::window_empty_title(), tr::window_empty_detail()),
            // A page stands in for Wayland: it sees no other windows either.
            Availability::Wayland if cfg!(target_arch = "wasm32") => (
                crate::i18n::web::window_pick_title(),
                crate::i18n::web::window_pick_detail(),
            ),
            Availability::Wayland => (tr::wayland_title(), tr::wayland_detail()),
        };
        return dt::frame(cx)
            .child(dt::empty(title, detail, None, cx))
            .into_any_element();
    };
    if family.loading || family.rows.is_empty() {
        let text = if family.loading {
            tr::family_loading()
        } else {
            tr::family_gone()
        };
        return dt::frame(cx)
            .child(dt::empty(text, "", None, cx))
            .into_any_element();
    }
    let count = filtered(modal, query).len();
    let list = if count == 0 {
        rows::nothing(modal, false, cx)
    } else {
        let labels = [
            tr::col_program(),
            tr::col_role(),
            tr::col_path(),
            tr::col_has_rule(),
            rtr::proc_col_rate(),
            rtr::proc_col_ports(),
            "PID",
        ];
        let mut sheet = Sheet::new(LAYOUT, room, &labels, cx);
        let listed = filtered(modal, query);
        columns::content(
            &mut sheet.natural,
            cx,
            "program",
            listed
                .iter()
                .map(|r| Cow::Owned(rows::name_text(&r.program))),
            rows::NAME_CHROME,
        );
        columns::content(
            &mut sheet.natural,
            cx,
            "path",
            listed
                .iter()
                .map(|r| Cow::Borrowed(r.program.path.as_str())),
            0.,
        );
        rows::table(
            app,
            sheet,
            count,
            &modal.scroll,
            cx,
            |modal, query, range, shown, cx| {
                let list = filtered(modal, query);
                range
                    .filter_map(|ix| Some((ix, *list.get(ix)?)))
                    .map(|(ix, row)| {
                        let live = live(modal, &row.program);
                        let cells: Vec<Cell> = vec![
                            rows::name_cell(&row.program, row.pids.len(), None, cx),
                            role_cell(row.role, cx),
                            rows::path_cell(&row.program.path, cx),
                            ruled::cell(modal, &row.program, cx),
                            running::rate_cell(live, cx),
                            running::ports_cell(live, cx),
                            dt::muted(rows::pid_text(&row.pids), cx).into_any_element(),
                        ];
                        rows::row(
                            modal,
                            ix,
                            &row.program,
                            row.pids.first().copied(),
                            LAYOUT,
                            shown,
                            cells,
                            cx,
                        )
                    })
                    .collect()
            },
        )
    };
    v_flex()
        .flex_1()
        .min_h_0()
        .w_full()
        .gap_2()
        .child(heading(family, cx))
        .child(list)
        .into_any_element()
}

/// Shown under the list while it holds programs that are not ticked for a
/// reason the user should know.
pub(super) fn note(modal: &ProcModalState) -> Option<&'static str> {
    modal
        .family
        .as_ref()?
        .rows
        .iter()
        .any(|row| row.role == FamilyRole::Launched)
        .then(tr::family_note)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proxyfilter_engine::ProcessNode;

    #[::core::prelude::v1::test]
    fn processes_of_one_executable_share_a_row_with_the_closest_role() {
        let member = |pid, path: &str, role| FamilyMember {
            node: ProcessNode {
                pid,
                parent: 0,
                name: path.rsplit('/').next().unwrap().into(),
                path: path.into(),
            },
            role,
        };
        let rows = group(vec![
            member(5, "/opt/app/helper", FamilyRole::SameApp),
            member(9, "/usr/bin/curl", FamilyRole::Launched),
            member(6, "/opt/app/main", FamilyRole::SameApp),
            member(7, "/opt/app/main", FamilyRole::Origin),
        ]);
        let brief: Vec<_> = rows
            .iter()
            .map(|r| (r.program.name.as_str(), r.role, r.pids.len()))
            .collect();
        assert_eq!(
            brief,
            [
                ("main", FamilyRole::Origin, 2),
                ("helper", FamilyRole::SameApp, 1),
                ("curl", FamilyRole::Launched, 1),
            ]
        );
    }
}
