//! A robot file's text to its element tree.

use super::RobotLoadError;
use crate::loaders::xml::{self, Element};

/// The root element of `text`. Comments are taken out first, however many
/// stand together and wherever they stand, and a document that stops before
/// its root closes is an error.
pub(super) fn parse(text: &str) -> Result<Element, RobotLoadError> {
    let text = without_comments(text)?;
    xml::parse(&text).map_err(|e| RobotLoadError::Xml(format!("{e:?}")))
}

/// `text` with each comment blanked. Inside a tag nothing is a comment: an
/// attribute's value may hold any of its characters.
fn without_comments(text: &str) -> Result<String, RobotLoadError> {
    let open = |what: &str| RobotLoadError::Xml(format!("Unterminated {what}"));
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let (mut depth, mut rooted) = (0usize, false);
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = if rest.starts_with("<!--") {
            let end = 4 + rest[4..].find("-->").ok_or_else(|| open("comment"))? + 3;
            out.push(' ');
            rest = &rest[end..];
            continue;
        } else if rest.starts_with("<?") {
            rest.find("?>").ok_or_else(|| open("declaration"))? + 2
        } else {
            // To the tag's `>`, past any in quotes.
            let mut quote = None;
            let end = rest.bytes().position(|b| {
                match quote {
                    Some(q) if b == q => quote = None,
                    None if matches!(b, b'"' | b'\'') => quote = Some(b),
                    _ => {}
                }
                quote.is_none() && b == b'>'
            });
            end.ok_or_else(|| open("tag"))? + 1
        };
        let tag = &rest[..end];
        if tag.starts_with("</") {
            depth = depth.saturating_sub(1);
        } else if !tag.starts_with("<?") && !tag.starts_with("<!") && !tag.ends_with("/>") {
            depth += 1;
        }
        rooted |= depth > 0;
        out.push_str(tag);
        rest = &rest[end..];
        if rooted && depth == 0 {
            break;
        }
    }
    if depth > 0 {
        return Err(open("document"));
    }
    out.push_str(rest);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Comments side by side, before a close tag, around the root and with
    /// tags and quotes in them leave the elements as they are.
    #[test]
    fn comments_anywhere() {
        let text = r#"<?xml version="1.0"?><!-- a --><!-- b -->
            <a><!-- one --><!-- two <x/> --><b k="1 > <!-- 0 -->"/><!-- it's --><!--->-->
            <c><!-- last --></c><!-- "end --></a><!-- after -->"#;
        let e = parse(text).unwrap();
        let names: Vec<_> = e.children.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["b", "c"]);
        assert_eq!(e.children[0].attributes["k"], "1 > <!-- 0 -->");
        assert!(e.children[1].children.is_empty());
    }

    /// A document cut short is an error, wherever it is cut.
    #[test]
    fn cut_short() {
        for text in [
            "<a><b/>",
            "<a><b>",
            "<a><!-- b </a>",
            "<a k='1></a>",
            "<a><b/></a",
            "",
        ] {
            assert!(matches!(parse(text), Err(RobotLoadError::Xml(_))), "{text}");
        }
    }
}
