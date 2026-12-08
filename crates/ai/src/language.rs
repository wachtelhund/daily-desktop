//! Output language guard: Daily's AI answers in English only.
//!
//! The prompts already require English; this heuristic catches the occasional
//! answer that mirrors the input language (e.g. a Swedish email). Such an
//! answer is treated like an unparseable one and gets one rewrite round.
//!
//! It counts common function words of Swedish (the most likely input language
//! here; Danish/Norwegian share most of them). Names and a quoted subject line
//! do not trigger it. Non-ASCII letters are written as escapes so the source
//! stays free of non-English text.

const NON_ENGLISH_WORDS: &[&str] = &[
    "och",
    "att",
    "det",
    "inte",
    "jag",
    "vi",
    "du",
    "som",
    "har",
    "kan",
    "ska",
    "eller",
    "ett",
    "om",
    "hej",
    "tack",
    "vill",
    "mig",
    "dig",
    "oss",
    "med",
    "sig",
    "bara",
    "mycket",
    "innan",
    "efter",
    "kommer",
    "svar",
    "fredag",
    "\u{e4}r",      // "is"
    "p\u{e5}",      // "on"
    "f\u{f6}r",     // "for"
    "fr\u{e5}n",    // "from"
    "ocks\u{e5}",   // "also"
    "m\u{f6}te",    // "meeting"
    "beh\u{f6}ver", // "needs"
    "v\u{e4}ntar",  // "waits"
    "h\u{e4}r",     // "here"
    "n\u{e4}r",     // "when"
    "s\u{e5}",      // "so"
];

/// True when `text` reads as Swedish (or a close relative) rather than English.
pub fn looks_non_english(text: &str) -> bool {
    let mut words = 0usize;
    let mut hits = 0usize;
    for w in text
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty())
    {
        words += 1;
        let lower = w.to_lowercase();
        if NON_ENGLISH_WORDS.contains(&lower.as_str()) {
            hits += 1;
        }
    }
    // Short texts: two hits and a quarter of the words. Longer: four hits and
    // an eighth of the words (English prose has none of these).
    (hits >= 2 && hits * 4 >= words) || (hits >= 4 && hits * 8 >= words)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_passes_even_with_nordic_names_and_subjects() {
        for t in [
            "Maya wants the contract reviewed before Friday.",
            "Reply to \u{c5}sa \u{d6}berg about the invoice.",
            "Subject \"Avtal f\u{f6}r pilotprojektet\": the client asks you to review the attachment before Friday.", // english-check: allow-swedish-fixture
            "Two meetings today, one PR waiting for your review.",
            "",
        ] {
            assert!(!looks_non_english(t), "{t}");
        }
    }

    #[test]
    fn swedish_is_caught() {
        for t in [
            "V\u{e4}ntar p\u{e5} ditt svar.", // english-check: allow-swedish-fixture
            "Anna vill att du tittar p\u{e5} avtalet innan fredag.", // english-check: allow-swedish-fixture
            "Hej! Tack f\u{f6}r brevet, jag \u{e5}terkommer s\u{e5} snart jag kan.", // english-check: allow-swedish-fixture
        ] {
            assert!(looks_non_english(t), "{t}");
        }
    }
}
