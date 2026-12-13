//! Safe, re-translatable diagnostics. User data never enters these catalogs.
crate::i18n::catalog! {
    node(n, reason) = "Proxy {n}: {reason}", "第 {n} 个节点：{reason}";
    rule(n, reason) = "Rule {n}: {reason}", "第 {n} 条规则：{reason}";
    binding(n, reason) = "Binding {n}: {reason}", "第 {n} 项网卡绑定：{reason}";
    default_action(reason) = "Default action: {reason}", "默认动作：{reason}";
    unclassified = "The operation failed. Check your settings and try again.", "操作未完成，请检查设置后重试。";
    permission = "Access denied. Check permissions and try again.", "访问被拒绝，请检查权限后重试。";
    in_use = "The local port is in use. Choose another port or close the other listener.", "本机端口已被占用，请更换端口或关闭占用它的程序。";
    unavailable = "The requested local address is not available.", "指定的本机地址不可用。";
    not_found = "A required file or folder was not found.", "找不到需要的文件或目录。";
    space = "There is not enough free space to complete the write.", "磁盘空间不足，无法完成写入。";
    read_only = "The destination is read-only. Choose a writable folder.", "目标为只读，请选择可写入的目录。";
    timeout = "The operation timed out. Try again later.", "操作超时，请稍后重试。";
    corrupt = "This file is empty, damaged or in the wrong format. Check the file and its backup.", "文件为空、已损坏或格式不正确，请检查文件和备份。";
}
