//! Tab 文件夹: programs on disk, whether or not they are running.
use super::rows::{self, column, Cell, Layout, Sheet};
use super::ruled;
use super::select::Program;
use super::{ProcModalState, Source};
use crate::format::format_bytes;
use crate::i18n::rules::programs as tr;
#[cfg(not(target_arch = "wasm32"))]
use crate::system::programs::scan;
use crate::system::programs::{inspect, ProgramFile, Scan};
use crate::ui::components::hint;
use crate::ui::widgets::columns;
use crate::ui::widgets::control::{input, ControlExt};
use crate::ui::widgets::dense_table::{self as dt, Col};
use crate::ui::{app_icons, ProxyFilterApp};
use gpui_kit::component::{button::Button, h_flex, input::InputState, v_flex, IconName};
use gpui_kit::*;
use std::borrow::Cow;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Failure {
    /// The folder is missing or may not be read.
    Unreadable,
    /// The system offers no file chooser, for example without a portal.
    NoChooser,
}

pub(super) struct FolderState {
    /// Accepts a typed or pasted path; also shows the chosen one.
    pub path: Entity<InputState>,
    folder: Option<PathBuf>,
    programs: Vec<ProgramFile>,
    truncated: bool,
    unreadable: usize,
    /// Chosen files that are not programs.
    rejected: usize,
    failure: Option<Failure>,
    busy: bool,
    cancel: Arc<AtomicBool>,
    /// The page's chooser while it is open.
    #[cfg(target_arch = "wasm32")]
    host: Option<super::host::Browser>,
}

