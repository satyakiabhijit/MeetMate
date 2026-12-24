use std::collections::HashSet;
use std::time::{Duration, Instant};

/// Suppress identical or near-identical repeated questions within this window.
pub const DUPLICATE_WINDOW: Duration = Duration::from_secs(45);

/// Fast question detector for `"Them"` lines (including unpunctuated spoken questions).
pub fn is_question(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return false;
    }

    if trimmed.ends_with('?') || trimmed.contains('¿') {
        let word_count = trimmed.split_whitespace().count();
        if word_count >= 2 {
            return true;
        }
        let lower = trimmed.to_ascii_lowercase();
        return matches!(
            lower.trim_end_matches('?'),
            "why" | "how" | "when" | "where" | "who" | "whom" | "whose" | "which" | "what"
        );
    }

    let lower = trimmed.to_ascii_lowercase();
    let word_count = lower.split_whitespace().count();
    if word_count < 3 {
        return false;
    }

    const PREFIXES: &[&str] = &[
        "what ",
        "what's ",
        "whats ",
        "why ",
        "how ",
        "when ",
        "where ",
        "who ",
        "whom ",
        "whose ",
        "which ",
        "can you ",
        "could you ",
        "would you ",
        "will you ",
        "do you ",
        "did you ",
        "does it ",
        "does your ",
        "have you ",
        "has anyone ",
        "are you ",
        "is there ",
        "are there ",
        "was there ",
        "were there ",
        "should we ",
        "tell me ",
        "explain ",
        "walk me through ",
        "let me know ",
        "wondering if ",
        "curious if ",
        "any thoughts on ",
        "what about ",
        "how about ",
        // Imperative coding, SQL, and system-design prompts (often spoken without '?').
        "write a ",
        "write an ",
        "write the ",
        "write code ",
        "write sql ",
        "implement ",
        "design a ",
        "design an ",
        "design the ",
        "create a function",
        "create an algorithm",
        "build a ",
        "given a ",
        "given an ",
        "given two ",
        "given the ",
        "you are given ",
        "you have a ",
        "you have an ",
        "take a ",
        "take an ",
        "find the ",
        "return the ",
        "compute the ",
        "calculate the ",
        "describe ",
        "compare ",
        "show me ",
        "debug ",
    ];

    if PREFIXES.iter().any(|p| lower.starts_with(p)) {
        return true;
    }

    // Check individual sentences/clauses after conversational lead-ins like "Sure, here it is again."
    for raw_clause in lower.split(['.', '!', '?', ';']) {
        let mut clause = raw_clause.trim();
        for lead in ["so ", "well ", "alright ", "all right ", "okay ", "ok ", "now ", "and "] {
            if let Some(rest) = clause.strip_prefix(lead) {
                clause = rest.trim_start();
            }
        }
        if clause.split_whitespace().count() >= 4
            && PREFIXES.iter().any(|p| clause.starts_with(p))
        {
            return true;
        }
    }

    const SUBSTRINGS: &[&str] = &[
        " can you ",
        " could you ",
        " would you ",
        " what do you ",
        " how do you ",
        " how does ",
        " why did ",
        " do you know ",
        " do you have ",
        " are you able ",
        " walk me through ",
        " write a function",
        " write an algorithm",
        " write a method",
        " write a program",
        " write a script",
        " write a query",
        " write code to",
        " write code that",
        " implement a ",
        " implement an ",
        " implement the ",
        " design a ",
        " design an ",
        " given an array",
        " given a string",
        " given a list",
        " given a tree",
        " given a graph",
        " you are given ",
    ];

    SUBSTRINGS.iter().any(|s| lower.contains(s))
}

/// Normalize text for duplicate-question comparison.
pub fn normalize_question(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_alphanumeric() || c.is_whitespace() {
                c.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Check if `candidate` repeats any recently triggered question.
pub fn is_duplicate_question(
    candidate: &str,
    recent: &[(String, Instant)],
    now: Instant,
) -> bool {
    let norm = normalize_question(candidate);
    if norm.is_empty() {
        return true;
    }

    let cand_words: HashSet<&str> = norm.split_whitespace().collect();

    for (prev_norm, asked_at) in recent {
        if now.saturating_duration_since(*asked_at) > DUPLICATE_WINDOW {
            continue;
        }
        if prev_norm == &norm {
            return true;
        }
        if cand_words.len() >= 3 {
            let prev_words: HashSet<&str> = prev_norm.split_whitespace().collect();
            if prev_words.len() >= 3 {
                let intersection = cand_words.intersection(&prev_words).count() as f32;
                let union = cand_words.union(&prev_words).count() as f32;
                if union > 0.0 && (intersection / union) >= 0.78 {
                    return true;
                }
            }
        }
    }

    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_punctuated_and_unpunctuated_questions() {
        assert!(is_question("What is our Q1 rollout plan?"));
        assert!(is_question("Can you walk me through the cache design"));
        assert!(is_question("Explain how WASAPI loopback works"));
        assert!(is_question("Yeah, so what do you think about latency"));
        assert!(is_question("How about the database migration timeline"));
        assert!(is_question(
            "Sure, here it is again. Take an array of numbers and write a function that returns the second largest unique number. If there's no second largest, just return null. Like for 10, 5, 8, 8, 3, you should get back 8."
        ));
        assert!(is_question("Implement an LRU cache with O(1) get and put."));
        assert!(is_question("Design a distributed rate limiter for our API gateway."));
        assert!(is_question("Given a binary tree, find the lowest common ancestor."));
    }

    #[test]
    fn ignores_non_question_statements() {
        assert!(!is_question("Sounds good, thank you."));
        assert!(!is_question("Okay."));
        assert!(!is_question("Right?"));
        assert!(!is_question("We deployed it yesterday."));
    }

    #[test]
    fn suppresses_repeated_questions_within_window() {
        let t0 = Instant::now();
        let recent = vec![(normalize_question("What is our Q1 rollout plan?"), t0)];

        assert!(is_duplicate_question(
            "what is our q1 rollout plan",
            &recent,
            t0 + Duration::from_secs(5)
        ));
        assert!(is_duplicate_question(
            "What is our Q1 rollout plan today?",
            &recent,
            t0 + Duration::from_secs(10)
        ));
        assert!(!is_duplicate_question(
            "What is our Q1 rollout plan?",
            &recent,
            t0 + Duration::from_secs(60)
        ));
        assert!(!is_duplicate_question(
            "How do we handle database failover?",
            &recent,
            t0 + Duration::from_secs(5)
        ));
    }
}
