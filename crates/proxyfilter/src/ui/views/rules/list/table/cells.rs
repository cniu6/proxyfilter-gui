//! Cells of the rules table and the pinned fallback row. Controls sit inside
//! `shielded`, so pressing them never selects or starts dragging the row.
use super::super::super::action_popover;
use super::super::super::actions::{edit_rule_icon, open_default_editor};
use super::super::super::rows::{HostLogic, RuleRow};
use super::super::{drag_grip, enable_control_small, hit_bar, shielded};
use super::Field;
use crate::i18n::rules::list as tr;
use crate::ui::widgets::chips::{app_chip_single_line, host_chip_single_line};
use crate::ui::widgets::dense_table as dt;
use crate::ui::widgets::pill::{action_pill, position_badge, tag_pill, TagTone};
use crate::ui::ProxyFilterApp;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{h_flex, theme::ActiveTheme, Disableable, Icon, Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::TransportProtocol;

#[derive(Debug, Clone, Copy)]
pub(super) struct Ctx {
    pub hit: bool,
    pub can_drag: bool,
    pub draft: bool,
}

pub(super) fn cell(
    app: &ProxyFilterApp,
    row: &RuleRow,
    field: Field,
    ctx: Ctx,
    cx: &Context<ProxyFilterApp>,
) -> Div {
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
        Field::Action => shielded(interactive_action(app, row, ctx.draft, cx)),
        Field::Hits => h_flex()
            .w_full()
            .items_center()
            .justify_end()
            .gap_1p5()
            .when(row.hit_count > 0, |c| {
                c.child(div().w(px(24.)).child(hit_bar(row.hit_ratio, cx)))
            })
            .child(dt::muted(tr::count_times(row.hit_count), cx).flex_shrink_0()),
        Field::Edit => shielded(row_actions(row, ctx, cx)),
        Field::Enable => enable_control_small(row, cx),
    }
}

/// Non-interactive cell replica rendered inside the full-width `DraggedRuleView`
/// so dragging a rule lifts the entire aligned row instead of a tiny pill.
pub(in crate::ui::views::rules::list) fn preview_cell(
    row: &RuleRow,
    field: Field,
    cx: &App,
) -> Div {
    let theme = cx.theme();
    match field {
        Field::Position => h_flex()
            .items_center()
            .gap_1()
            .child(drag_grip(cx))
            .child(position_badge(row.position, cx)),
        Field::Name => name(row, false, cx),
        Field::Apps if row.apps.is_empty() => any(cx),
        Field::Apps => app_chip_single_line(format!("drag-apps-{}", row.id), &row.apps, cx),
        Field::Hosts => hosts_for(format!("drag-hosts-{}", row.id), row, cx),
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
                c.child(div().w(px(24.)).child(hit_bar(row.hit_ratio, cx)))
            })
            .child(dt::muted(tr::count_times(row.hit_count), cx).flex_shrink_0()),
        Field::Edit => {
            let slot = |icon: Icon| {
                h_flex()
                    .w(crate::ui::tokens::CONTROL_DENSE_H)
                    .h(crate::ui::tokens::CONTROL_DENSE_H)
                    .flex_shrink_0()
                    .items_center()
                    .justify_center()
                    .child(icon.with_size(px(14.)).text_color(theme.muted_foreground))
            };
            h_flex()
                .items_center()
                .gap_0p5()
                .opacity(0.45)
                .child(slot(Icon::new(AssetIcon::SquarePen)))
        }
        Field::Enable => h_flex()
            .w(px(28.))
            .h(px(16.))
            .px(px(2.))
            .rounded_full()
            .items_center()
            .justify_end()
            .when(!row.enabled, |track| track.justify_start())
            .bg(if row.enabled {
                theme.primary
            } else {
                theme.switch
            })
            .child(
                div()
                    .w(px(12.))
                    .h(px(12.))
                    .rounded_full()
                    .bg(theme.switch_thumb),
            ),
    }
}

fn any(cx: &App) -> Div {
    dt::muted(tr::any(), cx)
}

fn proto(protocol: TransportProtocol, cx: &App) -> Div {
    let label = if protocol == TransportProtocol::Any {
        tr::any()
    } else {
        protocol.label()
    };
    tag_pill(label, TagTone::Neutral, cx)
}

