//! How well a query matches a name. Higher is better; `None` is no match.

/// Exact 1000, prefix 800, word prefix 600, substring 400, letters in order 100-200.
/// Shorter names win ties, so "Notepad" beats "Notepad++ Portable" for "note".
pub fn score(query: &str, name: &str) -> Option<u32> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return None;
    }
    let n = name.to_lowercase();
    let shorter = 100u32.saturating_sub(n.chars().count().min(100) as u32) / 10; // 0..10
    if n == q {
        return Some(1000);
    }
    if n.starts_with(&q) {
        return Some(800 + shorter);
    }
    if n.split(|c: char| !c.is_alphanumeric()).any(|word| !word.is_empty() && word.starts_with(&q)) {
        return Some(600 + shorter);
    }
    if n.contains(&q) {
        return Some(400 + shorter);
    }
    // every query letter, in order ("vsc" finds "Visual Studio Code")
    let mut letters = q.chars().filter(|c| !c.is_whitespace());
    let mut want = letters.next();
    let mut initials = 0u32;
    let mut previous_boundary = true;
    for c in n.chars() {
        if Some(c) == want {
            if previous_boundary {
                initials += 1;
            }
            want = letters.next();
        }
        previous_boundary = !c.is_alphanumeric();
    }
    want.is_none().then_some(100 + initials.min(10) * 10)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn better_matches_score_higher() {
        let exact = score("notepad", "Notepad").unwrap();
        let prefix = score("note", "Notepad").unwrap();
        let word = score("studio", "Visual Studio Code").unwrap();
        let inside = score("pad", "Notepad").unwrap();
        let letters = score("vsc", "Visual Studio Code").unwrap();
        assert!(exact > prefix && prefix > word && word > inside && inside > letters, "{exact} {prefix} {word} {inside} {letters}");
    }

    #[test]
    fn shorter_names_win_ties_and_case_is_ignored() {
        assert!(score("note", "Notepad").unwrap() > score("NOTE", "Notepad++ Portable Edition").unwrap());
        assert_eq!(score("CALC", "calculator"), score("calc", "Calculator"));
    }

    #[test]
    fn no_match_and_empty_queries_give_nothing() {
        assert_eq!(score("xyz", "Notepad"), None);
        assert_eq!(score("", "Notepad"), None);
        assert_eq!(score("   ", "Notepad"), None);
        assert_eq!(score("zn", "Notepad"), None, "letters must come in order");
    }
}
