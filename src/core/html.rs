//! Converts the small HTML subset used in catalog descriptions into Pango
//! markup (for GTK labels) or plain text (for summaries).

/// Converts HTML to Pango markup. Unknown tags are dropped, text is escaped.
pub fn to_pango(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut open: Vec<&'static str> = Vec::new();
    let mut list_depth = 0usize;
    for token in tokenize(input) {
        match token {
            Token::Text(text) => out.push_str(&escape(&collapse_spaces(&decode_entities(text)))),
            Token::Tag {
                name,
                closing,
                attrs,
            } => match (name.as_str(), closing) {
                ("p" | "div", false) => paragraph_break(&mut out),
                ("p" | "div", true) => paragraph_break(&mut out),
                ("br", _) => out.push('\n'),
                ("h1" | "h2" | "h3" | "h4" | "h5" | "h6", false) => {
                    paragraph_break(&mut out);
                    out.push_str("<b>");
                    open.push("b");
                }
                ("h1" | "h2" | "h3" | "h4" | "h5" | "h6", true) => {
                    close(&mut out, &mut open, "b");
                    out.push('\n');
                }
                ("ul" | "ol", false) => {
                    list_depth += 1;
                    if !out.is_empty() && !out.ends_with('\n') {
                        out.push('\n');
                    }
                }
                ("ul" | "ol", true) => {
                    list_depth = list_depth.saturating_sub(1);
                    paragraph_break(&mut out);
                }
                ("li", false) => {
                    if !out.is_empty() && !out.ends_with('\n') {
                        out.push('\n');
                    }
                    out.push_str(&"  ".repeat(list_depth.saturating_sub(1)));
                    out.push_str("• ");
                }
                ("b" | "strong", false) => open_tag(&mut out, &mut open, "b"),
                ("i" | "em", false) => open_tag(&mut out, &mut open, "i"),
                ("code" | "tt" | "pre", false) => open_tag(&mut out, &mut open, "tt"),
                ("b" | "strong", true) => close(&mut out, &mut open, "b"),
                ("i" | "em", true) => close(&mut out, &mut open, "i"),
                ("code" | "tt" | "pre", true) => close(&mut out, &mut open, "tt"),
                ("a", false) => match attrs.iter().find(|(k, _)| k == "href") {
                    Some((_, href)) if href.starts_with("http") => {
                        out.push_str(&format!("<a href=\"{}\">", escape(href)));
                        open.push("a");
                    }
                    _ => {}
                },
                ("a", true) => close(&mut out, &mut open, "a"),
                _ => {}
            },
        }
    }
    while let Some(tag) = open.pop() {
        out.push_str(&format!("</{tag}>"));
    }
    tidy(&out)
}

/// Plain text, truncated on a word boundary to at most `max_chars`.
pub fn summary(input: &str, max_chars: usize) -> String {
    let mut text = String::new();
    for token in tokenize(input) {
        match token {
            Token::Text(t) => text.push_str(&decode_entities(t)),
            Token::Tag { .. } => text.push(' '),
        }
    }
    let text = collapse_spaces(&text).trim().to_owned();
    if text.chars().count() <= max_chars {
        return text;
    }
    let cut: String = text.chars().take(max_chars).collect();
    let cut = cut.rsplit_once(' ').map(|(head, _)| head).unwrap_or(&cut);
    format!("{}…", cut.trim_end_matches([',', ';', ':', '.', ' ']))
}

pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

enum Token<'a> {
    Text(&'a str),
    Tag {
        name: String,
        closing: bool,
        attrs: Vec<(String, String)>,
    },
}

fn tokenize(input: &str) -> Vec<Token<'_>> {
    let mut tokens = Vec::new();
    let mut rest = input;
    while !rest.is_empty() {
        match rest.find('<') {
            Some(0)
                if !rest[1..]
                    .starts_with(|c: char| c.is_ascii_alphabetic() || c == '/' || c == '!') =>
            {
                tokens.push(Token::Text(&rest[..1]));
                rest = &rest[1..];
            }
            Some(0) => match rest.find('>') {
                Some(end) => {
                    tokens.push(parse_tag(&rest[1..end]));
                    rest = &rest[end + 1..];
                }
                None => {
                    tokens.push(Token::Text(rest));
                    break;
                }
            },
            Some(start) => {
                tokens.push(Token::Text(&rest[..start]));
                rest = &rest[start..];
            }
            None => {
                tokens.push(Token::Text(rest));
                break;
            }
        }
    }
    tokens
}

