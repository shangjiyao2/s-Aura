//! 桌面匹配有界执行，长度至少4的文字/数字仅允许一次编辑；不扩展全盘错字扫描。
//! ASCII 拼音查询按全拼/首字母匹配中文桌面名称，不改变 Everything 的全盘字面查询。

use pinyin::ToPinyin;
fn fold(value: &str) -> String {
    value
        .chars()
        .map(|character| match character {
            '\u{3000}' => ' ',
            '\u{ff01}'..='\u{ff5e}' => char::from_u32(character as u32 - 0xfee0).unwrap(),
            _ => character,
        })
        .flat_map(char::to_lowercase)
        .collect::<String>()
        .trim()
        .to_string()
}
fn words(value: &str) -> Vec<String> {
    let chars: Vec<_> = value.chars().collect();
    let mut text = String::new();
    for (index, character) in chars.iter().copied().enumerate() {
        if character.is_ascii_uppercase()
            && index > 0
            && (chars[index - 1].is_ascii_lowercase()
                || chars[index - 1].is_ascii_digit()
                || (chars[index - 1].is_ascii_uppercase()
                    && chars
                        .get(index + 1)
                        .map(char::is_ascii_lowercase)
                        .unwrap_or(false)))
        {
            text.push(' ');
        }
        text.push(character);
    }
    fold(&text)
        .split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}
fn one_edit(a: &str, b: &str) -> bool {
    let left: Vec<_> = a.chars().collect();
    let right: Vec<_> = b.chars().collect();
    if left.len().abs_diff(right.len()) > 1 {
        return false;
    }
    let mut index = 0;
    while index < left.len().min(right.len()) && left[index] == right[index] {
        index += 1;
    }
    if index == left.len().min(right.len()) {
        return true;
    }
    if left.len() == right.len() {
        return left[index + 1..] == right[index + 1..]
            || (index + 1 < left.len()
                && left[index] == right[index + 1]
                && left[index + 1] == right[index]
                && left[index + 2..] == right[index + 2..]);
    }
    if left.len() > right.len() {
        left[index + 1..] == right[index..]
    } else {
        left[index..] == right[index + 1..]
    }
}
fn has_cjk(value: &str) -> bool {
    value.chars().any(|character| {
        matches!(character as u32, 0x3400..=0x9fff | 0xf900..=0xfaff)
    })
}

fn pinyin_forms(value: &str) -> Option<(String, String)> {
    if !has_cjk(value) {
        return None;
    }
    let mut full = String::new();
    let mut initials = String::new();
    for character in value.chars() {
        if let Some(pinyin) = character.to_pinyin() {
            let plain = pinyin.plain();
            full.push_str(plain);
            if let Some(first) = plain.chars().next() {
                initials.push(first);
            }
        } else if character.is_ascii_alphanumeric() {
            let lower = character.to_ascii_lowercase();
            full.push(lower);
            initials.push(lower);
        }
    }
    (!full.is_empty()).then_some((full, initials))
}

fn pinyin_score(value: &str, needle: &str) -> Option<(u8, usize)> {
    if needle.len() < 2 || !needle.bytes().all(|byte| byte.is_ascii_lowercase()) {
        return None;
    }
    let (full, initials) = pinyin_forms(value)?;
    if full == needle {
        return Some((3, 0));
    }
    if full.starts_with(needle) {
        return Some((3, (full.len() - needle.len()).min(32) + 1));
    }
    if initials == needle {
        return Some((3, 2));
    }
    if initials.starts_with(needle) {
        return Some((3, (initials.len() - needle.len()).min(32) + 3));
    }
    if let Some(index) = full.find(needle) {
        return Some((4, index.min(64)));
    }
    if let Some(index) = initials.find(needle) {
        return Some((4, 64 + index.min(64)));
    }
    None
}

fn prefer(pinyin: Option<(u8, usize)>, literal: (u8, usize)) -> (u8, usize) {
    match pinyin {
        Some(score) if score < literal => score,
        _ => literal,
    }
}