impl FolderState {
    pub(super) fn new(path: Entity<InputState>) -> Self {
        Self {
            path,
            folder: None,
            programs: Vec::new(),
            truncated: false,
            unreadable: 0,
            rejected: 0,
            failure: None,
            busy: false,
            cancel: Arc::default(),
            #[cfg(target_arch = "wasm32")]
            host: None,
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub(super) fn host_mut(&mut self) -> &mut Option<super::host::Browser> {
        &mut self.host
    }

    /// Forget the previous folder and stop a scan that is still running.
    fn restart(&mut self) -> Arc<AtomicBool> {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::default();
        self.folder = None;
        self.programs.clear();
        self.truncated = false;
        self.unreadable = 0;
        self.rejected = 0;
        self.failure = None;
        self.busy = true;
        self.cancel.clone()
    }
}

impl Drop for FolderState {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

fn program(file: &ProgramFile) -> Program {
    Program {
        name: file.name.clone(),
        path: file.path.to_string_lossy().into_owned(),
        extra: file.helpers.clone(),
    }
}

enum Loaded {
    Folder(PathBuf, std::io::Result<Scan>),
    Files {
        programs: Vec<ProgramFile>,
        rejected: usize,
    },
}

/// Whether the choice is a folder to search, not programs themselves.
fn is_folder(path: &std::path::Path) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    let folder = path.is_dir() && inspect(path).is_none() || !path.exists();
    // The page cannot look at the disk: what is not a program is searched.
    #[cfg(target_arch = "wasm32")]
    let folder = inspect(path).is_none();
    folder
}

/// Read chosen paths in the background: one folder is searched, files are
/// checked one by one. macOS bundles are folders but count as programs.
pub(super) fn load(
    app: &mut ProxyFilterApp,
    paths: Vec<PathBuf>,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    let Some(modal) = &mut app.proc_modal else {
        return;
    };
    modal.show_new(Source::Folder, window, cx);
    let cancel = modal.folder.restart();
    #[cfg(target_arch = "wasm32")]
    {
        cx.spawn(async move |weak, cx| {
            let loaded = if let [folder] = paths.as_slice() {
                if is_folder(folder) {
                    Loaded::Folder(
                        folder.clone(),
                        crate::system::programs::scan_async(folder.clone()).await,
                    )
                } else {
                    let mut programs = Vec::new();
                    for path in &paths {
                        if let Some(file) =
                            crate::system::programs::inspect_async(path.clone()).await
                        {
                            programs.push(file);
                        }
                    }
                    Loaded::Files {
                        rejected: paths.len() - programs.len(),
                        programs,
                    }
                }
            } else {
                let mut programs = Vec::new();
                for path in &paths {
                    if let Some(file) = crate::system::programs::inspect_async(path.clone()).await {
                        programs.push(file);
                    }
                }
                Loaded::Files {
                    rejected: paths.len() - programs.len(),
                    programs,
                }
            };
            let _ = weak.update(cx, |app, cx| {
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                let Some(modal) = &mut app.proc_modal else {
                    return;
                };
                let state = &mut modal.folder;
                state.busy = false;
                match loaded {
                    Loaded::Folder(folder, Ok(found)) => {
                        state.folder = Some(folder);
                        state.programs = found.programs;
                        state.truncated = found.truncated;
                        state.unreadable = found.unreadable;
                    }
                    Loaded::Folder(_, Err(error)) => {
                        if error.kind() != ErrorKind::Interrupted {
                            state.failure = Some(Failure::Unreadable);
                        }
                    }
                    Loaded::Files { programs, rejected } => {
                        for file in &programs {
                            modal.ticks.add(program(file));
                        }
                        state.programs = programs;
                        state.rejected = rejected;
                    }
                }
                for file in &state.programs {
                    app_icons::warm_name_index(&file.name, &file.path.to_string_lossy());
                }
                cx.notify();
            });
        })
        .detach();
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let watch = cancel.clone();
        let task = cx.background_executor().spawn(async move {
            if let [folder] = paths.as_slice() {
                if is_folder(folder) {
                    return Loaded::Folder(folder.clone(), scan(folder, &watch));
                }
            }
            let programs: Vec<ProgramFile> =
                paths.iter().filter_map(|path| inspect(path)).collect();
            Loaded::Files {
                rejected: paths.len() - programs.len(),
                programs,
            }
        });
        cx.spawn(async move |weak, cx| {
            let loaded = task.await;
            let _ = weak.update(cx, |app, cx| {
                // A newer choice or a closed dialog has cancelled this one.
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                let Some(modal) = &mut app.proc_modal else {
                    return;
                };
                let state = &mut modal.folder;
                state.busy = false;
                match loaded {
                    Loaded::Folder(folder, Ok(found)) => {
                        state.folder = Some(folder);
                        state.programs = found.programs;
                        state.truncated = found.truncated;
                        state.unreadable = found.unreadable;
                    }
                    Loaded::Folder(_, Err(error)) => {
                        if error.kind() != ErrorKind::Interrupted {
                            state.failure = Some(Failure::Unreadable);
                        }
                    }
                    Loaded::Files { programs, rejected } => {
                        // Someone who picks a file has already made the choice.
                        for file in &programs {
                            modal.ticks.add(program(file));
                        }
                        state.programs = programs;
                        state.rejected = rejected;
                    }
                }
                for file in &state.programs {
                    app_icons::warm_name_index(&file.name, &file.path.to_string_lossy());
                }
                cx.notify();
            });
        })
        .detach();
    }
    cx.notify();
}

/// Enter in the path field. Quotes from "Copy as path" and a leading `~` are
/// understood.
pub(super) fn open_typed_path(
    app: &mut ProxyFilterApp,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    let Some(modal) = &app.proc_modal else {
        return;
    };
    let text = modal.folder.path.read(cx).value().to_string();
    if let Some(path) = typed_path(&text, std::env::home_dir()) {
        load(app, vec![path], window, cx);
    }
}

fn typed_path(text: &str, home: Option<PathBuf>) -> Option<PathBuf> {
    let text = text.trim().trim_matches('"').trim();
    if text.is_empty() {
        return None;
    }
    if let (Some(rest), Some(home)) = (text.strip_prefix('~'), home) {
        if rest.is_empty() || rest.starts_with(['/', '\\']) {
            return Some(home.join(rest.trim_start_matches(['/', '\\'])));
        }
    }
    Some(PathBuf::from(text))
}

/// The page's own chooser: the browser's shows the wrong computer.
#[cfg(target_arch = "wasm32")]
fn browse(
    app: &mut ProxyFilterApp,
    folders: bool,
    _: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    let Some(modal) = &app.proc_modal else {
        return;
    };
    let typed = typed_path(&modal.folder.path.read(cx).value(), None);
    super::host::open(app, typed, !folders, cx);
}

/// The system's own chooser, for one folder or any number of files.
#[cfg(not(target_arch = "wasm32"))]
fn browse(
    app: &mut ProxyFilterApp,
    folders: bool,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    let Some(modal) = &app.proc_modal else {
        return;
    };
    let generation = modal.generation;
    let answer = cx.prompt_for_paths(PathPromptOptions {
        files: !folders,
        directories: folders,
        multiple: !folders,
        prompt: Some(tr::choose().into()),
    });
    cx.spawn_in(window, async move |weak, cx| {
        let answer = answer.await;
        let _ = weak.update_in(cx, |app, window, cx| {
            let Some(modal) = app
                .proc_modal
                .as_mut()
                .filter(|m| m.generation == generation)
            else {
                return;
            };
            match answer {
                Ok(Ok(Some(paths))) if !paths.is_empty() => {
                    // The field always names the folder on show.
                    let shown = if folders {
                        paths[0].to_string_lossy().into_owned()
                    } else {
                        String::new()
                    };
                    modal
                        .folder
                        .path
                        .update(cx, |input, cx| input.set_value(shown, window, cx));
                    load(app, paths, window, cx);
                }
                Ok(Ok(_)) => {}
                Ok(Err(_)) | Err(_) => {
                    modal.folder.failure = Some(Failure::NoChooser);
                    cx.notify();
                }
            }
        });
    })
    .detach();
}

fn filtered<'a>(modal: &'a ProcModalState, query: &str) -> Vec<&'a ProgramFile> {
    let needle = query.trim().to_lowercase();
    modal
        .folder
        .programs
        .iter()
        .filter(|file| {
            needle.is_empty()
                || file.name.to_lowercase().contains(&needle)
                || crate::ui::app_names::friendly(&file.path.to_string_lossy())
                    .is_some_and(|name| name.to_lowercase().contains(&needle))
                || file.path.to_string_lossy().to_lowercase().contains(&needle)
        })
        .collect()
}

