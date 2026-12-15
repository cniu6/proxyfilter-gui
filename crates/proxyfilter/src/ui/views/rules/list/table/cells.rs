//! Cells of the rules table and the pinned fallback row. Controls sit inside
//! `shielded`, so pressing them never selects or starts dragging the row.
use super::super::super::actions::{edit_rule_icon, open_default_editor};
use super::super::super::nav_state::{disabled_reason, ActionState, RowAction, DEFAULT_RULE_ID};
use super::super::super::rows::{self, HostLogic, RuleRow};
use super::super::{drag_grip, enable_control_small, hit_bar, shielded};
use super::{default_selected, Field};
use crate::i18n::rules::list as tr;
use crate::ui::widgets::chips::{app_chip_single_line, host_chip_single_line};
use crate::ui::widgets::dense_table::{self as dt, Col};
use crate::ui::widgets::pill::{action_pill, position_badge, tag_pill, TagTone};
use crate::ui::ProxyFilterApp;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    h_flex, switch::Switch, theme::ActiveTheme, Disableable, IconName, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::{Move, TransportProtocol};

#[derive(Debug, Clone, Copy)]
pub(super) struct Ctx {
    pub hit: bool,
    pub can_drag: bool,
    pub reorder_ok: bool,
    pub draft: bool,
    pub total: usize,
}

pub(super) fn cell(row: &RuleRow, field: Field, ctx: Ctx, cx: &Context<ProxyFilterApp>) -> Div {
    match field {
        Field::Position => h_flex()
            .items_center()
            .gap_1()
            .when(ctx.can_drag, |r| r.child(drag_grip(cx)))
            .child(position_badge(row.position, cx)),
        Field::Name => name(row, ctx.hit, cx),
        Field::Apps if row.apps.is_empty() => any(cx),
        Field::Apps => app_chip_single_line(format!("rule-apps-{}", row.id), &row.apps, cx),
        Field::Hosts => hosts(row, cx),
        Field::Ports if row.ports.is_empty() => any(cx),
        Field::Ports => div()
            .min_w_0()
            .truncate()
            .text_ellipsis_middle()
            .child(row.ports.join("; ")),
        Field::Proto => proto(row.protocol, cx),
        Field::Action => action(row, cx),
        Field::Hits => h_flex()
            .w_full()
            .items_center()
            .justify_end()
            .gap_1p5()
            .when(row.hit_count > 0, |c| {
                c.child(div().w(px(22.)).child(hit_bar(row.hit_ratio, cx)))
            })
            .child(dt::muted(tr::count_times(row.hit_count), cx)),
        Field::Edit => shielded(row_actions(row, ctx, cx)),
        Field::Enable => enable_control_small(row, cx),
    }
}

fn any(cx: &App) -> Div {
    dt::muted(tr::any(), cx)
}

fn proto(protocol: TransportProtocol, cx: &App) -> Div {
    let label = if protocol == TransportProtocol::Any {
        tr::all()
    } else {
        protocol.label()
    };
    tag_pill(label, TagTone::Neutral, cx)
}

fn name(row: &RuleRow, hit: bool, cx: &App) -> Div {
    h_flex()
        .min_w_0()
        .w_full()
        .items_center()
        .gap_1p5()
        .child(div().min_w_0().flex_1().truncate().child(row.name.clone()))
        .when_some(row.shadowed_by, |r, pos| {
            r.child(tag_pill(
                crate::i18n::rules::shadowed_badge(pos),
                TagTone::Warning,
                cx,
            ))
        })
        .when(hit, |r| r.child(tag_pill(tr::hits(), TagTone::Accent, cx)))
}

fn hosts(row: &RuleRow, cx: &App) -> Div {
    let mut chips = h_flex().items_center().gap_1().min_w_0().overflow_hidden();
    match row.host_logic {
        HostLogic::None => return any(cx),
        HostLogic::Or => chips = chips.child(dt::muted(tr::or(), cx).flex_shrink_0()),
        HostLogic::And => chips = chips.child(tag_pill(tr::all_of(), TagTone::Warning, cx)),
        HostLogic::Single => {}
    }
    chips.child(host_chip_single_line(
        format!("rule-hosts-{}", row.id),
        &row.hosts,
        cx,
    ))
}