fn name(row: &RuleRow, hit: bool, cx: &App) -> Div {
    let shown_tags = row.tags.iter().take(2);
    let extra_tags = row.tags.len().saturating_sub(2);
    h_flex()
        .min_w_0()
        .w_full()
        .items_center()
        .gap_1p5()
        .when(row.is_default, |r| {
            r.child(tag_pill(tr::default(), TagTone::Neutral, cx))
        })
        .child(
            div()
                .min_w_0()
                .flex_1()
                .truncate()
                .when(row.is_default, |d| d.font_medium())
                .child(row.name.clone()),
        )
        .children(shown_tags.map(|tag| tag_pill(tag.clone(), TagTone::Neutral, cx)))
        .when(extra_tags > 0, |r| {
            r.child(tag_pill(format!("+{extra_tags}"), TagTone::Neutral, cx))
        })
        .when_some(row.shadowed_by, |r, pos| {
            r.child(tag_pill(
                crate::i18n::rules::shadowed_badge(pos),
                TagTone::Warning,
                cx,
            ))
        })
        .when(hit, |r| {
            r.child(tag_pill(tr::matched_badge(), TagTone::Accent, cx))
        })
}

fn hosts(row: &RuleRow, cx: &App) -> Div {
    hosts_for(format!("rule-hosts-{}", row.id), row, cx)
}

fn hosts_for(id: String, row: &RuleRow, cx: &App) -> Div {
    let mut chips = h_flex().items_center().gap_1().min_w_0().overflow_hidden();
    match row.host_logic {
        HostLogic::None => return any(cx),
        HostLogic::Or => chips = chips.child(dt::muted(tr::or(), cx).flex_shrink_0()),
        HostLogic::And => chips = chips.child(tag_pill(tr::all_of(), TagTone::Warning, cx)),
        HostLogic::Single => {}
    }
    chips.child(host_chip_single_line(id, &row.hosts, cx))
}

/// A direct-via-adapter rule names its adapter inside the pill, like a proxy
/// rule names its node, so a narrow action column never clips it.
fn pill_label(row: &RuleRow) -> String {
    match (&row.action.kind, &row.action.nic_label) {
        // Adapters stay masked until the user lists them; the masked text
        // would only repeat the pill, so keep the plain action label then.
        (super::super::super::rows::ActionKind::DirectNic, Some(nic))
            if nic != crate::i18n::rules::select_adapter() =>
        {
            tr::nic_pill(nic)
        }
        _ => row.action.label.clone(),
    }
}

/// Everything the action cell says, to size its column.
pub(super) fn action_text(row: &RuleRow) -> String {
    match via_text(row) {
        Some(via) => format!("{}  {via}", pill_label(row)),
        None => pill_label(row),
    }
}

/// "via adapter" after the pill, only for a proxy hop bound to an adapter.
fn via_text(row: &RuleRow) -> Option<String> {
    if row.action.kind == super::super::super::rows::ActionKind::DirectNic {
        return None;
    }
    row.action.nic_label.as_deref().map(tr::via)
}

fn interactive_action(
    app: &ProxyFilterApp,
    row: &RuleRow,
    draft: bool,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let target = if row.is_default {
        action_popover::PopoverTarget::Default
    } else {
        action_popover::PopoverTarget::Rule(row.id.clone())
    };
    let pill = action_popover::pill_trigger(
        app,
        format!("rule-action-btn-{}", row.id),
        row.action.kind,
        pill_label(row),
        tr::click_change_action(),
        action_popover::PopoverSlot::Row,
        target,
        draft,
        cx,
    );
    h_flex()
        .min_w_0()
        .items_center()
        .gap_1()
        .overflow_hidden()
        .child(keep_readable(pill))
        .when_some(row.action.udp_label.clone(), |c, udp| {
            c.child(dt::muted(udp, cx))
        })
        .when_some(via_text(row), |c, via| c.child(dt::muted(via, cx)))
        .children(action_extra_badges(app, row, cx))
}