pub(super) fn visible(modal: &ProcModalState, query: &str) -> Vec<Program> {
    filtered(modal, query).into_iter().map(program).collect()
}

const LAYOUT: Layout = Layout {
    key: "pick_folder",
    columns: &[
        column("program", Col::grow_by(200., 1.), 0),
        column("path", Col::grow_by(240., 2.), 1),
        column("has_rule", Col::grow_by(120., 0.8), 1),
        column("size", Col::fixed(92.).end(), 2),
    ],
};

/// What the columns need to show `list` whole.
fn natural(sheet: &mut Sheet, list: &[&ProgramFile], cx: &App) {
    let natural = &mut sheet.natural;
    columns::content(
        natural,
        cx,
        "program",
        list.iter().map(|f| {
            let program = program(f);
            let mut text = rows::name_text(&program);
            if !program.extra.is_empty() {
                text.push_str("  ");
                text.push_str(&tr::helpers(program.extra.len()));
            }
            Cow::Owned(text)
        }),
        rows::NAME_CHROME,
    );
    columns::content(
        natural,
        cx,
        "path",
        list.iter().map(|f| Cow::Owned(program(f).path)),
        0.,
    );
}

pub(super) fn chooser(modal: &ProcModalState, cx: &Context<ProxyFilterApp>) -> Div {
    h_flex()
        .w_full()
        .min_w_0()
        .items_center()
        .gap_2()
        .flex_wrap()
        .child(
            div()
                .flex_1()
                .min_w(px(220.))
                .child(input(&modal.folder.path, tr::path_placeholder())),
        )
        .child(
            Button::new("program-browse-folder")
                .icon(IconName::FolderOpen)
                .text_label(tr::browse_folder())
                .on_click(cx.listener(|this, _, window, cx| browse(this, true, window, cx))),
        )
        .child(
            Button::new("program-browse-files")
                .text_label(tr::browse_files())
                .on_click(cx.listener(|this, _, window, cx| browse(this, false, window, cx))),
        )
}

