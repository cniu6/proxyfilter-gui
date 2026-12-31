//! Which saved rule already names a program. The picker reads the rules when it
//! opens and compares before it lists, once per program.
use super::rows::Cell;
use super::select::Program;
use super::{ProcModalState, ProcModalTarget};
use crate::i18n::rules::programs as tr;
use crate::ui::widgets::control::ControlExt;
use crate::ui::widgets::dense_table as dt;
use crate::ui::ProxyFilterApp;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::*;
use proxyfilter_core::{evaluation_order, ProgramPatterns, RoutingRule};
use std::cell::RefCell;
use std::collections::HashMap;

/// One saved rule that names programs.
pub(super) struct Ruled {
    pub id: String,
    pub name: String,
    pub enabled: bool,
}

/// The rules as the picker read them, and what each program was found under.
#[derive(Default)]
pub(super) struct Marks {
    rules: Vec<Ruled>,
    /// The program conditions of `rules`, in the same order.
    patterns: Option<ProgramPatterns>,
    found: RefCell<HashMap<(String, String), Option<usize>>>,
}

impl Marks {
    /// Rules without a program condition apply to every program, so they say
    /// nothing about one of them.
    pub(super) fn read(rules: &[RoutingRule]) -> Self {
        let mut named = Vec::new();
        let mut patterns = Vec::new();
        for at in evaluation_order(rules) {
            let Some(rule) = rules.get(at) else {
                continue;
            };
            let set: Vec<String> = rule
                .processes
                .iter()
                .map(|p| p.trim().to_owned())
                .filter(|p| !p.is_empty() && p != "*")
                .collect();
            if set.is_empty() {
                continue;
            }
            named.push(Ruled {
                id: rule.id.clone(),
                name: rule.name.clone(),
                enabled: rule.enabled,
            });
            patterns.push(set);
        }
        Self {
            rules: named,
            patterns: Some(ProgramPatterns::new(patterns.iter().map(Vec::as_slice))),
            found: RefCell::default(),
        }
    }

    /// The first enabled rule naming the program, else the first disabled one.
    pub(super) fn of(&self, program: &Program) -> Option<&Ruled> {
        let key = (program.name.clone(), program.path.clone());
        let at = *self.found.borrow_mut().entry(key).or_insert_with(|| {
            let mut first = None;
            for at in self.patterns.as_ref()?.naming(&program.name, &program.path) {
                if self.rules[at].enabled {
                    return Some(at);
                }
                first = first.or(Some(at));
            }
            first
        });
        at.map(|at| &self.rules[at])
    }
}

/// The rule's name, which opens it, or a dash. While a draft is being filled
/// the name only informs, because opening another rule would lose the way back.
pub(super) fn cell(
    modal: &ProcModalState,
    program: &Program,
    cx: &Context<ProxyFilterApp>,
) -> Cell {
    let Some(rule) = modal.marks.of(program) else {
        return dt::muted("—", cx).into_any_element();
    };
    let label = if rule.enabled {
        rule.name.clone()
    } else {
        tr::rule_off(&rule.name)
    };
    if modal.target != ProcModalTarget::QuickCreate {
        return dt::muted(label, cx).into_any_element();
    }
    let id = rule.id.clone();
    let element = SharedString::from(format!("ruled-{}-{}", program.name, program.path));
    div()
        .min_w_0()
        .child(
            Button::new(element)
                .dense()
                .link()
                .max_w_full()
                .text_label(label)
                .tooltip(tr::open_rule())
                .on_click(cx.listener(move |this, _, window, cx| {
                    // The row under the button must not tick.
                    cx.stop_propagation();
                    open(this, &id, window, cx);
                })),
        )
        .into_any_element()
}

fn open(app: &mut ProxyFilterApp, id: &str, window: &mut Window, cx: &mut Context<ProxyFilterApp>) {
    let rule = app
        .core
        .config
        .read()
        .rules
        .iter()
        .find(|r| r.id == id)
        .cloned();
    let Some(rule) = rule else {
        return;
    };
    app.proc_modal = None;
    app.reveal_saved_rule(id, cx);
    app.edit_rule(rule, window, cx);
    cx.notify();
}

#[cfg(test)]
mod tests {
    use super::{Marks, Program};
    use proxyfilter_core::RoutingRule;

    fn rule(id: &str, enabled: bool, priority: i32, processes: &[&str]) -> RoutingRule {
        RoutingRule {
            id: id.into(),
            name: id.into(),
            enabled,
            priority,
            processes: processes.iter().map(|s| (*s).to_owned()).collect(),
            ..Default::default()
        }
    }

    #[::core::prelude::v1::test]
    fn a_program_is_marked_with_the_rule_that_names_it_first() {
        let marks = Marks::read(&[
            rule("everything", true, 90, &[]),
            rule("off", false, 80, &["devin.exe"]),
            rule("path", true, 70, &[r"C:\Programs\Devin\Devin.exe"]),
            rule("name", true, 60, &["DEVIN.EXE", "bun*"]),
        ]);
        let found =
            |name: &str, path: &str| marks.of(&Program::new(name, path)).map(|r| r.id.clone());
        let app = r"c:\programs\devin\devin.exe";
        assert_eq!(found("Devin.exe", app).as_deref(), Some("path"));
        assert_eq!(
            found("devin.exe", r"D:\bin\devin.exe").as_deref(),
            Some("name")
        );
        assert_eq!(found("bun.exe", "").as_deref(), Some("name"));
        assert_eq!(found("other.exe", ""), None);
        // Only a disabled rule names it.
        let marks = Marks::read(&[rule("off", false, 1, &["a.exe"])]);
        assert!(marks
            .of(&Program::new("a.exe", ""))
            .is_some_and(|r| !r.enabled));
    }
}