fn parse_tag(body: &str) -> Token<'static> {
    let body = body.trim().trim_end_matches('/');
    let closing = body.starts_with('/');
    let body = body.trim_start_matches('/');
    let (name, attr_text) = body.split_once(char::is_whitespace).unwrap_or((body, ""));
    let mut attrs = Vec::new();
    let mut rest = attr_text.trim();
    while let Some(eq) = rest.find('=') {
        let key = rest[..eq].trim().to_ascii_lowercase();
        let value_part = rest[eq + 1..].trim_start();
        let (value, remaining) = match value_part.chars().next() {
            Some(q @ ('"' | '\'')) => {
                let inner = &value_part[1..];
                match inner.find(q) {
                    Some(end) => (&inner[..end], &inner[end + 1..]),
                    None => (inner, ""),
                }
            }
            _ => value_part
                .split_once(char::is_whitespace)
                .unwrap_or((value_part, "")),
        };
        attrs.push((key, decode_entities(value)));
        rest = remaining.trim_start();
    }
    Token::Tag {
        name: name.to_ascii_lowercase(),
        closing,
        attrs,
    }
}

fn decode_entities(text: &str) -> String {
    if !text.contains('&') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let tail = &rest[amp..];
        let decoded = tail.find(';').filter(|&end| end <= 10).and_then(|end| {
            let entity = &tail[1..end];
            let ch = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                    u32::from_str_radix(&entity[2..], 16)
                        .ok()
                        .and_then(char::from_u32)
                }
                _ if entity.starts_with('#') => entity[1..].parse().ok().and_then(char::from_u32),
                _ => None,
            };
            ch.map(|c| (c, end))
        });
        match decoded {
            Some((ch, end)) => {
                out.push(ch);
                rest = &tail[end + 1..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn collapse_spaces(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last_space = false;
    for ch in text.chars() {
        if ch.is_whitespace() {
            if !last_space {
                out.push(' ');
            }
            last_space = true;
        } else {
            out.push(ch);
            last_space = false;
        }
    }
    out
}

fn paragraph_break(out: &mut String) {
    let trimmed = out.trim_end_matches(' ').len();
    out.truncate(trimmed);
    if !out.is_empty() && !out.ends_with("\n\n") {
        out.push_str(if out.ends_with('\n') { "\n" } else { "\n\n" });
    }
}

fn open_tag(out: &mut String, open: &mut Vec<&'static str>, tag: &'static str) {
    out.push_str(&format!("<{tag}>"));
    open.push(tag);
}

/// Closes `tag` if it is open, closing anything nested inside it first.
fn close(out: &mut String, open: &mut Vec<&'static str>, tag: &'static str) {
    if !open.contains(&tag) {
        return;
    }
    while let Some(top) = open.pop() {
        out.push_str(&format!("</{top}>"));
        if top == tag {
            break;
        }
    }
}

fn tidy(text: &str) -> String {
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let mut out = String::new();
    let mut blank = 0;
    for line in lines {
        if line.is_empty() {
            blank += 1;
            continue;
        }
        if !out.is_empty() {
            out.push_str(if blank > 0 { "\n\n" } else { "\n" });
        }
        blank = 0;
        out.push_str(line);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_common_markup() {
        let got = to_pango(
            "<p>Hello <b>bold</b> &amp; <a href='https://x.org'>link</a></p><ul><li>one</li><li>two</li></ul>",
        );
        assert_eq!(
            got,
            "Hello <b>bold</b> &amp; <a href=\"https://x.org\">link</a>\n\n• one\n• two"
        );
    }

    #[test]
    fn escapes_and_balances() {
        assert_eq!(to_pango("a < b <i>open"), "a &lt; b <i>open</i>");
        assert_eq!(to_pango("<b><i>x</b>"), "<b><i>x</i></b>");
    }

    #[test]
    fn summarises() {
        assert_eq!(summary("<p>One two three four</p>", 12), "One two…");
        assert_eq!(summary("Short &amp; sweet", 50), "Short & sweet");
    }
}