fn action(row: &RuleRow, cx: &App) -> Div {
    h_flex()
        .min_w_0()
        .items_center()
        .gap_1()
        .overflow_hidden()
        .child(action_pill(row.action.kind, row.action.label.clone(), cx))
        .when_some(row.action.udp_label.clone(), |c, udp| {
            c.child(dt::muted(udp, cx))
        })
        .when_some(row.action.nic_label.clone(), |c, nic| {
            c.child(dt::muted(tr::via(&nic), cx))
        })
}

/// Pen (edit) first, then ▲▼. The same order and icons as the fallback row.
fn row_actions(row: &RuleRow, ctx: Ctx, cx: &Context<ProxyFilterApp>) -> Div {
    let state = ActionState {
        selected: true,
        draft: ctx.draft,
        reorder_ok: ctx.reorder_ok,
        first: row.position <= 1,
        last: row.position >= ctx.total,
    };
    let arrow =
        |key: &'static str, icon: IconName, action: RowAction, how: Move, tip: &'static str| {
            let reason = disabled_reason(&state, action);
            let rid = row.id.clone();
            dt::icon_action(
                format!("rule-{key}-{}", row.id),
                icon,
                reason.unwrap_or(tip),
            )
            .disabled(reason.is_some())
            .on_click(cx.listener(move |this, _, window, cx| {
                this.reorder_rule(&rid, how, window, cx);
            }))
        };
    h_flex()
        .items_center()
        .gap_0p5()
        .child(edit_rule_icon(&row.id, &row.name, "rule-table", cx).disabled(ctx.draft))
        .child(arrow(
            "up",
            IconName::ArrowUp,
            RowAction::Up,
            Move::Up,
            tr::up(),
        ))
        .child(arrow(
            "down",
            IconName::ArrowDown,
            RowAction::Down,
            Move::Down,
            tr::down(),
        ))
}

/// The fallback row, pinned under the virtual list so it is always in view.
/// It uses the same columns as every rule and is edited with the same pen.
pub(super) fn default_row(
    app: &ProxyFilterApp,
    cols: &[(Field, Col)],
    hit: bool,
    cx: &Context<ProxyFilterApp>,
) -> Stateful<Div> {
    let (kind, label) = {
        let cfg = app.core.config.read();
        rows::describe_action_with_groups(&cfg.default_action, &cfg.proxies, &cfg.proxy_groups)
    };
    let theme = cx.theme();
    let selected = default_selected(app);
    let base = theme.muted.opacity(0.22);
    let success = theme.success;
    let border = theme.border;
    let draft = app.rule.is_some();
    let mut el = dt::row("rule-row-default", selected, false, cx)
        .flex_shrink_0()
        .border_t_1()
        .border_color(border)
        .cursor_pointer()
        .when(!selected, |r| r.bg(base))
        .when(hit && !selected, |r| r.bg(success.opacity(0.12)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, event: &MouseDownEvent, window, cx| {
                if event.click_count == 2 {
                    open_default_editor(this, window, cx);
                } else {
                    this.rule_screen.selected = Some(DEFAULT_RULE_ID.to_owned());
                    this.confirm = None;
                    cx.notify();
                }
            }),
        );
    for (field, col) in cols {
        let inner = match field {
            Field::Position => tag_pill(tr::default(), TagTone::Neutral, cx),
            Field::Name => div()
                .min_w_0()
                .truncate()
                .font_medium()
                .child(tr::default_rule_title()),
            Field::Apps | Field::Hosts | Field::Ports => any(cx),
            Field::Proto => proto(TransportProtocol::Any, cx),
            Field::Action => action_pill(kind, label.clone(), cx),
            Field::Hits => dt::muted("—", cx),
            Field::Edit => shielded(
                h_flex().items_center().child(
                    dt::icon_action(
                        "rule-default-edit",
                        AssetIcon::SquarePen,
                        tr::edit_default(),
                    )
                    .disabled(draft)
                    .on_click(
                        cx.listener(|this, _, window, cx| open_default_editor(this, window, cx)),
                    ),
                ),
            )
            .pr(px(44.)),
            Field::Enable => shielded(
                Switch::new("rule-default-enabled")
                    .checked(true)
                    .disabled(true)
                    .xsmall()
                    .tooltip(tr::default_immutable()),
            ),
        };
        el = el.child(dt::cell(*col).child(inner));
    }
    el
}
