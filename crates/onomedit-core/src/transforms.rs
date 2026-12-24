pub fn upper(text: &str) -> String {
    text.to_uppercase()
}

pub fn lower(text: &str) -> String {
    text.to_lowercase()
}

pub fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

pub fn title(text: &str) -> String {
    let mut previous_is_cased = false;
    let mut output = String::with_capacity(text.len());
    for ch in text.chars() {
        if previous_is_cased {
            push_mapping(&mut output, ch, &unicode_case_mapping::to_lowercase(ch));
        } else {
            push_mapping(&mut output, ch, &unicode_case_mapping::to_titlecase(ch));
        }
        previous_is_cased = is_cased(ch);
    }
    output
}

fn is_cased(ch: char) -> bool {
    ch.is_lowercase()
        || ch.is_uppercase()
        || unicode_case_mapping::to_lowercase(ch)[0] != 0
        || unicode_case_mapping::to_uppercase(ch)[0] != 0
        || unicode_case_mapping::to_titlecase(ch)[0] != 0
}

fn push_mapping(output: &mut String, original: char, mapping: &[u32]) {
    if mapping.first().copied().unwrap_or_default() == 0 {
        output.push(original);
        return;
    }
    output.extend(
        mapping
            .iter()
            .copied()
            .take_while(|codepoint| *codepoint != 0)
            .filter_map(char::from_u32),
    );
}

pub(crate) fn fullwidth_char(ch: char) -> char {
    match ch {
        ' ' => '\u{3000}',
        '!'..='~' => char::from_u32(ch as u32 + 0xfee0).unwrap_or(ch),
        _ => ch,
    }
}

pub(crate) fn halfwidth_char(ch: char) -> char {
    match ch {
        '\u{3000}' => ' ',
        '\u{ff01}'..='\u{ff5e}' => char::from_u32(ch as u32 - 0xfee0).unwrap_or(ch),
        _ => ch,
    }
}

pub fn fullwidth(text: &str) -> String {
    text.chars().map(fullwidth_char).collect()
}

pub fn halfwidth(text: &str) -> String {
    text.chars().map(halfwidth_char).collect()
}

pub fn url_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(high), Some(low)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2]))
        {
            decoded.push(high * 16 + low);
            i += 3;
        } else {
            decoded.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

pub(crate) fn hex_nibble(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        b'A'..=b'F' => Some(value - b'A' + 10),
        _ => None,
    }
}

pub fn apply(kind: &str, text: &str) -> Option<String> {
    Some(match kind {
        "upper" => upper(text),
        "lower" => lower(text),
        "capitalize" => capitalize(text),
        "title" => title(text),
        "fullwidth" => fullwidth(text),
        "halfwidth" => halfwidth(text),
        "urldecode" => url_decode(text),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_matches_python_word_and_unicode_semantics() {
        assert_eq!(title("hello 12world"), "Hello 12World");
        assert_eq!(title("ǆUNGLE ǄUKE ǅEN"), "ǅungle ǅuke ǅen");
        assert_eq!(title("ßtraße İSTANBUL"), "Sstraße İstanbul");
        assert_eq!(title("a\u{301}bc"), "A\u{301}Bc");
    }
}
