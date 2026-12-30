//! Looking through the folders of the computer that runs the program, for the
//! page, whose own file dialog would show the computer the browser is on.

use crate::i18n::rules::programs as tr;
use crate::system::programs::{list_async, Listing};
use crate::ui::components::hint;
use crate::ui::widgets::control::ControlExt;
use crate::ui::widgets::dense_table as dt;
use crate::ui::ProxyFilterApp;
use gpui_kit::component::{
    button::Button, h_flex, v_flex, ActiveTheme, Disableable, Icon, IconName,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::path::PathBuf;
use std::rc::Rc;

#[derive(Clone)]
pub(super) struct Browser {
    listing: Rc<Listing>,
    /// Programs can be chosen themselves, not only the folder they are in.
    files: bool,
}

/// Show `folder`, or the home folder when it cannot be read.
pub(super) fn open(
    app: &mut ProxyFilterApp,
    folder: Option<PathBuf>,
    files: bool,
    cx: &mut Context<ProxyFilterApp>,
) {
    let _ = app;
    cx.spawn(async move |weak, cx| {
        let found = match folder {
            Some(typed) => match list_async(Some(typed)).await {
                Ok(listing) => Ok(listing),
                Err(_) => list_async(None).await,
            },
            None => list_async(None).await,
        };
        let _ = weak.update(cx, |app, cx| {
            match found {
                Ok(listing) => set(
                    app,
                    Some(Browser {
                        listing: Rc::new(listing),
                        files,
                    }),
                ),
                Err(error) => app.problem(&error),
            }
            cx.notify();
        });
    })
    .detach();
}

fn set(app: &mut ProxyFilterApp, browser: Option<Browser>) {
    if let Some(modal) = &mut app.proc_modal {
        *modal.folder.host_mut() = browser;
    }
}

fn go(app: &mut ProxyFilterApp, to: PathBuf, files: bool, cx: &mut Context<ProxyFilterApp>) {
    let _ = app;
    cx.spawn(async move |weak, cx| {
        let found = list_async(Some(to)).await;
        let _ = weak.update(cx, |app, cx| {
            match found {
                Ok(listing) => set(
                    app,
                    Some(Browser {
                        listing: Rc::new(listing),
                        files,
                    }),
                ),
                // Where it was stays on screen.
                Err(error) => app.problem(&error),
            }
            cx.notify();
        });
    })
    .detach();
}

/// Close the chooser and take `path` as if it had been typed.
fn choose(
    app: &mut ProxyFilterApp,
    path: PathBuf,
    folder: bool,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    set(app, None);
    let Some(modal) = &app.proc_modal else {
        return;
    };
    let shown = if folder {
        path.to_string_lossy().into_owned()
    } else {
        String::new()
    };
    modal
        .folder
        .path
        .update(cx, |input, cx| input.set_value(shown, window, cx));
    super::folder::load(app, vec![path], window, cx);
}

/// The last part of the path; a drive or `/` has none and shows whole.
fn name(path: &std::path::Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

pub(super) fn view(browser: &Browser, cx: &Context<ProxyFilterApp>) -> AnyElement {
    let listing = browser.listing.clone();
    let files = browser.files;
    let shown = listing.path.to_string_lossy().into_owned();
    let top = h_flex()
        .w_full()
        .min_w_0()
        .gap_2()
        .child(
            Button::new("host-up")
                .icon(IconName::ArrowUp)
                .disabled(listing.parent.is_none())
                .on_click(cx.listener(move |app, _, _, cx| {
                    let parent = app
                        .proc_modal
                        .as_mut()
                        .and_then(|m| m.folder.host_mut().as_ref())
                        .and_then(|b| b.listing.parent.clone());
                    if let Some(parent) = parent {
                        go(app, parent, files, cx);
                    }
                })),
        )
        .child(div().flex_1().min_w_0().truncate().child(shown))
        .when(!listing.path.as_os_str().is_empty(), |row| {
            let folder = listing.path.clone();
            row.child(
                Button::new("host-use-folder")
                    .text_label(tr::choose())
                    .on_click(cx.listener(move |app, _, window, cx| {
                        choose(app, folder.clone(), true, window, cx)
                    })),
            )
        })
        .child(
            Button::new("host-close")
                .icon(IconName::Close)
                .on_click(cx.listener(|app, _, _, cx| {
                    set(app, None);
                    cx.notify();
                })),
        );
    let folders = listing.folders.len();
    let count = folders + if files { listing.files.len() } else { 0 };
    let under_pointer = cx.theme().muted;
    let rows = uniform_list(
        "host-entries",
        count,
        cx.processor(move |_, range: std::ops::Range<usize>, _, cx| {
            range
                .map(|ix| {
                    let folder = ix < folders;
                    let path = if folder {
                        listing.folders[ix].clone()
                    } else {
                        listing.files[ix - folders].clone()
                    };
                    let label = name(&path);
                    h_flex()
                        .id(ix)
                        .w_full()
                        .min_w_0()
                        .h(px(30.))
                        .px_2()
                        .gap_2()
                        .cursor_pointer()
                        .hover(move |row| row.bg(under_pointer))
                        .child(Icon::new(if folder {
                            IconName::Folder
                        } else {
                            IconName::File
                        }))
                        .child(div().flex_1().min_w_0().truncate().child(label))
                        .on_click(cx.listener(move |app, _, window, cx| {
                            if folder {
                                go(app, path.clone(), files, cx);
                            } else {
                                choose(app, path.clone(), false, window, cx);
                            }
                        }))
                })
                .collect::<Vec<_>>()
        }),
    )
    .flex_1()
    .min_h_0();
    let truncated = browser.listing.truncated;
    v_flex()
        .flex_1()
        .min_h_0()
        .w_full()
        .gap_2()
        .child(top)
        .when(truncated, |col| col.child(hint(tr::folder_truncated(), cx)))
        .child(dt::frame(cx).flex_1().min_h_0().child(rows))
        .into_any_element()
}
