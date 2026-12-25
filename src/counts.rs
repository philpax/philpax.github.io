//! How counts are written.

/// `word`, in the plural unless there is one of it.
pub fn pluralize(word: &str, count: usize) -> String {
    match count {
        1 => word.to_string(),
        _ => format!("{word}s"),
    }
}

/// `1234567` as `1,234,567`.
pub fn with_commas(count: usize) -> String {
    let digits = count.to_string();
    let mut text = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commas_separate_thousands() {
        for (count, expected) in [
            (0, "0"),
            (999, "999"),
            (1000, "1,000"),
            (20_050, "20,050"),
            (1_234_567, "1,234,567"),
        ] {
            assert_eq!(with_commas(count), expected);
        }
    }
}
