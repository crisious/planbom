//! Stage 5 O10: a small XML element tree reader for BCF files.
//!
//! It keeps local names (a `bcf:` prefix is dropped), reads `<a/>`, CDATA,
//! comments, the five named entities and numeric character references
//! (`&#48176;`, `&#x41;`). A DOCTYPE is skipped and its entities are never
//! expanded: an unknown `&name;` stays as written. File text is data only.
//! Nesting is limited to [`MAX_DEPTH`] and the element count to [`MAX_NODES`].

/// How deep elements may nest.
pub const MAX_DEPTH: usize = 64;
/// How many elements one document may hold.
pub const MAX_NODES: usize = 200_000;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct XNode {
    /// The local name, without a namespace prefix.
    pub name: String,
    /// Attributes by local name, in file order.
    pub attrs: Vec<(String, String)>,
    pub children: Vec<XNode>,
    /// The text directly inside the element (CDATA included), as written.
    pub text: String,
}

impl XNode {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
    pub fn child(&self, name: &str) -> Option<&XNode> {
        self.children.iter().find(|c| c.name == name)
    }
    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a XNode> + 'a {
        self.children.iter().filter(move |c| c.name == name)
    }
    /// The trimmed text of the first child `name`, or empty.
    pub fn text_of(&self, name: &str) -> String {
        self.child(name).map(|c| c.text.trim().to_string()).unwrap_or_default()
    }
    /// Follow a path of child names.
    pub fn path(&self, names: &[&str]) -> Option<&XNode> {
        names.iter().try_fold(self, |n, k| n.child(k))
    }
}

fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

