//! STEP Part 21 text (ISO 10303-21), shared by the IFC writer and reader and by
//! the STEP part export: writing strings, reading them back, and splitting a file
//! into statements. Every other module goes through these functions so a string
//! is escaped and read the same way everywhere.
//!
//! A string is written between `'` with `'` doubled and `\` doubled. Characters
//! outside printable ASCII are written as `\X2\` with groups of 4 hex digits
//! (UTF-16) or `\X4\` with groups of 8 hex digits, each closed by `\X0\`.

use std::borrow::Cow;

/// The largest file read, in bytes.
pub const MAX_BYTES: usize = 512 << 20;
/// The most statements read from one file.
pub const MAX_STATEMENTS: usize = 20_000_000;
/// The deepest nesting of parentheses inside one statement.
pub const MAX_DEPTH: usize = 64;

/// The text of a STEP string without its outer quotes. Line breaks and other
/// control characters (U+0000 to U+001F, U+007F) are written as `\X\HH`, so a note of
/// several lines comes back in several lines (5A-1 review A2, rule O2 (1)).
pub fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    // An open `\X2\` (2) or `\X4\` (4) run.
    let mut run = 0u8;
    for c in s.chars() {
        let want = match c as u32 {
            0x20..=0x7e => 0,
            0x80..=0xffff => 2,
            0x10000.. => 4,
            _ => 0,
        };
        if want != run && run != 0 {
            out.push_str("\\X0\\");
        }
        if want != run && want != 0 {
            out.push_str(if want == 2 { "\\X2\\" } else { "\\X4\\" });
        }
        run = want;
        match c {
            '\'' => out.push_str("''"),
            '\\' => out.push_str("\\\\"),
            c if want == 2 => out.push_str(&format!("{:04X}", c as u32)),
            c if want == 4 => out.push_str(&format!("{:08X}", c as u32)),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => out.push_str(&format!("\\X\\{:02X}", c as u32)),
            c => out.push(c),
        }
    }
    if run != 0 {
        out.push_str("\\X0\\");
    }
    out
}

/// The text of a STEP string body (outer quotes already removed).
pub fn decode(s: &str) -> String {
    decode_counted(s).0
}

