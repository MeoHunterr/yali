const MAX_AUTO_TITLE_CHARS: usize = 42;

pub fn is_default_chat_title(title: &str) -> bool {
    let trimmed = title.trim();
    trimmed.is_empty() || trimmed.eq_ignore_ascii_case("new chat")
}

/// Derives a clean, concise single-line title (`<= 42` chars, UTF-8 safe) from the first prompt.
pub fn summarize_title(prompt: &str) -> String {
    let candidate = prompt
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with("```") && !line.starts_with("~~~"))
        .unwrap_or_default();
    let stripped = strip_markdown_inline(strip_markdown_prefix(candidate));
    let collapsed: String = stripped
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if collapsed.is_empty() {
        return "New Chat".to_owned();
    }
    if collapsed.chars().count() <= MAX_AUTO_TITLE_CHARS {
        return collapsed;
    }
    let mut cut: String = collapsed.chars().take(MAX_AUTO_TITLE_CHARS - 1).collect();
    if let Some((prefix, _)) = cut.rsplit_once(' ')
        && prefix.chars().count() >= 18
    {
        cut = prefix.to_owned();
    }
    let trimmed = cut.trim_end_matches(|c: char| {
        c.is_whitespace() || matches!(c, ',' | ';' | ':' | '-' | '–' | '—')
    });
    let mut out = if trimmed.is_empty() {
        cut
    } else {
        trimmed.to_owned()
    };
    out.push('…');
    out
}

fn strip_markdown_prefix(mut line: &str) -> &str {
    loop {
        let next = line
            .trim_start()
            .trim_start_matches(['#', '>'])
            .trim_start();
        let next = next
            .strip_prefix("- ")
            .or_else(|| next.strip_prefix("* "))
            .or_else(|| next.strip_prefix("+ "))
            .or_else(|| strip_ordered_list_prefix(next))
            .unwrap_or(next);
        if next.len() == line.len() {
            return next;
        }
        line = next;
    }
}

fn strip_ordered_list_prefix(s: &str) -> Option<&str> {
    let digits = s.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 || digits > 4 {
        return None;
    }
    let rest = &s[digits..];
    rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") "))
}

fn strip_markdown_inline(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '[' => {
                if let Some((label, next_idx)) = parse_markdown_link(&chars, i) {
                    out.push_str(&label);
                    i = next_idx;
                    continue;
                }
                out.push('[');
            }
            '`' | '*' | '~' => {}
            '_' => {
                let prev_alnum = i > 0 && chars[i - 1].is_alphanumeric();
                let next_alnum = i + 1 < chars.len() && chars[i + 1].is_alphanumeric();
                if prev_alnum && next_alnum {
                    out.push('_');
                }
            }
            other => out.push(other),
        }
        i += 1;
    }
    out
}

fn parse_markdown_link(chars: &[char], start: usize) -> Option<(String, usize)> {
    let close_bracket = (start + 1..chars.len()).find(|&idx| chars[idx] == ']')?;
    if close_bracket + 1 >= chars.len() || chars[close_bracket + 1] != '(' {
        return None;
    }
    let close_paren = (close_bracket + 2..chars.len()).find(|&idx| chars[idx] == ')')?;
    let label: String = chars[start + 1..close_bracket].iter().collect();
    Some((label, close_paren + 1))
}
