//! 统一的拖动排序：所有“有先后顺序”的列表（规则优先级、代理链各跳、
//! 代理组成员、配置列表）都用这里的握把、落点提示和拖动预览，
//! 不再放上移/下移按钮。规则见 docs/UI_DESIGN_SYSTEM.md 的“拖动排序”。
use gpui_kit::component::{h_flex, theme::ActiveTheme, v_flex};
use gpui_kit::*;

/// 行首的 2x3 六点握把（`⋮⋮`），鼠标变成抓手；整行都可以拖。
pub fn grip(cx: &App) -> Div {
    dots(cx).cursor_grab()
}

/// The room [`grip`] takes in a row, with the gap to what follows it.
pub const GRIP_SPAN: Pixels = px(15.);

fn dots(cx: &App) -> Div {
    let dot_color = cx.theme().muted_foreground.opacity(0.75);
    let col = || {
        v_flex()
            .gap(px(2.))
            .child(div().w(px(2.5)).h(px(2.5)).rounded_full().bg(dot_color))
            .child(div().w(px(2.5)).h(px(2.5)).rounded_full().bg(dot_color))
            .child(div().w(px(2.5)).h(px(2.5)).rounded_full().bg(dot_color))
    };
    h_flex()
        .items_center()
        .justify_center()
        .gap(px(2.))
        .px(px(2.))
        .py(px(2.))
        .flex_shrink_0()
        .child(col())
        .child(col())
}

/// 提示文字里代表握把的记号。
const GRIP_IN_TEXT: &str = "⋮⋮";

/// 一行提示：文字里的 `⋮⋮` 换成和行首一样的握把图标，和文字居中对齐。
/// 字体里没有两列点的字符，直接写字符会画成两条分开的虚线。
/// 宽度不够时，记号后面的文字先被截断。
pub fn drag_hint(text: &str, cx: &App) -> AnyElement {
    let Some((before, after)) = text.split_once(GRIP_IN_TEXT) else {
        return div()
            .min_w_0()
            .truncate()
            .child(SharedString::from(text.to_owned()))
            .into_any_element();
    };
    let rtl = crate::i18n::current().is_rtl();
    let part = |text: &str| {
        let text = text.trim_matches(['\u{202b}', '\u{202c}', ' ']);
        SharedString::from(if rtl {
            format!("\u{202b}{text}\u{202c}")
        } else {
            text.to_owned()
        })
    };
    // 从右往左的语言，记号前面的话在右边。
    let (left, right) = if rtl {
        (after, before)
    } else {
        (before, after)
    };
    h_flex()
        .min_w_0()
        .items_center()
        .gap_1()
        .child(div().flex_shrink_0().whitespace_nowrap().child(part(left)))
        .child(dots(cx))
        .child(div().min_w_0().truncate().child(part(right)))
        .into_any_element()
}

/// [`drag_hint`] 作为列表下面的一行说明。
pub fn reorder_hint(text: &str, cx: &App) -> Div {
    div()
        .text_size(crate::ui::tokens::CAPTION)
        .text_color(cx.theme().muted_foreground)
        .child(drag_hint(text, cx))
}

/// 落点提示：往上拖时目标行顶部出现 2px 主色线，往下拖时在底部，
/// 正好是松手后被拖项会落到的位置；目标行再铺一层浅主色。
pub fn drop_style(style: StyleRefinement, from: usize, to: usize, cx: &App) -> StyleRefinement {
    let style = if from > to {
        style.border_t_2()
    } else if from < to {
        style.border_b_2()
    } else {
        style
    };
    style
        .border_color(cx.theme().primary)
        .bg(cx.theme().primary.opacity(0.10))
}

/// 拖动预览的外框：半透明弹层底色、主色边框和阴影，所有列表一致。
pub fn preview_frame(cx: &App) -> Div {
    let theme = cx.theme();
    div()
        .rounded(crate::ui::tokens::ROW_RADIUS)
        .bg(theme.popover.opacity(0.96))
        .border_1()
        .border_color(theme.primary)
        .shadow_lg()
}

/// 行内按钮外包一层：按下按钮不会触发整行拖动或选中。
pub fn shield(child: impl IntoElement) -> Div {
    // 点击也要拦住：行本身的点击会切换选中（规则页的批量选择），
    // 按行内开关或按钮时不能顺带改变选中状态。
    // 两层都允许收缩，否则长文字的控件会撑出单元格、被直接切掉。
    div().min_w_0().child(
        div()
            .min_w_0()
            .id("reorder-control-shield")
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(child),
    )
}