/// Replace the named entities and character references. Nothing else is expanded.
pub fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        // 5A-3: looked for in the first 12 bytes; `;` is one byte, so the
        // byte search never cuts a character in two (a `&` before Hangul did)
        let Some(end) = rest.as_bytes()[..rest.len().min(12)].iter().position(|&b| b == b';') else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let name = &rest[1..end];
        let ch = match name {
            "lt" => Some('<'),
            "gt" => Some('>'),
            "amp" => Some('&'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ if name.starts_with("#x") || name.starts_with("#X") => u32::from_str_radix(&name[2..], 16).ok().map(|c| char::from_u32(c).unwrap_or('\u{FFFD}')),
            _ if name.starts_with('#') => name[1..].parse::<u32>().ok().map(|c| char::from_u32(c).unwrap_or('\u{FFFD}')),
            _ => None,
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            // an entity of a DOCTYPE or a typo: kept as written, never expanded
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn parse_attrs(head: &str) -> Result<Vec<(String, String)>, String> {
    let mut out = vec![];
    let mut rest = head.trim();
    while !rest.is_empty() {
        let eq = rest.find('=').ok_or_else(|| "속성에 = 없음".to_string())?;
        let key = rest[..eq].trim();
        let after = rest[eq + 1..].trim_start();
        let q = after.chars().next().filter(|c| *c == '"' || *c == '\'').ok_or_else(|| "속성 값에 따옴표 없음".to_string())?;
        let end = after[1..].find(q).ok_or_else(|| "속성 값이 닫히지 않음".to_string())?;
        if !key.starts_with("xmlns") {
            out.push((local(key).to_string(), unescape(&after[1..1 + end])));
        }
        rest = after[end + 2..].trim_start();
    }
    Ok(out)
}

/// Read one XML document into its root element.
pub fn parse(s: &str) -> Result<XNode, String> {
    let s = s.strip_prefix('\u{FEFF}').unwrap_or(s);
    let mut stack: Vec<XNode> = vec![XNode::default()];
    let mut nodes = 0usize;
    let mut i = 0usize;
    let b = s.as_bytes();
    while i < b.len() {
        if b[i] != b'<' {
            let j = s[i..].find('<').map_or(s.len(), |k| i + k);
            let top = stack.last_mut().unwrap();
            top.text.push_str(&unescape(&s[i..j]));
            i = j;
            continue;
        }
        let rest = &s[i..];
        if rest.starts_with("<!--") {
            i += rest.find("-->").ok_or("주석이 닫히지 않음")? + 3;
        } else if rest.starts_with("<![CDATA[") {
            let end = rest.find("]]>").ok_or("CDATA가 닫히지 않음")?;
            stack.last_mut().unwrap().text.push_str(&rest[9..end]);
            i += end + 3;
        } else if rest.starts_with("<?") {
            i += rest.find("?>").ok_or("처리 지시가 닫히지 않음")? + 2;
        } else if rest.starts_with("<!") {
            // DOCTYPE, with an internal subset in [...]: skipped, nothing in it is used
            let open = rest.find('[');
            let gt = rest.find('>').ok_or("DOCTYPE이 닫히지 않음")?;
            i += match open {
                Some(o) if o < gt => rest.find("]>").or_else(|| rest.find("] >")).ok_or("DOCTYPE이 닫히지 않음")? + 2,
                _ => gt + 1,
            };
        } else if rest.starts_with("</") {
            let gt = rest.find('>').ok_or("닫는 태그가 닫히지 않음")?;
            let name = local(rest[2..gt].trim());
            if stack.len() < 2 || stack.last().unwrap().name != name {
                return Err(format!("닫는 태그 {name}이 맞지 않음"));
            }
            let done = stack.pop().unwrap();
            stack.last_mut().unwrap().children.push(done);
            i += gt + 1;
        } else {
            // a start tag; '>' inside a quoted value does not end it
            let mut q: Option<u8> = None;
            let mut gt = None;
            for (k, &c) in rest.as_bytes().iter().enumerate().skip(1) {
                match (q, c) {
                    (None, b'"' | b'\'') => q = Some(c),
                    (Some(x), _) if x == c => q = None,
                    (None, b'>') => {
                        gt = Some(k);
                        break;
                    }
                    _ => {}
                }
            }
            let gt = gt.ok_or("태그가 닫히지 않음")?;
            let inner = &rest[1..gt];
            let (inner, empty) = match inner.strip_suffix('/') {
                Some(x) => (x, true),
                None => (inner, false),
            };
            let name_end = inner.find(|c: char| c.is_whitespace()).unwrap_or(inner.len());
            let name = local(&inner[..name_end]).to_string();
            if name.is_empty() {
                return Err("이름 없는 태그".into());
            }
            nodes += 1;
            if nodes > MAX_NODES {
                return Err(format!("요소가 {MAX_NODES}개를 넘음"));
            }
            let node = XNode { name, attrs: parse_attrs(&inner[name_end..])?, ..Default::default() };
            if empty {
                stack.last_mut().unwrap().children.push(node);
            } else {
                if stack.len() > MAX_DEPTH {
                    return Err(format!("요소가 {MAX_DEPTH}단보다 깊음"));
                }
                stack.push(node);
            }
            i += gt + 1;
        }
    }
    if stack.len() != 1 {
        return Err(format!("{}이 닫히지 않음", stack.last().unwrap().name));
    }
    let mut top = stack.pop().unwrap();
    if top.children.len() != 1 {
        return Err(format!("최상위 요소가 {}개", top.children.len()));
    }
    Ok(top.children.pop().unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn o10_reads_prefixes_empty_tags_cdata_references_and_comments() {
        let x = parse("\u{FEFF}<?xml version=\"1.0\"?><!-- a --><bcf:Markup xmlns:bcf=\"u\"><Topic Guid='g' bcf:TopicType=\"a&amp;b\"><Title>&#48176;&#44288; &#x41;</Title><Comment /><Description><![CDATA[<b>굵게</b>]]></Description></Topic></bcf:Markup>").unwrap();
        assert_eq!(x.name, "Markup");
        let t = x.child("Topic").unwrap();
        assert_eq!((t.attr("Guid"), t.attr("TopicType")), (Some("g"), Some("a&b")));
        assert_eq!(t.text_of("Title"), "배관 A");
        assert_eq!(t.text_of("Comment"), "");
        assert_eq!(t.text_of("Description"), "<b>굵게</b>");
    }

    #[test]
    fn o10_entities_of_a_doctype_are_not_expanded() {
        let x = parse("<!DOCTYPE m [<!ENTITY e \"EXPANDED\"><!ENTITY f SYSTEM \"file:///c:/x\">]><m>&e;&f;&lt;</m>").unwrap();
        assert_eq!(x.text, "&e;&f;<");
        assert!(!x.text.contains("EXPANDED"));
    }

    #[test]
    fn o10_limits_depth_and_broken_files() {
        let deep = |n: usize| format!("{}{}", "<a>".repeat(n), "</a>".repeat(n));
        assert!(parse(&deep(MAX_DEPTH)).is_ok());
        assert!(parse(&deep(MAX_DEPTH + 1)).unwrap_err().contains("깊음"));
        assert!(parse("<a><b></a>").is_err());
        assert!(parse("<a>").is_err());
        assert!(parse("<a/><b/>").is_err());
        assert!(parse(&"<a/>".repeat(3)).is_err());
        let many = format!("<r>{}</r>", "<c/>".repeat(MAX_NODES));
        assert!(parse(&many).unwrap_err().contains("넘음"));
    }
}