/// What the last choice could not fully answer.
fn notices(state: &FolderState) -> Vec<String> {
    let mut lines = Vec::new();
    match state.failure {
        Some(Failure::NoChooser) => lines.push(tr::no_chooser().to_owned()),
        Some(Failure::Unreadable) => lines.push(tr::folder_failed().to_owned()),
        None => {}
    }
    if state.rejected > 0 {
        lines.push(tr::not_programs(state.rejected));
    }
    if state.truncated {
        lines.push(tr::folder_truncated().to_owned());
    }
    if state.unreadable > 0 {
        lines.push(tr::folder_unreadable(state.unreadable));
    }
    lines
}

pub(super) fn table(
    app: &ProxyFilterApp,
    modal: &ProcModalState,
    query: &str,
    room: f32,
    cx: &Context<ProxyFilterApp>,
) -> AnyElement {
    let state = &modal.folder;
    #[cfg(target_arch = "wasm32")]
    if let Some(browser) = &state.host {
        return super::host::view(browser, cx);
    }
    let count = filtered(modal, query).len();
    let list = if count > 0 {
        let labels = [
            tr::col_program(),
            tr::col_path(),
            tr::col_has_rule(),
            tr::col_size(),
        ];
        let mut sheet = Sheet::new(LAYOUT, room, &labels, cx);
        natural(&mut sheet, &filtered(modal, query), cx);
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
                    .map(|(ix, file)| {
                        let program = program(file);
                        let name = rows::name_cell(&program, 1, None, cx);
                        let name = if program.extra.is_empty() {
                            name
                        } else {
                            h_flex()
                                .min_w_0()
                                .gap_1p5()
                                .child(name)
                                .child(dt::muted(tr::helpers(program.extra.len()), cx))
                                .into_any_element()
                        };
                        let cells: Vec<Cell> = vec![
                            name,
                            rows::path_cell(&program.path, cx),
                            ruled::cell(modal, &program, cx),
                            dt::muted(format_bytes(file.size), cx).into_any_element(),
                        ];
                        rows::row(modal, ix, &program, None, LAYOUT, shown, cells, cx)
                    })
                    .collect()
            },
        )
    } else {
        let (title, detail) = if state.busy {
            (tr::folder_scanning(), "")
        } else if !state.programs.is_empty() {
            (tr::no_match(), tr::no_match_detail())
        } else if state.folder.is_some() || state.rejected > 0 {
            (tr::folder_none(), tr::folder_none_detail())
        } else {
            (tr::folder_empty_title(), tr::folder_empty_detail())
        };
        dt::frame(cx)
            .child(dt::empty(title, detail, None, cx))
            .into_any_element()
    };
    v_flex()
        .flex_1()
        .min_h_0()
        .w_full()
        .gap_2()
        .children(notices(state).into_iter().map(|line| hint(line, cx)))
        .child(list)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::typed_path;
    use std::path::PathBuf;

    #[::core::prelude::v1::test]
    fn pasted_paths_lose_their_quotes_and_home_is_expanded() {
        let home = Some(PathBuf::from("/home/me"));
        assert_eq!(typed_path("  ", home.clone()), None);
        assert_eq!(
            typed_path("\"C:\\Program Files\\App\" ", None),
            Some(PathBuf::from("C:\\Program Files\\App"))
        );
        assert_eq!(
            typed_path("~/apps", home.clone()),
            Some(PathBuf::from("/home/me/apps"))
        );
        assert_eq!(typed_path("~other", home), Some(PathBuf::from("~other")));
    }
}
