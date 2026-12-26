//! Finding what should not be shown to others in recognized text.

use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Phone,
    Email,
    IdCard,
    BankCard,
    Key,
}

static PATTERNS: LazyLock<Vec<(Kind, Regex)>> = LazyLock::new(|| {
    // Chinese is written right next to numbers, so only Latin letters and digits make a word.
    let pattern = |text: &str| {
        let text = text.replace(r"\b", r"(?-u:\b)");
        Regex::new(&text).expect("the pattern is valid")
    };
    vec![
        (
            Kind::Email,
            pattern(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+"),
        ),
        // Well-known prefixes, and values given to names that announce a secret.
        (
            Kind::Key,
            pattern(
                r"\b(?:sk-|pk_|rk_|sk_|ghp_|gho_|ghs_|github_pat_|glpat-|xox[abps]-|AKIA|AIza|eyJ)[A-Za-z0-9_\-.]{12,}",
            ),
        ),
        (
            Kind::Key,
            pattern(
                r#"(?i)(?:password|passwd|secret|token|api[_-]?key|密码|口令|密钥)["']?\s*[:=：]\s*["']?(?<value>[^\s"',，。]{4,})"#,
            ),
        ),
        (Kind::IdCard, pattern(r"\b[0-9]{17}[0-9Xx]\b")),
        (
            Kind::BankCard,
            pattern(r"\b[0-9]{4}(?:[ -]?[0-9]{4}){2,3}(?:[ -]?[0-9]{1,3})?\b"),
        ),
        (
            Kind::Phone,
            pattern(r"(?:\+?86[ -]?)?\b1[3-9][0-9][ -]?[0-9]{4}[ -]?[0-9]{4}\b"),
        ),
        (
            Kind::Phone,
            pattern(r"\+[0-9]{1,3}[ -]?\(?[0-9]{2,4}\)?(?:[ -]?[0-9]{3,4}){2}\b"),
        ),
    ]
});

/// The parts of a line to hide, as byte ranges in order, none overlapping another.
pub fn find(line: &str) -> Vec<(Kind, Range<usize>)> {
    let mut found: Vec<(Kind, Range<usize>)> = Vec::new();
    for (kind, pattern) in PATTERNS.iter() {
        for captures in pattern.captures_iter(line) {
            let Some(part) = captures.name("value").or_else(|| captures.get(0)) else {
                continue;
            };
            let real = match kind {
                Kind::IdCard => valid_id_card(part.as_str()),
                Kind::BankCard => valid_bank_card(part.as_str()),
                _ => true,
            };
            let range = part.range();
            let free = found
                .iter()
                .all(|(_, other)| range.end <= other.start || range.start >= other.end);
            if real && free {
                found.push((*kind, range));
            }
        }
    }
    found.sort_by_key(|(_, range)| range.start);
    found
}

/// Checks the last character of a Chinese identity number.
fn valid_id_card(text: &str) -> bool {
    const WEIGHTS: [u32; 17] = [7, 9, 10, 5, 8, 4, 2, 1, 6, 3, 7, 9, 10, 5, 8, 4, 2];
    let sum: u32 = text
        .bytes()
        .zip(WEIGHTS)
        .map(|(digit, weight)| u32::from(digit - b'0') * weight)
        .sum();
    let expected = b"10X98765432"[(sum % 11) as usize];
    text.bytes()
        .last()
        .is_some_and(|last| last.to_ascii_uppercase() == expected)
}

/// The Luhn check bank cards carry, which one number in ten passes by chance.
fn valid_bank_card(text: &str) -> bool {
    let digits: Vec<u32> = text.chars().filter_map(|c| c.to_digit(10)).collect();
    let sum: u32 = digits
        .iter()
        .rev()
        .enumerate()
        .map(|(index, digit)| match digit * (1 + index as u32 % 2) {
            doubled @ 10.. => doubled - 9,
            digit => digit,
        })
        .sum();
    (13..=19).contains(&digits.len()) && sum.is_multiple_of(10)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(line: &str) -> Vec<(Kind, &str)> {
        find(line)
            .into_iter()
            .map(|(kind, range)| (kind, &line[range]))
            .collect()
    }

    #[test]
    fn personal_details_are_found() {
        assert_eq!(
            found("手机 138 0013 8000 联系"),
            [(Kind::Phone, "138 0013 8000")]
        );
        assert_eq!(
            found("mail: a.b+c@example.com."),
            [(Kind::Email, "a.b+c@example.com")]
        );
        assert_eq!(
            found("身份证11010519491231002X"),
            [(Kind::IdCard, "11010519491231002X")]
        );
        assert_eq!(
            found("身份证 11010519491231002X"),
            [(Kind::IdCard, "11010519491231002X")]
        );
        assert_eq!(
            found("卡号 4111 1111 1111 1111"),
            [(Kind::BankCard, "4111 1111 1111 1111")]
        );
    }

    #[test]
    fn keys_are_found_without_their_names() {
        assert_eq!(found("API_KEY=abcd1234efgh"), [(Kind::Key, "abcd1234efgh")]);
        assert_eq!(found("密码：hunter22"), [(Kind::Key, "hunter22")]);
        let line = concat!("use sk", "-proj-AbCdEf0123456789 here");
        assert_eq!(
            found(line),
            [(Kind::Key, concat!("sk", "-proj-AbCdEf0123456789"))]
        );
    }

    #[test]
    fn numbers_right_after_chinese_are_found() {
        assert_eq!(
            found("收件人电话13812345678，请送到"),
            [(Kind::Phone, "13812345678")]
        );
        assert_eq!(
            found("卡号4111111111111111到账"),
            [(Kind::BankCard, "4111111111111111")]
        );
        assert_eq!(found("单号A13812345678"), []);
    }

    #[test]
    fn ordinary_numbers_are_left_alone() {
        assert_eq!(found("订单 4111 1111 1111 1112，共 1234 元"), []);
        assert_eq!(found("110105194912310021"), []);
        assert_eq!(found("2026-12-26 10:30:00 version 1.100.1"), []);
    }
}
