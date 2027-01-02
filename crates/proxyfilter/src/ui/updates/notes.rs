//! Release notes as the update window shows them: the language of the
//! interface, and plain Markdown with nothing to fetch or follow.
//!
//! The published notes carry one language as ordinary text and others folded in
//! `<details>` blocks named by their `<summary>`.

#[derive(Clone, Copy, PartialEq, Eq)]
enum Language {
    Chinese,
    English,
}

fn is_han(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{9fff}')
}

/// The closing line GitHub adds, which only links the comparison.
fn is_comparison_link(line: &str) -> bool {
    line.contains("/compare/")
}

fn language_of(text: &str) -> Language {
    let han = text.chars().filter(|c| is_han(*c)).take(8).count();
    if han == 8 {
        Language::Chinese
    } else {
        Language::English
    }
}

/// Where `tag` starts, whatever its case.
fn find_tag(text: &str, tag: &str) -> Option<usize> {
    text.as_bytes()
        .windows(tag.len())
        .position(|window| window.eq_ignore_ascii_case(tag.as_bytes()))
}

/// The folded blocks with their summaries, and everything outside them.
fn split(body: &str) -> (Vec<(String, String)>, String) {
    let mut folded = Vec::new();
    let mut outside = String::new();
    let mut rest = body;
    while let Some(open) = find_tag(rest, "<details") {
        outside.push_str(&rest[..open]);
        let after = &rest[open..];
        let inner = after.find('>').map_or("", |end| &after[end + 1..]);
        // A block the length limit cut off runs to the end.
        let close = find_tag(inner, "</details>");
        let mut block = &inner[..close.unwrap_or(inner.len())];
        rest = close.map_or("", |end| &inner[end + "</details>".len()..]);
        let mut summary = "";
        if let Some(start) = find_tag(block, "<summary>") {
            if let Some(end) = find_tag(block, "</summary>").filter(|end| *end > start) {
                summary = &block[start + "<summary>".len()..end];
                block = &block[end + "</summary>".len()..];
            }
        }
        folded.push((summary.to_owned(), block.to_owned()));
    }
    outside.push_str(rest);
    (folded, outside)
}

fn choose(body: &str, want: Language) -> String {
    let (folded, outside) = split(body);
    let named = folded.iter().find(|(summary, _)| {
        // A Chinese block is named in Chinese.
        let chinese = summary.chars().any(is_han);
        let english = summary.to_ascii_lowercase().contains("english");
        match want {
            Language::Chinese => chinese,
            Language::English => english,
        }
    });
    if let Some((_, block)) = named {
        return block.clone();
    }
    // The text outside, unless it holds no more than a trailing link.
    let main = outside
        .lines()
        .any(|line| !line.trim().is_empty() && !is_comparison_link(line));
    match folded.into_iter().next() {
        Some((_, block)) if !main || language_of(&outside) != want => {
            // Nothing folded is in the wanted language either: keep the main text.
            if main && language_of(&block) != want {
                outside
            } else {
                block
            }
        }
        _ => outside,
    }
}

/// The length of the code span `text` starts with, or of its backticks alone
/// when nothing closes them.
fn code_span(text: &str) -> usize {
    let ticks = text.len() - text.trim_start_matches('`').len();
    let mut at = ticks;
    while let Some(next) = text[at..].find('`') {
        let start = at + next;
        let run = text[start..].len() - text[start..].trim_start_matches('`').len();
        at = start + run;
        if run == ticks {
            return at;
        }
    }
    ticks
}

/// Whether the line opens or closes a fenced code block.
fn fence(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with("```") || line.starts_with("~~~")
}

