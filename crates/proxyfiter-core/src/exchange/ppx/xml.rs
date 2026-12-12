use anyhow::{ensure, Context, Result};
use roxmltree::Node;

pub(super) fn container(parent: Node<'_, '_>, attrs: &[&str], children: &[&str]) -> Result<()> {
    ensure!(
        parent.tag_name().namespace().is_none()
            && parent
                .attributes()
                .all(|a| a.namespace().is_none() && attrs.contains(&a.name())),
        "PPX 含不支持的属性或命名空间"
    );
    for child in parent.children() {
        ensure!(
            child.is_comment()
                || child.is_text() && child.text().is_none_or(|s| s.trim().is_empty())
                || child.is_element()
                    && child.tag_name().namespace().is_none()
                    && children.contains(&child.tag_name().name()),
            "PPX 含未支持的字段、选项或认证信息"
        );
    }
    Ok(())
}

pub(super) fn optional<'a, 'input>(
    parent: Node<'a, 'input>,
    tag: &str,
) -> Result<Option<Node<'a, 'input>>> {
    let mut nodes = parent.children().filter(|child| child.has_tag_name(tag));
    let first = nodes.next();
    ensure!(nodes.next().is_none(), "PPX {tag} 字段重复");
    Ok(first)
}

pub(super) fn required<'a, 'input>(
    parent: Node<'a, 'input>,
    tag: &str,
) -> Result<Node<'a, 'input>> {
    optional(parent, tag)?.with_context(|| format!("PPX 缺少 {tag}"))
}

pub(super) fn scalar<'a>(value: Node<'a, '_>) -> Result<&'a str> {
    // text() returns only the first child. Ignore no hidden element or split value.
    ensure!(
        value.children().all(|n| n.is_text()) && value.children().count() <= 1,
        "PPX 值包含嵌套元素或截断文本"
    );
    Ok(value.text().unwrap_or_default().trim())
}

pub(super) fn field(parent: Node<'_, '_>, tag: &str) -> Result<Option<String>> {
    optional(parent, tag)?
        .map(|elem| {
            ensure!(elem.attributes().len() == 0, "PPX {tag} 含未知属性");
            let value = scalar(elem)?;
            ensure!(!value.is_empty(), "PPX {tag} 不能为空");
            Ok(value.to_string())
        })
        .transpose()
}