/// 键盘排序的方向：行获得焦点后按 Ctrl（macOS 为 ⌘）+ ↑/↓ 移动一格。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Up,
    Down,
}

/// 把按键翻译成一格移动；不带修饰键的方向键留给列表滚动和焦点切换。
pub fn step_key(key: &str, control: bool, shift: bool) -> Option<Step> {
    match key {
        "up" if control && !shift => Some(Step::Up),
        "down" if control && !shift => Some(Step::Down),
        _ => None,
    }
}

/// 从按键事件里读出一格移动，Windows/Linux 用 Ctrl，macOS 用 ⌘ 或 Ctrl。
pub fn step_from(event: &KeyDownEvent, cx: &App) -> Option<Step> {
    let modifiers = &event.keystroke.modifiers;
    step_key(
        &event.keystroke.key,
        modifiers.secondary(cx) || modifiers.control,
        modifiers.shift,
    )
}

/// 把 `from` 处的元素移到 `to` 处（先取出再插入），与规则列表的
/// `move_entry_to` 语义一致。位置越界或不变时返回 `false`。
pub fn move_item<T>(list: &mut Vec<T>, from: usize, to: usize) -> bool {
    if from == to || from >= list.len() || to >= list.len() {
        return false;
    }
    let item = list.remove(from);
    list.insert(to, item);
    true
}

/// 编辑器内短列表（代理链各跳、代理组成员）的拖动载荷。`scope`
/// 区分不同列表，防止把一个列表的项拖进另一个列表。
#[derive(Clone)]
pub struct DragItem {
    pub scope: &'static str,
    pub from: usize,
    pub label: SharedString,
    pub width: Pixels,
}

/// 拖动时跟随鼠标的预览：握把 + 名称，外框与规则行预览一致。
pub struct DraggedItemView {
    label: SharedString,
    width: Pixels,
}

impl Render for DraggedItemView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        preview_frame(cx).child(
            h_flex()
                .w(if self.width > px(160.) {
                    self.width
                } else {
                    px(160.)
                })
                .h(px(30.))
                .px_2()
                .gap_2()
                .items_center()
                .text_sm()
                .text_color(cx.theme().foreground)
                .child(grip(cx))
                .child(self.label.clone()),
        )
    }
}

/// 给短列表的一行接上拖动：可拖起、显示落点提示、松手后回调
/// `on_move(app, from, to, cx)`。只接收同一 `scope` 的载荷。
pub fn attach<V: 'static>(
    el: Stateful<Div>,
    item: DragItem,
    cx: &Context<V>,
    on_move: impl Fn(&mut V, usize, usize, &mut Context<V>) + 'static,
) -> Stateful<Div> {
    let scope = item.scope;
    let at = item.from;
    el.on_drag(item, |drag, _, _, cx| {
        cx.new(|_| DraggedItemView {
            label: drag.label.clone(),
            width: drag.width,
        })
    })
    .can_drop(move |dragged, _, _| {
        dragged
            .downcast_ref::<DragItem>()
            .is_some_and(|d| d.scope == scope)
    })
    .drag_over::<DragItem>(move |style, dragged, _, cx| {
        if dragged.scope == scope {
            drop_style(style, dragged.from, at, cx)
        } else {
            style
        }
    })
    .on_drop::<DragItem>(cx.listener(move |this, dragged: &DragItem, _, cx| {
        if dragged.scope == scope && dragged.from != at {
            on_move(this, dragged.from, at, cx);
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::{move_item, step_key, Step};

    #[test]
    fn only_modified_arrows_move_a_row() {
        assert_eq!(step_key("up", true, false), Some(Step::Up));
        assert_eq!(step_key("down", true, false), Some(Step::Down));
        assert_eq!(step_key("up", false, false), None);
        assert_eq!(step_key("down", true, true), None);
        assert_eq!(step_key("left", true, false), None);
    }

    #[test]
    fn move_item_takes_the_target_slot() {
        let mut v = vec!['a', 'b', 'c', 'd'];
        assert!(move_item(&mut v, 0, 2));
        assert_eq!(v, ['b', 'c', 'a', 'd']);
        assert!(move_item(&mut v, 3, 0));
        assert_eq!(v, ['d', 'b', 'c', 'a']);
    }

    #[test]
    fn move_item_ignores_noops_and_out_of_range() {
        let mut v = vec![1, 2, 3];
        assert!(!move_item(&mut v, 1, 1));
        assert!(!move_item(&mut v, 5, 0));
        assert!(!move_item(&mut v, 0, 3));
        assert_eq!(v, [1, 2, 3]);
    }
}
