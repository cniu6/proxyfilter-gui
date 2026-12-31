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

/// 可以落下的行铺一层浅主色。线由 [`drop_zones`] 画。
pub fn drop_style(style: StyleRefinement, from: usize, to: usize, cx: &App) -> StyleRefinement {
    if from == to {
        style
    } else {
        style.bg(cx.theme().primary.opacity(0.10))
    }
}

/// 落点线画在行的哪条边。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Line {
    Above,
    Below,
}

/// 落点线的粗细。
const DROP_LINE: Pixels = px(3.);

fn line_zone<T: 'static>(line: impl Fn(&T) -> Option<Line> + 'static) -> Div {
    div()
        .absolute()
        .left_0()
        .right_0()
        .drag_over::<T>(move |style, dragged, _, cx| {
            let style = match line(dragged) {
                Some(Line::Above) => style.border_t(DROP_LINE),
                Some(Line::Below) => style.border_b(DROP_LINE),
                None => return style,
            };
            style.border_color(cx.theme().primary)
        })
}

/// 落点规则，所有列表一致：拖到哪一行，就插到那一行的下面，线画在它的底边。
/// 只有第一行的上半例外：线画在顶边，落到最前面，否则拖不到第一位。
/// `line` 说拖着的东西在这一行画不画线；`on_top` 只接第一行上半的松手，
/// 其余的松手由行自己的 `on_drop` 处理。
pub fn drop_zones<T: 'static>(
    row: Stateful<Div>,
    first: bool,
    line: impl Fn(&T) -> Option<Line> + Clone + 'static,
    on_top: impl Fn(&T, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let row = row.relative();
    if !first {
        return row.child(line_zone(line).top_0().bottom_0());
    }
    let top = line.clone();
    row.child(line_zone(line).bottom_0().h(relative(0.5)))
        .child(
            line_zone::<T>(move |dragged| top(dragged).map(|_| Line::Above))
                .top_0()
                .h(relative(0.5))
                .on_drop::<T>(on_top),
        )
}

/// 落到第 `gap` 个空位（0 是最前，`i + 1` 是第 `i` 项下面）之后，
/// 原来在 `from` 的那一项排第几。
pub fn landing(from: usize, gap: usize) -> usize {
    if gap > from {
        gap - 1
    } else {
        gap
    }
}

/// 把 `marked` 选中的项按原顺序收成一块，放进原列表的第 `gap` 个空位。
/// 顺序没变返回 `false`。
pub fn move_into_gap<T>(list: &mut Vec<T>, marked: impl Fn(&T) -> bool, gap: usize) -> bool {
    let gap = gap.min(list.len());
    let at = list[..gap].iter().filter(|x| !marked(x)).count();
    let was: Vec<usize> = (0..list.len()).filter(|&i| marked(&list[i])).collect();
    if was.iter().copied().eq(at..at + was.len()) {
        return false;
    }
    let (block, mut kept): (Vec<T>, Vec<T>) = list.drain(..).partition(|x| marked(x));
    kept.splice(at..at, block);
    *list = kept;
    true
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

/// 批量拖动时预览里最多列几行，其余只报条数。
pub const PREVIEW_ROWS: usize = 10;

/// 预览底部“还有几条”那一行；没有剩下的就不画。
pub fn preview_rest(total: usize, cx: &App) -> Option<Div> {
    let rest = total.saturating_sub(PREVIEW_ROWS);
    (rest > 0).then(|| {
        div()
            .px_2()
            .py_1()
            .text_size(crate::ui::tokens::CAPTION)
            .text_color(cx.theme().muted_foreground)
            .child(crate::i18n::common::tooltip_more(rest))
    })
}

/// 按名称列出的拖动预览：一起移动的每一项一行。
pub fn preview_names(names: &[String], cx: &App) -> Div {
    preview_frame(cx).child(
        v_flex()
            .children(names.iter().take(PREVIEW_ROWS).map(|name| {
                h_flex()
                    .min_w(px(160.))
                    .h(px(30.))
                    .px_2()
                    .gap_2()
                    .items_center()
                    .text_size(crate::ui::tokens::BODY)
                    .text_color(cx.theme().foreground)
                    .child(grip(cx))
                    .child(name.clone())
            }))
            .children(preview_rest(names.len(), cx)),
    )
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
    let on_move = std::rc::Rc::new(on_move);
    let drop = move |this: &mut V, dragged: &DragItem, gap: usize, cx: &mut Context<V>| {
        let to = landing(dragged.from, gap);
        if dragged.scope == scope && dragged.from != to {
            on_move(this, dragged.from, to, cx);
        }
    };
    let drop = std::rc::Rc::new(drop);
    let top = drop.clone();
    let el = el
        .on_drag(item, |drag, _, _, cx| {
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
            drop(this, dragged, at + 1, cx);
        }));
    drop_zones::<DragItem>(
        el,
        at == 0,
        move |dragged| (dragged.scope == scope && dragged.from != at).then_some(Line::Below),
        cx.listener(move |this, dragged: &DragItem, _, cx| top(this, dragged, 0, cx)),
    )
}

#[cfg(test)]
mod tests {
    use super::{landing, move_into_gap, move_item, step_key, Step};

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

    #[test]
    fn a_drop_lands_below_the_row_it_was_let_go_on() {
        let mut v = vec!['a', 'b', 'c', 'd'];
        // Up: "d" onto "a" stands below it, not above.
        assert_eq!(landing(3, 1), 1);
        // Down: "a" onto "c" stands below it.
        assert_eq!(landing(0, 3), 2);
        assert!(move_into_gap(&mut v, |x| *x == 'd', 1));
        assert_eq!(v, ['a', 'd', 'b', 'c']);
        assert!(move_into_gap(&mut v, |x| *x == 'a' || *x == 'b', 4));
        assert_eq!(v, ['d', 'c', 'a', 'b']);
        // Already there: nothing changes.
        assert!(!move_into_gap(&mut v, |x| *x == 'a' || *x == 'b', 2));
        assert!(!move_into_gap(&mut v, |x| *x == 'd', 0));
    }
}