/// Markdown links become their words, images their description, and HTML tags
/// outside code disappear.
fn inline(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(at) = rest.find(['`', '[', '<']) {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        if tail.starts_with('`') {
            let (code, after) = tail.split_at(code_span(tail));
            out.push_str(code);
            rest = after;
            continue;
        }
        if let Some(inside) = tail.strip_prefix('<') {
            let tag = inside.starts_with(|c: char| c.is_ascii_alphabetic() || c == '/' || c == '!');
            match inside.find('>').filter(|_| tag) {
                Some(end) => {
                    // `<https://…>` is an address, not a tag.
                    if inside[..end].starts_with("http") {
                        out.push_str(&inside[..end]);
                    }
                    rest = &inside[end + 1..];
                }
                None => {
                    out.push('<');
                    rest = inside;
                }
            }
            continue;
        }
        let link = tail.find("](").and_then(|middle| {
            let end = tail[middle + 2..].find(')')?;
            Some((&tail[1..middle], &tail[middle + 2 + end + 1..]))
        });
        match link.filter(|(words, _)| !words.contains('[')) {
            Some((words, after)) => {
                if out.ends_with('!') {
                    out.pop();
                }
                out.push_str(words);
                rest = after;
            }
            None => {
                out.push('[');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn heading_level(line: &str) -> Option<usize> {
    let level = line.bytes().take_while(|b| *b == b'#').count();
    (level > 0 && line[level..].starts_with(' ')).then_some(level)
}

fn table_rule(line: &str) -> bool {
    line.starts_with('|') && line.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '))
}

/// The notes to show: one language, without the download lists (the program
/// picks the file itself) and without the headings that leaves empty.
pub(super) fn readable(body: &str, chinese: bool) -> String {
    let want = if chinese {
        Language::Chinese
    } else {
        Language::English
    };
    let section = choose(body, want).replace("\r\n", "\n");
    let lines: Vec<&str> = section
        .lines()
        .filter(|line| !line.contains("/releases/download/") && !is_comparison_link(line))
        .collect();
    let mut kept: Vec<String> = Vec::with_capacity(lines.len());
    let mut index = 0;
    let mut fenced = false;
    while index < lines.len() {
        let line = lines[index];
        if fenced || fence(line) {
            fenced ^= fence(line);
            kept.push(line.trim_end().to_owned());
            index += 1;
            continue;
        }
        // A table whose rows were all download links is only its head.
        if line.starts_with('|')
            && lines.get(index + 1).is_some_and(|next| table_rule(next))
            && !lines.get(index + 2).is_some_and(|row| row.starts_with('|'))
        {
            index += 2;
            continue;
        }
        kept.push(inline(line).trim_end().to_owned());
        index += 1;
    }
    // From the end, so that a heading over only empty headings goes too.
    let mut out: Vec<String> = Vec::with_capacity(kept.len());
    let mut below: Option<usize> = None;
    let mut content = false;
    for line in kept.into_iter().rev() {
        match heading_level(&line) {
            Some(level) => {
                // Empty when nothing but headings of its own depth or higher follow.
                if !content && below.is_none_or(|next| next <= level) {
                    continue;
                }
                below = Some(level);
                content = false;
            }
            None if !line.is_empty() => content = true,
            None => {}
        }
        if !(line.is_empty() && out.last().is_none_or(String::is_empty)) {
            out.push(line);
        }
    }
    while out.last().is_some_and(String::is_empty) {
        out.pop();
    }
    out.reverse();
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::readable;

    const NOTES: &str = "<details>\r\n<summary><img src=\"https://example.invalid/us.png\" alt=\"US\" /> English</summary>\r\n\r\n## App 0.02\r\n\r\nA much better Rules page.\r\n\r\n### Which file to take\r\n\r\n| Your computer | Download |\r\n| --- | --- |\r\n| Windows | [setup.exe](https://github.com/o/r/releases/download/v0.02/setup.exe) |\r\n\r\n### Before you install\r\n\r\n- The packages are [unsigned](https://example.invalid/a).\r\n\r\n</details>\r\n\r\n## App 0.02\r\n\r\n这一版改进了分流规则页和核心引擎。\r\n\r\n### 一般下载哪个\r\n\r\n| 你的电脑 | 下载 |\r\n| --- | --- |\r\n| Windows | [setup.exe](https://github.com/o/r/releases/download/v0.02/setup.exe) |\r\n\r\n### 安装前请看\r\n\r\n- 安装包没有签名。\r\n\r\n**Full Changelog**: https://github.com/o/r/compare/v0.01...v0.02\r\n";

    #[test]
    fn each_interface_language_gets_its_own_text() {
        let chinese = readable(NOTES, true);
        assert_eq!(
            chinese,
            "## App 0.02\n\n这一版改进了分流规则页和核心引擎。\n\n### 安装前请看\n\n- 安装包没有签名。"
        );
        let english = readable(NOTES, false);
        assert_eq!(
            english,
            "## App 0.02\n\nA much better Rules page.\n\n### Before you install\n\n- The packages are unsigned."
        );
    }

    #[test]
    fn notes_in_one_language_are_shown_to_everyone() {
        for chinese in [true, false] {
            assert_eq!(
                readable("## Fixes\n\n- a < b now", chinese),
                "## Fixes\n\n- a < b now"
            );
        }
    }

    #[test]
    fn a_cut_off_block_and_markup_do_not_show() {
        let cut = "<details><summary>English</summary>\n\nHello ![logo](https://example.invalid/x.png) <br> there";
        assert_eq!(readable(cut, false), "Hello logo  there");
        assert_eq!(readable(cut, true), "Hello logo  there");
    }

    #[test]
    fn code_keeps_its_angle_brackets() {
        let body = "Use `--listen <port>` <b>now</b>, ``a ` <x>``.\n```\nVec<String>\n# <not a tag>\n```\nA lone ` <br>end";
        assert_eq!(
            readable(body, false),
            "Use `--listen <port>` now, ``a ` <x>``.\n```\nVec<String>\n# <not a tag>\n```\nA lone ` end"
        );
    }
}