fn action_extra_badges(app: &ProxyFilterApp, row: &RuleRow, cx: &App) -> Option<AnyElement> {
    if row.action.kind == super::super::super::rows::ActionKind::DirectNic {
        let nic_info = row.action.nic_id.as_deref().and_then(|id| {
            let member = proxyfilter_core::nic_members(id).into_iter().next()?;
            app.adapters().iter().find(|n| n.id == member)
        });
        let mut extra = h_flex().min_w_0().items_center().gap_1().flex_shrink_0();
        let mut any = false;
        if let Some(info) = nic_info {
            if !info.is_up {
                extra = extra.child(tag_pill(
                    crate::i18n::rules::nic_offline(),
                    TagTone::Warning,
                    cx,
                ));
                any = true;
            } else if let Some(ip) = info.ipv4.first() {
                extra = extra.child(dt::muted(ip.clone(), cx).flex_shrink_0());
                any = true;
            }
        }
        if row.action.nic_missing_policy == proxyfilter_core::NicMissingPolicy::Block {
            extra = extra.child(tag_pill(
                crate::i18n::rules::nic_block_on_missing(),
                TagTone::Warning,
                cx,
            ));
            any = true;
        }
        return any.then(|| extra.into_any_element());
    }
    if let Some(pid) = row.action.proxy_id.as_deref() {
        let mut extra = h_flex().min_w_0().items_center().gap_1().flex_shrink_0();
        let mut any = false;
        let (latency, udp_target_id) = {
            let cfg = app.core.config.read();
            if let Some(node) = cfg.proxies.iter().find(|n| n.id == pid) {
                (
                    node.healthy.then_some(node.latency_ms).flatten(),
                    Some(node.id.clone()),
                )
            } else if let Some(group) = cfg.proxy_groups.iter().find(|g| g.id == pid) {
                let res = proxyfilter_core::preview_group_resolution_with_chains(
                    &group.id,
                    TransportProtocol::Tcp,
                    &cfg.proxies,
                    &cfg.proxy_groups,
                    &cfg.proxy_chains,
                );
                (
                    res.healthy.then_some(res.latency_ms).flatten(),
                    res.resolved_node_id,
                )
            } else if let Some(chain) = cfg.proxy_chains.iter().find(|c| c.id == pid) {
                (chain.healthy.then_some(chain.latency_ms).flatten(), None)
            } else {
                (None, None)
            }
        };
        if let Some(ms) = latency {
            extra = extra.child(dt::muted(crate::i18n::nodes::measured(ms), cx).flex_shrink_0());
            any = true;
        }
        if let Some(udp) = udp_target_id
            .as_deref()
            .and_then(|id| app.core.udp_probe_state(id))
        {
            let (label, _, tone) = crate::ui::views::proxies::describe_udp_probe(udp);
            extra = extra.child(tag_pill(label, tone, cx));
            any = true;
        }
        return any.then(|| extra.into_any_element());
    }
    None
}

/// The TCP pill keeps its text; a long UDP note beside it is what gets cut.
fn keep_readable(pill: impl IntoElement) -> Div {
    h_flex().flex_shrink_0().child(pill)
}

fn action(row: &RuleRow, cx: &App) -> Div {
    h_flex()
        .min_w_0()
        .items_center()
        .gap_1()
        .overflow_hidden()
        .child(keep_readable(action_pill(
            row.action.kind,
            pill_label(row),
            cx,
        )))
        .when_some(row.action.udp_label.clone(), |c, udp| {
            c.child(dt::muted(udp, cx))
        })
        .when_some(via_text(row), |c, via| c.child(dt::muted(via, cx)))
}

/// Only the edit pen: order is changed by dragging the row, never by arrows.
fn row_actions(row: &RuleRow, ctx: Ctx, cx: &Context<ProxyFilterApp>) -> Div {
    let edit_btn = if row.is_default {
        dt::icon_action(
            "rule-default-edit",
            AssetIcon::SquarePen,
            tr::edit_default(),
        )
        .disabled(ctx.draft)
        .on_click(cx.listener(|this, _, window, cx| open_default_editor(this, window, cx)))
    } else {
        edit_rule_icon(&row.id, &row.name, "rule-table", cx).disabled(ctx.draft)
    };
    h_flex().items_center().child(edit_btn)
}

#[cfg(test)]
mod tests {
    use super::super::super::super::rows::build_rows;
    use super::{pill_label, via_text};
    use proxyfilter_core::{RoutingRule, RuleAction};
    use std::collections::HashMap;

    fn rows(
        action: RuleAction,
        via_nic: Option<&str>,
        nics: &HashMap<String, String>,
    ) -> Vec<super::RuleRow> {
        let rule = RoutingRule {
            id: "r".into(),
            name: "r".into(),
            action,
            via_nic: via_nic.map(str::to_owned),
            ..Default::default()
        };
        build_rows(&[rule], &[0], &[], &HashMap::new(), nics)
    }

    #[test]
    fn an_adapter_rule_names_a_listed_adapter_inside_its_pill() {
        let nics = HashMap::from([("nic-1".to_owned(), "veth-b".to_owned())]);
        let row = &rows(RuleAction::DirectNic("nic-1".into()), None, &nics)[0];
        assert_eq!(
            pill_label(row),
            crate::i18n::rules::list::nic_pill("veth-b")
        );
        assert_eq!(via_text(row), None);
    }

    #[test]
    fn a_masked_adapter_keeps_the_plain_action_label() {
        let row = &rows(RuleAction::DirectNic("nic-1".into()), None, &HashMap::new())[0];
        assert_eq!(pill_label(row), row.action.label);
        assert_eq!(via_text(row), None);
    }

    #[test]
    fn a_proxy_hop_bound_to_an_adapter_still_says_via() {
        let nics = HashMap::from([("nic-1".to_owned(), "veth-b".to_owned())]);
        let row = &rows(RuleAction::Proxy("n".into()), Some("nic-1"), &nics)[0];
        assert_eq!(pill_label(row), row.action.label);
        assert_eq!(via_text(row), Some(crate::i18n::rules::list::via("veth-b")));
    }
}