/// [`decode`] and the number of directives it did not read (`\S\`, `\P..\`,
/// broken `\X2\` runs and the like), which are kept as written.
pub fn decode_counted(s: &str) -> (String, usize) {
    if !s.contains(['\\', '\'']) {
        return (s.to_string(), 0);
    }
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut unknown = 0;
    let mut i = 0;
    // The code page `\S\` adds 128 in: ISO 8859-1 (`\PA\`) unless another is chosen.
    let mut page_a = true;
    // Hex digits from `at`, `n` of them, as one number.
    let hex = |at: usize, n: usize| -> Option<u32> {
        let t = s.get(at..at + n)?;
        if t.bytes().all(|c| c.is_ascii_hexdigit()) { u32::from_str_radix(t, 16).ok() } else { None }
    };
    while i < b.len() {
        match b[i] {
            b'\'' => {
                out.push('\'');
                i += if b.get(i + 1) == Some(&b'\'') { 2 } else { 1 };
            }
            b'\\' if b.get(i + 1) == Some(&b'\\') => {
                out.push('\\');
                i += 2;
            }
            b'\\' if s[i..].starts_with("\\X\\") => match hex(i + 3, 2) {
                Some(v) => {
                    out.push(char::from_u32(v).unwrap_or('\u{fffd}'));
                    i += 5;
                }
                None => {
                    unknown += 1;
                    out.push('\\');
                    i += 1;
                }
            },
            b'\\' if s[i..].starts_with("\\X2\\") || s[i..].starts_with("\\X4\\") => {
                let width = if b[i + 2] == b'2' { 4 } else { 8 };
                let Some(len) = s[i + 4..].find("\\X0\\") else {
                    unknown += 1;
                    out.push_str(&s[i..i + 4]);
                    i += 4;
                    continue;
                };
                let body = &s[i + 4..i + 4 + len];
                let units: Option<Vec<u32>> = (body.len() % width == 0)
                    .then(|| (0..body.len() / width).map(|k| hex(i + 4 + k * width, width)).collect())
                    .flatten();
                let Some(units) = units else {
                    unknown += 1;
                    out.push_str(&s[i..i + 4 + len + 4]);
                    i += 4 + len + 4;
                    continue;
                };
                if width == 4 {
                    let units: Vec<u16> = units.iter().map(|&u| u as u16).collect();
                    for c in char::decode_utf16(units) {
                        out.push(c.unwrap_or_else(|_| {
                            unknown += 1;
                            '\u{fffd}'
                        }));
                    }
                } else {
                    for u in units {
                        out.push(char::from_u32(u).unwrap_or_else(|| {
                            unknown += 1;
                            '\u{fffd}'
                        }));
                    }
                }
                i += 4 + len + 4;
            }
            // 5A-1 review B6: `\S\c` is c + 128 of ISO 8859-1, the default page `\PA\`
            b'\\' if page_a && s[i..].starts_with("\\S\\") && b.get(i + 3).is_some_and(|c| (0x20..=0x7e).contains(c)) => {
                out.push(char::from_u32(u32::from(b[i + 3]) + 128).unwrap_or('\u{fffd}'));
                i += 4;
            }
            b'\\' if s[i..].starts_with("\\PA\\") => {
                page_a = true;
                i += 4;
            }
            b'\\' => {
                // `\S\c` of another code page, `\PB\` to `\PI\` and a lone backslash:
                // kept as written, each counted once.
                if b.get(i + 1) == Some(&b'P') && b.get(i + 3) == Some(&b'\\') {
                    page_a = false;
                }
                unknown += 1;
                let n = if s[i..].starts_with("\\S\\") {
                    3 + s[i + 3..].chars().next().map_or(0, char::len_utf8)
                } else if b.get(i + 1) == Some(&b'P') && b.get(i + 3) == Some(&b'\\') && b[i + 2].is_ascii() {
                    4
                } else {
                    1
                };
                out.push_str(&s[i..i + n]);
                i += n;
            }
            _ => {
                let next = s[i..].find(['\\', '\'']).map_or(s.len(), |n| i + n);
                out.push_str(&s[i..next]);
                i = next;
            }
        }
    }
    (out, unknown)
}

/// A string, comment or statement still open at the end of the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Open {
    /// A `'` without its closing `'`, from this byte.
    Quote(usize),
    /// A `/*` without `*/`, from this byte.
    Comment(usize),
    /// Text after the last `;`, from this byte.
    Statement(usize),
}

/// The statements of a STEP text.
#[derive(Debug)]
pub struct Statements<'a> {
    pub rows: Vec<Cow<'a, str>>,
    /// What was still open at the end; a whole file has none.
    pub open: Option<Open>,
}

