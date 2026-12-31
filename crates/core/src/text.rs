// SPDX-License-Identifier: GPL-3.0-only

/// Normalize spacing and repeated Indic sentence endings after joining pieces.
/// Keep intentional double danda, decimal points, ellipses and mixed-case words.
pub fn clean_output(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_whitespace() {
            space = !out.is_empty();
            continue;
        }
        let prev = out.chars().next_back();
        if matches!(c, '\u{0964}' | '\u{0965}') {
            if matches!(prev, Some('\u{0964}' | '\u{0965}')) {
                if c == '\u{0965}' {
                    out.pop();
                    out.push(c);
                }
            } else {
                out.push(c);
            }
            space = false;
            continue;
        }
        if c == '.' && matches!(prev, Some('\u{0900}'..='\u{09ff}'))
            && !prev.is_some_and(char::is_numeric)
            && chars.peek().is_none_or(|next| next.is_whitespace())
        {
            continue;
        }
        if space {
            out.push(' ');
            space = false;
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indic_endings_across_chunks() {
        assert_eq!(clean_output("  नमस्ते । ।.  বাংলা.  "), "नमस्ते। বাংলা");
        assert_eq!(clean_output("বাংলা। ॥॥"), "বাংলা॥");
    }

    #[test]
    fn preserves_mixed_text() {
        let s = "iOS 3.14 বাংলা.com হ্যাঁ... ১.২ १. item \"ok\"";
        assert_eq!(clean_output(s), s);
    }
}
