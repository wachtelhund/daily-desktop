//! Small fuzzy matcher for the command palette: every query character must
//! appear in order (case-insensitive). Scores favour prefix matches, word
//! starts and consecutive runs; gaps cost a little. Allocation-free scoring.

/// Score of `query` (already lower-case, no surrounding whitespace) against
/// `hay`, or `None` if it does not match. Higher is better.
pub fn score(query: &str, hay: &str) -> Option<i32> {
    best_start(query, hay).map(|(s, _)| s)
}

/// Char indices in `hay` that the best match uses (for highlighting).
pub fn positions(query: &str, hay: &str) -> Vec<usize> {
    let mut v = Vec::with_capacity(query.len());
    if let Some((_, from)) = best_start(query, hay) {
        let _ = walk(query, hay, from, |i| v.push(i));
    }
    v
}

/// Try every occurrence of the first query char as the start; keep the best.
fn best_start(query: &str, hay: &str) -> Option<(i32, usize)> {
    let first = query.chars().find(|c| !c.is_whitespace())?;
    let mut best: Option<(i32, usize)> = None;
    for (i, c) in hay.chars().enumerate() {
        if lower(c) != first {
            continue;
        }
        match walk(query, hay, i, |_| {}) {
            Some(s) if best.is_none_or(|(b, _)| s > b) => best = Some((s, i)),
            Some(_) => {}
            // No match from here means none from any later start either.
            None => break,
        }
    }
    best
}

fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

fn walk(query: &str, hay: &str, from: usize, mut hit: impl FnMut(usize)) -> Option<i32> {
    let mut q = query.chars().filter(|c| !c.is_whitespace()).peekable();
    q.peek()?;
    let mut score = 0i32;
    let mut prev: Option<char> = None;
    let mut last_hit: Option<usize> = None;
    let mut first_hit: Option<usize> = None;
    for (i, c) in hay.chars().enumerate() {
        if i < from {
            prev = Some(c);
            continue;
        }
        let Some(&want) = q.peek() else { break };
        let boundary = prev.is_none_or(|p| !p.is_alphanumeric());
        if lower(c) == want {
            q.next();
            hit(i);
            score += 10;
            if boundary {
                score += 10;
            }
            match last_hit {
                Some(l) if l + 1 == i => score += 20,
                Some(l) => score -= ((i - l - 1) as i32).min(10) * 2,
                None => {}
            }
            first_hit.get_or_insert(i);
            last_hit = Some(i);
        }
        prev = Some(c);
    }
    if q.peek().is_some() {
        return None;
    }
    // Earlier matches rank higher; a match at the very start most of all.
    let start = first_hit.unwrap_or(0) as i32;
    score -= start.min(15);
    if start == 0 {
        score += 10;
    }
    Some(score)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subsequence_matches_in_order_only() {
        assert!(score("cal", "Calendar").is_some());
        assert!(score("cdr", "Calendar").is_some());
        assert!(score("rdc", "Calendar").is_none());
        assert!(score("", "Calendar").is_none());
    }

    #[test]
    fn prefix_and_word_starts_beat_scattered() {
        let prefix = score("road", "Roadmap review").unwrap();
        let inner = score("road", "Q3 roadmap").unwrap();
        let scattered = score("road", "Release of a dashboard").unwrap();
        assert!(prefix > inner, "{prefix} > {inner}");
        assert!(inner > scattered, "{inner} > {scattered}");
    }

    #[test]
    fn positions_for_highlight() {
        assert_eq!(positions("gh", "Go to GitHub"), vec![0, 9]);
        assert_eq!(positions("git", "Go to GitHub"), vec![6, 7, 8]);
    }
}