/// The statements of a STEP text: split at `;` outside strings ('...' with ''
/// inside), with `/* */` comments outside strings removed and line breaks dropped.
/// An unterminated last piece is kept as a row and reported in `open`.
pub fn statements(text: &str) -> Statements<'_> {
    // All delimiters are ASCII, so every cut is a UTF-8 boundary. Most
    // statements occupy one contiguous slice; join only across removals.
    let bytes = text.as_bytes();
    let mut rows = Vec::new();
    let mut joined = String::new();
    let (mut start, mut i, mut quoted) = (0, 0, None::<usize>);
    let mut comment = None;
    while i < bytes.len() {
        match bytes[i] {
            // Two consecutive quotes inside a string toggle twice, with
            // no intervening byte that could be taken as a delimiter.
            b'\'' => quoted = if quoted.is_some() { None } else { Some(i) },
            b'/' if quoted.is_none() && bytes.get(i + 1) == Some(&b'*') => {
                joined.push_str(&text[start..i]);
                let from = i;
                i += 2;
                while i < bytes.len() && !(bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/')) {
                    i += 1;
                }
                if i >= bytes.len() {
                    comment = Some(from);
                }
                i = (i + 2).min(bytes.len());
                start = i;
                continue;
            }
            b'\r' | b'\n' => {
                joined.push_str(&text[start..i]);
                start = i + 1;
            }
            b';' if quoted.is_none() => {
                let tail = &text[start..i];
                rows.push(if joined.is_empty() {
                    Cow::Borrowed(tail)
                } else {
                    joined.push_str(tail);
                    Cow::Owned(std::mem::take(&mut joined))
                });
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    let last = start;
    joined.push_str(&text[start.min(text.len())..]);
    let mut open = quoted.map(Open::Quote).or(comment.map(Open::Comment));
    if !joined.trim().is_empty() {
        open = open.or(Some(Open::Statement(last.min(text.len()))));
        rows.push(Cow::Owned(joined));
    }
    Statements { rows, open }
}

/// File text as a message shows it: control characters left out, at most 40
/// characters (5A-1 review B8; stage 5 decision 9, text in a file is only shown).
pub fn clip(s: &str) -> String {
    let mut chars = s.chars().filter(|c| !c.is_control());
    let mut out: String = chars.by_ref().take(40).collect();
    if chars.next().is_some() {
        out.push_str("...");
    }
    out
}

/// `NAME(why)` with the name and the inside clipped apart, so the reason survives.
pub fn clip_why(s: &str) -> String {
    match s.split_once('(') {
        Some((name, rest)) => format!("{}({})", clip(name), clip(rest.strip_suffix(')').unwrap_or(rest))),
        None => clip(s),
    }
}

/// The line (from 1) of byte `at`.
fn line_of(text: &str, at: usize) -> usize {
    text.as_bytes()[..at.min(text.len())].iter().filter(|&&c| c == b'\n').count() + 1
}

/// The deepest parenthesis nesting of a statement, outside strings.
fn depth(row: &str) -> usize {
    let (mut d, mut most, mut quoted) = (0usize, 0usize, false);
    for c in row.bytes() {
        match c {
            b'\'' => quoted = !quoted,
            b'(' if !quoted => {
                d += 1;
                most = most.max(d);
            }
            b')' if !quoted => d = d.saturating_sub(1),
            _ => {}
        }
    }
    most
}

/// The statements inside every `DATA` section of a whole STEP file. An empty,
/// cut-off or oversized file is an error that says why.
pub fn data(text: &str) -> Result<Vec<Cow<'_, str>>, String> {
    if text.trim().is_empty() {
        return Err("빈 파일입니다.".into());
    }
    if text.len() > MAX_BYTES {
        return Err(format!("파일이 너무 큽니다 ({} MB, 한도 {} MB).", text.len() >> 20, MAX_BYTES >> 20));
    }
    let split = statements(text);
    match split.open {
        Some(Open::Quote(at)) => return Err(format!("{}번째 줄에서 연 따옴표(')가 닫히지 않았습니다.", line_of(text, at))),
        Some(Open::Comment(at)) => return Err(format!("{}번째 줄에서 연 주석(/*)이 닫히지 않았습니다.", line_of(text, at))),
        Some(Open::Statement(at)) => {
            return Err(format!("{}번째 줄의 마지막 문장이 ;로 끝나지 않습니다. 파일이 잘린 것 같습니다.", line_of(text, at)))
        }
        None => {}
    }
    if split.rows.len() > MAX_STATEMENTS {
        return Err(format!("문장이 너무 많습니다 ({}개, 한도 {}개).", split.rows.len(), MAX_STATEMENTS));
    }
    let mut out = Vec::new();
    let (mut in_data, mut sections) = (false, 0);
    for row in split.rows {
        let t = row.trim();
        if !in_data {
            let head = t.get(..4).unwrap_or("");
            let rest = t.get(4..).unwrap_or("").trim_start();
            if head.eq_ignore_ascii_case("DATA") && (rest.is_empty() || rest.starts_with('(')) {
                in_data = true;
                sections += 1;
            }
            continue;
        }
        if t.eq_ignore_ascii_case("ENDSEC") {
            in_data = false;
            continue;
        }
        if depth(t) > MAX_DEPTH {
            let id = t.split('=').next().unwrap_or("").trim();
            return Err(format!("{} 문장의 괄호가 {MAX_DEPTH}단계보다 깊게 겹쳐 있습니다.", clip(id)));
        }
        out.push(row);
    }
    if sections == 0 {
        return Err("DATA 구역이 없습니다. STEP(IFC) 파일이 아닌 것 같습니다.".into());
    }
    if in_data {
        return Err("DATA 구역이 ENDSEC 없이 끝납니다. 파일이 잘린 것 같습니다.".into());
    }
    Ok(out)
}

/// The number of string directives [`decode`] does not read, over every string
/// of the statements.
pub fn unknown_directives<'a>(rows: impl IntoIterator<Item = &'a str>) -> usize {
    let mut n = 0;
    for row in rows {
        if !row.contains('\\') {
            continue;
        }
        let mut rest = row;
        while let Some(a) = rest.find('\'') {
            let body = &rest[a + 1..];
            // The closing quote is the first `'` not followed by another.
            let mut j = 0;
            let bb = body.as_bytes();
            while j < bb.len() {
                if bb[j] == b'\'' {
                    if bb.get(j + 1) == Some(&b'\'') {
                        j += 2;
                        continue;
                    }
                    break;
                }
                j += 1;
            }
            n += decode_counted(&body[..j.min(body.len())]).1;
            rest = body.get(j + 1..).unwrap_or("");
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn p21_encode_matches_the_rule_examples() {
        assert_eq!(encode("O'Brien \\ 타워"), "O''Brien \\\\ \\X2\\D0C0C6CC\\X0\\");
        assert_eq!(encode("Ø"), "\\X2\\00D8\\X0\\");
        assert_eq!(encode("😀"), "\\X4\\0001F600\\X0\\");
        assert_eq!(encode("기계실 1"), "\\X2\\AE30ACC4C2E4\\X0\\ 1");
        // rule O2 (1): control characters as \X\HH, not spaces (5A-1 review A2)
        assert_eq!(encode("a\nb\rc\t\u{7f}"), "a\\X\\0Ab\\X\\0Dc\\X\\09\\X\\7F");
        assert_eq!(decode(&encode("1행\n2행\r\n3")), "1행\n2행\r\n3");
        // One run per kind: BMP then astral then BMP.
        assert_eq!(encode("가😀나"), "\\X2\\AC00\\X0\\\\X4\\0001F600\\X0\\\\X2\\B098\\X0\\");
        assert_eq!(encode("plain"), "plain");
    }

    #[test]
    fn p21_decode_reads_what_encode_writes() {
        for s in ["O'Brien \\ 타워", "Ø", "😀", "가😀나", "기계실 1", "a''b", "\\X2\\", "", "100% 'q'"] {
            assert_eq!(decode_counted(&encode(s)), (s.to_string(), 0), "{s}");
        }
        assert_eq!(decode("\\X\\C9t\\X\\E9"), "Été");
        // Surrogate pair inside \X2\.
        assert_eq!(decode("\\X2\\D83DDE00\\X0\\"), "😀");
        assert_eq!(decode("\\X2\\AE30ACC4C2E4\\X0\\ 1"), "기계실 1");
        // UTF-8 written as is by other tools passes through.
        assert_eq!(decode("기계실"), "기계실");
    }

    #[test]
    fn p21_decode_counts_and_keeps_directives_it_does_not_read() {
        // B6: \S\ under the default page (ISO 8859-1, \PA\) is read; other pages are counted.
        assert_eq!(decode_counted("\\S\\a"), ("\u{e1}".to_string(), 0));
        assert_eq!(decode_counted("\\PA\\x"), ("x".to_string(), 0));
        assert_eq!(decode_counted("\\PB\\\\S\\a"), ("\\PB\\\\S\\a".to_string(), 2));
        assert_eq!(decode_counted("\\PB\\x\\PA\\\\S\\a"), ("\\PB\\x\u{e1}".to_string(), 1));
        // A run without \X0\ and one with bad hex.
        assert_eq!(decode_counted("\\X2\\AC00"), ("\\X2\\AC00".to_string(), 1));
        assert_eq!(decode_counted("\\X2\\ZZZZ\\X0\\"), ("\\X2\\ZZZZ\\X0\\".to_string(), 1));
        // A lone surrogate.
        assert_eq!(decode_counted("\\X2\\D83D\\X0\\"), ("\u{fffd}".to_string(), 1));
        // An old file's single backslash.
        assert_eq!(decode_counted("A\\B"), ("A\\B".to_string(), 1));
        assert_eq!(unknown_directives(["#1=X('\\S\\a','b''\\PA\\');", "#2=Y('\\X2\\AC00\\X0\\');"]), 0);
        assert_eq!(unknown_directives(["#1=X('\\PC\\\\S\\a');", "#2=Y('\\X2\\AC00');"]), 3);
    }

    #[test]
    fn p21_statements_split_outside_strings_and_comments() {
        let s = statements("#1=IFCLABELX('a;b');/* c;d */#2=IFCY('x''y');#3=IFCZ(1,\n2);");
        assert_eq!(s.rows, ["#1=IFCLABELX('a;b')", "#2=IFCY('x''y')", "#3=IFCZ(1,2)"]);
        assert_eq!(s.open, None);
        let s = statements("/*a*/;a;;b/*unterminated");
        assert_eq!(s.rows, ["", "a", "", "b"]);
        assert_eq!(s.open, Some(Open::Comment(10)));
        let s = statements("a;β'ca;se");
        assert_eq!(s.rows, ["a", "β'ca;se"]);
        assert_eq!(s.open, Some(Open::Quote(4)));
        assert_eq!(statements("a;b").open, Some(Open::Statement(2)));
        assert_eq!(statements("a;\n ").open, None);
    }

    #[test]
    fn p21_data_reads_every_section_and_says_why_it_cannot() {
        let two = "ISO-10303-21;HEADER;ENDSEC;DATA;#1=A();ENDSEC;DATA('s2',('IFC4'));#2=B();ENDSEC;#3=C();END-ISO-10303-21;";
        assert_eq!(data(two).unwrap(), ["#1=A()", "#2=B()"]);
        let err = |t: &str| data(t).unwrap_err();
        assert!(err("").contains("빈 파일"));
        assert!(err("  \n").contains("빈 파일"));
        assert!(err("HEADER;ENDSEC;").contains("DATA 구역이 없"));
        assert!(err("DATA;#1=A();").contains("ENDSEC 없이"));
        assert!(err("DATA;#1=A();#2=B(1,").contains("잘린"));
        assert!(err("DATA;\n#1=A('x);\nENDSEC;").contains("2번째 줄"));
        assert!(err("DATA;#1=A();/* x").contains("주석"));
        let deep = format!("DATA;#7=A({}1{});ENDSEC;", "(".repeat(MAX_DEPTH + 1), ")".repeat(MAX_DEPTH + 1));
        assert!(err(&deep).contains("#7"));
        let ok = format!("DATA;#7=A({}1{});ENDSEC;", "(".repeat(MAX_DEPTH - 1), ")".repeat(MAX_DEPTH - 1));
        assert_eq!(data(&ok).unwrap().len(), 1);
        // Parentheses inside strings are not nesting.
        let quoted = format!("DATA;#7=A('{}');ENDSEC;", "(".repeat(500));
        assert_eq!(data(&quoted).unwrap().len(), 1);
    }
}
