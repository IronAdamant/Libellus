//! Cheap word-overlap likeness between short lines: two open questions that
//! ask the same thing, and a decision that looks like the answer to an open
//! question. Std only, no model. A match is only ever a suggestion: nothing
//! is merged, dropped or resolved because of it.
//!
//! A line becomes a set of content words: lowercase letters and digits,
//! common words removed, a crude plural and tense stem. Two questions match
//! when they share at least three words, the shared words are at least 70%
//! of the shorter line and half of both together, they name no
//! different numbers (`step 3` is not `step 4`), and they are not the same
//! words with one or two swapped (`show dropped tasks` is not `show done
//! tasks`).

/// Words that carry no topic.
const STOP: &[&str] = &[
    "a", "about", "above", "after", "again", "all", "also", "am", "an", "and", "any", "are", "as",
    "at", "be", "been", "before", "being", "but", "by", "can", "could", "did", "do", "does",
    "doing", "each", "else", "every", "for", "from", "had", "has", "have", "he", "her", "here",
    "how", "i", "if", "in", "into", "is", "it", "its", "just", "may", "me", "might", "more",
    "most", "must", "my", "no", "not", "now", "of", "on", "once", "only", "onto", "or", "other",
    "our", "out", "own", "same", "shall", "she", "should", "so", "some", "still", "such", "than",
    "that", "the", "their", "them", "then", "there", "these", "they", "this", "those", "to", "too",
    "us", "very", "was", "we", "were", "what", "when", "where", "which", "who", "whom", "whose",
    "why", "will", "with", "would", "yes", "yet", "you", "your",
];

/// The content words of a line, sorted and without repeats.
pub fn words(text: &str) -> Vec<String> {
    let mut out: Vec<String> = text
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .filter(|w| w.chars().all(|c| c.is_ascii_digit()) || w.chars().count() > 1)
        .filter(|w| !STOP.contains(w))
        .map(stem)
        .collect();
    out.sort();
    out.dedup();
    out
}

/// A crude English stem, the same on both sides of a comparison.
fn stem(w: &str) -> String {
    let n = w.len();
    if !w.is_ascii() {
        return w.to_string();
    }
    if n > 4 && w.ends_with("ies") {
        return format!("{}y", &w[..n - 3]);
    }
    for end in ["ches", "shes", "sses", "xes"] {
        if n > end.len() + 1 && w.ends_with(end) {
            return w[..n - 2].to_string();
        }
    }
    if n > 5 && w.ends_with("ing") {
        return w[..n - 3].to_string();
    }
    if n > 4 && w.ends_with("ed") {
        return w[..n - 2].to_string();
    }
    if n > 3 && w.ends_with('s') && !w.ends_with("ss") {
        return w[..n - 1].to_string();
    }
    w.to_string()
}

fn is_number(w: &str) -> bool {
    w.bytes().all(|b| b.is_ascii_digit())
}

/// (shared, only in a, only in b) for two sorted word sets.
fn overlap<'a>(a: &'a [String], b: &'a [String]) -> (usize, Vec<&'a String>, Vec<&'a String>) {
    let shared = a.iter().filter(|w| b.binary_search(w).is_ok()).count();
    let only_a = a.iter().filter(|w| b.binary_search(w).is_err()).collect();
    let only_b = b.iter().filter(|w| a.binary_search(w).is_err()).collect();
    (shared, only_a, only_b)
}

/// Each side names a number the other does not: step 3 against step 4.
fn numbers_differ(only_a: &[&String], only_b: &[&String]) -> bool {
    only_a.iter().any(|w| is_number(w)) && only_b.iter().any(|w| is_number(w))
}

/// Two open questions that look like the same question. Takes `words` of each.
pub fn same_question(a: &[String], b: &[String]) -> bool {
    let (shared, only_a, only_b) = overlap(a, b);
    let small = a.len().min(b.len());
    let union = shared + only_a.len() + only_b.len();
    if shared < 3 || shared * 10 < small * 7 || shared * 2 < union {
        return false;
    }
    if numbers_differ(&only_a, &only_b) {
        return false;
    }
    // The same words with one or two swapped ask about the swapped thing.
    let swap = only_a.len() == only_b.len() && (1..=2).contains(&only_a.len());
    !swap
}

/// A decision whose words cover at least two thirds of an open question's
/// (and three or more), naming no different number. Takes `words` of each.
pub fn answers(question: &[String], decision: &[String]) -> bool {
    let (shared, only_q, only_d) = overlap(question, decision);
    shared >= 3 && shared * 3 >= question.len() * 2 && !numbers_differ(&only_q, &only_d)
}