fn text_score(value: &str, needle: &str) -> Option<(u8, usize)> {
    let text = fold(value);
    if text == needle {
        return Some((0, 0));
    }
    if text.starts_with(needle) {
        return Some((1, 0));
    }
    if text.contains(needle) {
        return Some((2, 0));
    }
    let pinyin = pinyin_score(value, needle);
    let compact: String = text
        .chars()
        .filter(|character| !character.is_whitespace() && !matches!(character, '_' | '-' | '.'))
        .collect();
    if compact.contains(needle) {
        return Some(prefer(pinyin, (3, usize::from(compact != needle))));
    }
    let parts = words(value);
    let initials: String = parts
        .iter()
        .filter_map(|word| word.chars().next())
        .collect();
    if needle.chars().count() >= 2 && initials.starts_with(needle) {
        return Some(prefer(
            pinyin,
            (3, initials.chars().count() - needle.chars().count()),
        ));
    }
    let wanted: Vec<_> = needle.chars().collect();
    if (2..=64).contains(&wanted.len()) && !needle.contains(['\\', '/', ':']) {
        let mut next = 0;
        let mut first = None;
        let mut last = 0;
        for (position, character) in text.chars().enumerate() {
            if character == wanted[next] {
                first.get_or_insert(position);
                last = position;
                next += 1;
                if next == wanted.len() {
                    break;
                }
            }
        }
        if next == wanted.len() {
            return Some(prefer(
                pinyin,
                (4, last - first.unwrap() + 1 - wanted.len()),
            ));
        }
    }
    if (4..=32).contains(&needle.chars().count())
        && needle.chars().all(char::is_alphanumeric)
        && parts.iter().chain(std::iter::once(&compact)).any(|word| {
            (3..=33).contains(&word.chars().count())
                && word.chars().all(char::is_alphanumeric)
                && one_edit(word, needle)
        })
    {
        return Some(prefer(pinyin, (5, 0)));
    }
    pinyin
}
pub(super) fn score(name: &str, path: &str, query: &str) -> Option<(u8, usize)> {
    let needle = fold(query);
    if needle.is_empty() {
        return None;
    }
    let best = text_score(name, &needle);
    if best.map(|score| score.0 < 3).unwrap_or(false) {
        return best;
    }
    let path = fold(path);
    if path.contains(&needle) {
        return Some(best.map(|score| score.min((4, 0))).unwrap_or((4, 0)));
    }
    if needle.contains(['\\', '/', ':']) {
        return None;
    }
    let tokens: Vec<_> = needle.split_whitespace().collect();
    if tokens.len() < 2 || tokens.len() > 8 {
        return best;
    }
    let mut combined = (3, 0);
    for token in tokens {
        let score = text_score(name, token).or_else(|| path.contains(token).then_some((4, 0)));
        let Some(score) = score else {
            return best;
        };
        combined.0 = combined.0.max(score.0);
        combined.1 += score.1;
    }
    Some(best.map(|score| score.min(combined)).unwrap_or(combined))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cjk_typo_requires_a_long_enough_query() {
        assert_eq!(score("百度网盘", "", "百渡网盘").unwrap().0, 5);
        assert!(score("微信", "", "微心").is_none());
    }
    #[test]
    fn direct_matches_win_over_fuzzy() {
        assert_eq!(score("Code", "C:\\Desktop\\Code", "code").unwrap().0, 0);
        assert_eq!(score("Code Workspace", "", "code").unwrap().0, 1);
        assert_eq!(score("My Code", "", "code").unwrap().0, 2);
    }
    #[test]
    fn initials_subsequence_and_single_english_edit_are_bounded() {
        assert_eq!(score("Visual Studio Code", "", "vsc").unwrap().0, 3);
        assert_eq!(score("百度网盘", "", "百度盘").unwrap().0, 4);
        assert_eq!(score("Code", "", "codr").unwrap().0, 5);
        assert_eq!(score("Code", "", "cdoe").unwrap().0, 5);
        assert!(score("Code", "", "xzzz").is_none());
        assert_eq!(score("Ｃｏｄｅ", "", "code").unwrap().0, 0);
    }
    #[test]
    fn pinyin_full_and_initials_match_without_overtaking_literal() {
        assert_eq!(score("钉钉", "", "dingding").unwrap().0, 3);
        assert_eq!(score("钉钉", "", "dd").unwrap().0, 3);
        assert_eq!(score("百度网盘", "", "baidu").unwrap().0, 3);
        assert_eq!(score("百度网盘", "", "bdwp").unwrap().0, 3);
        assert_eq!(score("百度网盘", "", "百度盘").unwrap().0, 4);
        assert!(score("Code", "", "dingding").is_none());
    }
    #[test]
    fn tokens_ignore_order_and_paths_remain_literal() {
        assert!(score(
            "annual report.txt",
            "C:\\Desk\\annual report.txt",
            "report annual"
        )
        .is_some());
        assert!(score("file.txt", "C:\\Desk\\file.txt", "C:\\Other").is_none());
        assert!(score("Report", "C:\\Desk\\Report", "r z").is_none());
    }
}
