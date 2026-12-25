//! Rendering of the offline CIDR and endpoint tools. All values are read from
//! the stored input entities on each render, so typing and language changes
//! take effect without any network access or background task.
use super::super::tr;
use crate::i18n::tools as tools_tr;
use crate::ui::components::{card, hint, horizontal_rule, section_header};
use crate::ui::tokens::{BODY, CAPTION};
use crate::ui::widgets::dense_table::icon_action;
use crate::ui::ProxyFilterApp;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

const RESULT_MAX_W: Pixels = px(720.);

/// Subnet calculator for one IPv4 or IPv6 range.
pub(in crate::ui) fn subnet(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Div {
    let input = app.port_lookup.offline_tools.cidr_input.text(cx);
    let result = super::parse_cidr(&input);
    let membership = app.port_lookup.offline_tools.member_input.text(cx);
    let inside = if membership.parse::<std::net::IpAddr>().is_err() {
        tr::err_not_address()
    } else if super::contains(&input, &membership) {
        tr::cidr_inside()
    } else {
        tr::cidr_outside()
    };
    let fields = match &result {
        Ok(info) => [
            (tr::cidr_address(), info.input.clone()),
            (tr::cidr_prefix(), info.prefix.to_string()),
            (tr::cidr_family(), info.family.to_owned()),
            (tr::cidr_mask(), info.netmask.clone()),
            (tr::cidr_wildcard(), info.wildcard.clone()),
            (tr::cidr_first(), info.first.clone()),
            (tr::cidr_last(), info.last.clone()),
            (tr::cidr_count(), info.count.clone()),
            (tr::cidr_hosts(), info.host_count.clone()),
        ]
        .into_iter()
        .enumerate()
        .fold(v_flex().gap_1(), |col, (ix, (key, value))| {
            let copy = value.clone();
            col.child(
                h_flex()
                    .w_full()
                    .max_w(RESULT_MAX_W)
                    .min_w_0()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .w(px(100.))
                            .flex_shrink_0()
                            .text_size(CAPTION)
                            .child(hint(key, cx)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(BODY)
                            .child(value),
                    )
                    .child(
                        icon_action(("cidr-copy", ix), AssetIcon::Copy, tools_tr::copy()).on_click(
                            cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                                this.message(tools_tr::copied());
                                cx.notify();
                            }),
                        ),
                    ),
            )
        }),
        Err(error) => v_flex()
            .gap_1()
            .child(hint(tr::calc_error(error.code()), cx)),
    };
    card(cx)
        .flex_shrink_0()
        .gap_2()
        .child(section_header(
            tr::cidr_title(),
            tr::cidr_subtitle(),
            None,
            cx,
        ))
        .child(
            h_flex()
                .flex_wrap()
                .items_end()
                .gap_2()
                .child(input_field(
                    tr::cidr_input(),
                    &app.port_lookup.offline_tools.cidr_input,
                    tr::cidr_placeholder(),
                    px(220.),
                    cx,
                ))
                .child(input_field(
                    tr::cidr_membership(),
                    &app.port_lookup.offline_tools.member_input,
                    tr::cidr_membership_placeholder(),
                    px(180.),
                    cx,
                )),
        )
        .child(horizontal_rule(cx))
        .when(!input.is_empty(), |card| card.child(fields))
        .when(result.is_ok() && !membership.is_empty(), |view| {
            view.child(hint(inside, cx))
        })
        .child(hint(tr::offline_note(), cx))
}

/// Rewrites a literal address or endpoint in its usual form.
pub(in crate::ui) fn endpoint(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Div {
    let input = app.port_lookup.offline_tools.endpoint_input.text(cx);
    let (normalized, converted) = super::convert_line(&input);
    let error = super::format_endpoint(&input).err();
    card(cx)
        .flex_shrink_0()
        .gap_2()
        .child(section_header(
            tr::endpoint_title(),
            tr::endpoint_subtitle(),
            None,
            cx,
        ))
        .child(h_flex().flex_wrap().items_end().gap_2().child(input_field(
            tr::endpoint_input(),
            &app.port_lookup.offline_tools.endpoint_input,
            tr::endpoint_placeholder(),
            px(260.),
            cx,
        )))
        .child(horizontal_rule(cx))
        .when_some(error.filter(|_| !input.is_empty()), |view, err| {
            view.child(hint(tr::calc_error(err.code()), cx))
        })
        .when(error.is_none(), |view| {
            let copy = normalized.clone();
            view.child(
                h_flex()
                    .w_full()
                    .max_w(RESULT_MAX_W)
                    .min_w_0()
                    .items_center()
                    .gap_2()
                    .child(hint(tr::endpoint_result(), cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(BODY)
                            .child(normalized.clone()),
                    )
                    .child(
                        icon_action("endpoint-copy", AssetIcon::Copy, tools_tr::copy()).on_click(
                            cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                                this.message(tools_tr::copied());
                                cx.notify();
                            }),
                        ),
                    ),
            )
        })
        .when(error.is_none(), |view| {
            view.child(hint(
                if converted {
                    tr::endpoint_converted()
                } else {
                    tr::endpoint_unchanged()
                },
                cx,
            ))
        })
}

fn input_field(
    title: &'static str,
    entity: &crate::ui::fields::Field,
    placeholder: &'static str,
    width: Pixels,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    v_flex()
        .min_w(width)
        .gap_1()
        .child(hint(title, cx))
        .child(crate::ui::widgets::control::input(
            &entity.entity(),
            placeholder,
        ))
}