/// `id` appears in `text` as a whole id, not inside a longer word or id.
pub fn names_id(text: &str, id: &str) -> bool {
    let slug = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '/' || c == '_';
    let mut from = 0;
    while let Some(at) = text[from..].find(id) {
        let start = from + at;
        let end = start + id.len();
        let before = text[..start].chars().next_back();
        let after = text[end..].chars().next();
        if !before.is_some_and(slug) && !after.is_some_and(slug) {
            return true;
        }
        from = start + id.len().max(1);
        while from < text.len() && !text.is_char_boundary(from) {
            from += 1;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn same(a: &str, b: &str) -> bool {
        same_question(&words(a), &words(b))
    }

    #[test]
    fn real_looking_duplicates_match() {
        let pairs = [
            (
                "Does Vigil need a review before the next release?",
                "The owner noted Vigil needs review; should it be done before release?",
            ),
            (
                "HARNESS_LOG_REPORT.md has three entries of 2026-12-08; take them in batches?",
                "Should the three HARNESS_LOG_REPORT.md entries be taken in batches or one at a time?",
            ),
            (
                "Is the Windows rename retry still needed after 1.4.1?",
                "Do we still need the rename retry on Windows after 1.4.1?",
            ),
            (
                "Which reviewer checks the person slice 2 fixtures?",
                "Who checks the fixtures of person slice 2, which reviewer?",
            ),
            (
                "Should the brief drop state notes older than a week?",
                "Drop state notes older than a week from the brief?",
            ),
        ];
        for (a, b) in pairs {
            assert!(
                same(a, b),
                "should match:\n  {a}\n  {b}\n  {:?}\n  {:?}",
                words(a),
                words(b)
            );
            assert!(same(b, a), "symmetric: {a} / {b}");
        }
    }

    #[test]
    fn different_questions_do_not_match() {
        let pairs = [
            // One word swapped: the question is about that word.
            (
                "Should the board page show dropped tasks?",
                "Should the board page show done tasks?",
            ),
            (
                "Does the macOS runner need a longer timeout?",
                "Does the Windows runner need a longer timeout?",
            ),
            // A different number.
            ("Is step 3 of the plan done?", "Is step 4 of the plan done?"),
            (
                "Did slice 2 pass N1 and N2 on the m6 fixtures?",
                "Did slice 3 pass N1 and N2 on the m6 fixtures?",
            ),
            // Little in common.
            (
                "Which test proves the Windows rename retry?",
                "Which test proves the ledger archive keeps old lines?",
            ),
            (
                "Should Probatio run on the engine crate?",
                "Should Vigil exit silently after a clean run?",
            ),
            // Too short to tell.
            ("Ship it?", "Ship it now?"),
        ];
        for (a, b) in pairs {
            assert!(
                !same(a, b),
                "should not match:\n  {a}\n  {b}\n  {:?}\n  {:?}",
                words(a),
                words(b)
            );
        }
    }

    #[test]
    fn a_decision_can_look_like_the_answer() {
        let q = |s| words(s);
        assert!(answers(
            &q("Does Vigil need a review before the release?"),
            &q("Vigil gets a review before the 1.2 release")
        ));
        assert!(answers(
            &q("Should the brief drop state notes older than a week?"),
            &q("The brief drops state notes older than 7 days")
        ));
        assert!(!answers(
            &q("Is step 3 of the plan done?"),
            &q("Step 4 of the plan is done")
        ));
        assert!(!answers(
            &q("Should Probatio run on the engine crate?"),
            &q("Use a queue for retries")
        ));
    }

    #[test]
    fn stems_and_stop_words() {
        assert_eq!(
            words("The tasks, the TASK; batches and entries"),
            ["batch", "entry", "task"]
        );
        assert_eq!(words("needs needed needing"), ["need"]);
        assert_eq!(words("step 3"), ["3", "step"]);
        assert!(words("is it?").is_empty());
    }

    #[test]
    fn ids_are_found_whole() {
        assert!(names_id("Answers put: yes.", "put"));
        // A ref is matched by the caller as libellus:<agent>/<id>.
        assert!(!names_id("see libellus:main/put", "put"));
        assert!(names_id("closes q-1 and more", "q-1"));
        assert!(!names_id("output", "put"));
        assert!(!names_id("q-10 is other", "q-1"));
        assert!(names_id("(q-1)", "q-1"));
    }
}
