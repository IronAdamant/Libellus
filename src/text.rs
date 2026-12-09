//! Shortening text for an answer. A cut line tells less than no line, so
//! text is kept as whole lines, then whole sentences of the first line that
//! does not fit, and never ends inside a word. The caller says what was left
//! out and which call returns it.

/// The start of a text that fits, and how many characters were left out.
#[derive(Debug, PartialEq)]
pub struct Head {
    pub kept: String,
    /// Characters of the rest, leading and trailing space not counted.
    pub left: usize,
}

/// The longest start of `text` of at most `max` characters made of whole
/// lines, plus the whole sentences of the next line that fit. A sentence
/// ends at `.`, `!`, `?` or `;` followed by a space. Empty when not even the
/// first sentence fits.
pub fn head(text: &str, max: usize) -> Head {
    let text = text.trim();
    let mut end = 0;
    let mut count = 0;
    let mut start = 0;
    for raw in text.split_inclusive('\n') {
        let line = raw.trim_end_matches(['\n', '\r']);
        let sep = usize::from(end > 0);
        let n = line.chars().count();
        if count + sep + n <= max {
            end = start + line.len();
            count += sep + n;
            start += raw.len();
            continue;
        }
        for b in sentence_ends(line) {
            if count + sep + line[..b].chars().count() <= max {
                end = start + b;
            } else {
                break;
            }
        }
        break;
    }
    Head {
        kept: text[..end].trim_end().to_string(),
        left: text[end..].trim().chars().count(),
    }
}

/// Byte offsets just after each sentence's closing mark in `line`.
fn sentence_ends(line: &str) -> Vec<usize> {
    let mut out = Vec::new();
    let mut prev: Option<(usize, char)> = None;
    for (i, c) in line.char_indices() {
        if let Some((p, pc)) = prev {
            if matches!(pc, '.' | '!' | '?' | ';') && c.is_whitespace() {
                out.push(p + pc.len_utf8());
            }
        }
        prev = Some((i, c));
    }
    out
}

/// One line from text with line breaks: the lines joined by spaces.
pub fn one_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// At most `max` characters of `s` and `...` when cut, cut at a space when
/// the limit falls inside a word and a space lies in the second half. Used
/// to echo a value back in an error; the caller already has the whole value.
pub fn clip(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let t: String = s.chars().take(max).collect();
    let inside_word = s.chars().nth(max).is_some_and(|c| !c.is_whitespace());
    let t = match t.rfind(char::is_whitespace) {
        Some(i) if inside_word && t[..i].chars().count() >= max / 2 => &t[..i],
        _ => t.as_str(),
    };
    format!("{}...", t.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_lines_then_whole_sentences() {
        let body = "First line.\nSecond line is here. It has two sentences.\nThird.";
        assert_eq!(
            head(body, 100),
            Head {
                kept: body.to_string(),
                left: 0
            }
        );
        // Room for the first line and the first sentence of the second.
        let h = head(body, 35);
        assert_eq!(h.kept, "First line.\nSecond line is here.");
        assert_eq!(h.left, "It has two sentences.\nThird.".chars().count());
        // Not even one sentence of the first line: nothing, never a part.
        let h = head("A very long sentence without a stop", 10);
        assert_eq!(h.kept, "");
        assert_eq!(h.left, 35);
        // A decimal point is not a sentence end.
        let h = head("Version 1.4.1 fixed it. Then more text follows here.", 30);
        assert_eq!(h.kept, "Version 1.4.1 fixed it.");
    }

    #[test]
    fn clip_stops_at_a_word() {
        assert_eq!(clip("short", 10), "short");
        assert_eq!(
            clip("the owner noted Vigil needs review", 20),
            "the owner noted..."
        );
        assert_eq!(clip("abcdefghijklmnop", 5), "abcde...");
        assert_eq!(clip("ab cdefghijklmnop", 10), "ab cdefghi...");
        assert_eq!(clip("one two three", 7), "one two...");
    }

    #[test]
    fn one_line_joins() {
        assert_eq!(one_line("a\n\n  b \r\nc"), "a b c");
    }
}
