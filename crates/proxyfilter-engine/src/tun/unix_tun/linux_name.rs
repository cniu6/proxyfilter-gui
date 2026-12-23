//! The adapter name setting is free text (Windows shows it as is); a Linux
//! interface name is not.

/// `IFNAMSIZ` without the terminating NUL.
const LIMIT: usize = 15;

/// What the kernel accepts for `wanted`: up to 15 bytes without white space,
/// `/`, `:` or `%` (a `%d` would be replaced by a number). A name with nothing
/// usable left, such as one in Chinese, becomes the default.
pub(super) fn kernel_name(wanted: &str) -> String {
    let mut name = String::with_capacity(LIMIT);
    for c in wanted.trim().chars() {
        if name.len() == LIMIT {
            break;
        }
        if c.is_ascii_graphic() && !matches!(c, '/' | ':' | '%') {
            name.push(c);
        } else if !name.ends_with('-') {
            name.push('-');
        }
    }
    let name = name.trim_matches('-');
    // A leading dash would read as an option to `ip`; "." and ".." are refused.
    if name.trim_matches('.').is_empty() {
        "ProxyFilter-TUN".to_owned()
    } else {
        name.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::kernel_name;

    #[test]
    fn any_configured_name_becomes_one_the_kernel_accepts() {
        for (wanted, expected) in [
            ("ProxyFilter-TUN", "ProxyFilter-TUN"),
            ("ProxyFilter-TUN-01", "ProxyFilter-TUN"),
            ("my tun", "my-tun"),
            ("a/b:c", "a-b-c"),
            ("tun%d", "tun-d"),
            ("虚拟网卡一二", "ProxyFilter-TUN"),
            ("网卡 pf0", "pf0"),
            ("-pf0", "pf0"),
            ("..", "ProxyFilter-TUN"),
        ] {
            assert_eq!(kernel_name(wanted), expected, "{wanted}");
        }
    }
}
