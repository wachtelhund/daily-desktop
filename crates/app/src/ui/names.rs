//! Button and heading names (v0.9.0): Classic keeps today's names; the Quest
//! look uses a few light, plain renames (Hampus, override B). Nothing else is
//! renamed: Act, Decisions & facts, Sources, Settings and Activity stay.

use crate::theme;

/// The stock label of the agent's "do it" offer.
pub const DO_IT: &str = "Do it for me";
/// The offer's label while a reply or proposal waits on the user (v0.10.5).
pub const REVIEW: &str = "Review";
/// The offer's label while a run is in flight (locked).
pub const WORKING: &str = "Working…";
/// What Accept means, as its tooltip (Quest).
pub const ACCEPT_TIP: &str = "Your agent does it for you";

/// The primary button for the agent's offer. The agent names it; its stock
/// name becomes "Accept" in Quest, a name of its own is kept as written.
pub fn do_it(agent_label: &str) -> String {
    let l = agent_label.trim();
    if l.is_empty() || l.eq_ignore_ascii_case(DO_IT) {
        if theme::quest() { "Accept" } else { DO_IT }.to_owned()
    } else {
        l.to_owned()
    }
}

/// Whether `label` (from [`do_it`]) is the renamed Accept (gets the tooltip).
pub fn is_accept(label: &str) -> bool {
    theme::quest() && label == "Accept"
}

/// The steps button: `picked` steps selected, else all open ones.
pub fn do_selected(picked: usize) -> String {
    match (theme::quest(), picked) {
        (true, 0) => "Accept all".to_owned(),
        (true, n) => format!("Accept selected ({n})"),
        (false, 0) => "Do all for me".to_owned(),
        (false, n) => format!("Do selected ({n})"),
    }
}

/// The user's own close: full name and the short one for tight rows.
pub fn resolve(fits_long: bool) -> &'static str {
    match (theme::quest(), fits_long) {
        (true, _) => "Complete",
        (false, true) => "Mark resolved",
        (false, false) => "Resolve",
    }
}

/// The steps heading on the matter page and in the summary.
pub fn steps() -> &'static str {
    if theme::quest() {
        "Objectives"
    } else {
        "Steps"
    }
}

/// The matter page's steps section ("NEXT STEPS" in Classic).
pub fn next_steps() -> &'static str {
    if theme::quest() {
        "Objectives"
    } else {
        "NEXT STEPS"
    }
}

/// The page that lists matters ("Ongoing"; the Quest Log in Quest).
pub fn ongoing() -> &'static str {
    if theme::quest() {
        "Quest Log"
    } else {
        "Ongoing"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use theme::Kind;

    fn with<T>(k: Kind, f: impl FnOnce() -> T) -> T {
        let was = theme::kind();
        theme::set_kind(k);
        let out = f();
        theme::set_kind(was);
        out
    }

    #[test]
    fn classic_keeps_todays_names() {
        with(Kind::Classic, || {
            assert_eq!(do_it("Do it for me"), "Do it for me");
            assert_eq!(do_it(""), "Do it for me");
            assert_eq!(do_selected(2), "Do selected (2)");
            assert_eq!(do_selected(0), "Do all for me");
            assert_eq!(resolve(true), "Mark resolved");
            assert_eq!(resolve(false), "Resolve");
            assert_eq!(steps(), "Steps");
            assert_eq!(next_steps(), "NEXT STEPS");
            assert!(!is_accept("Do it for me"));
        });
    }

    #[test]
    fn quest_uses_the_light_renames() {
        with(Kind::Quest, || {
            assert_eq!(do_it("do it for me"), "Accept");
            assert!(is_accept(&do_it("Do it for me")));
            // The agent's own name for its offer is kept.
            assert_eq!(do_it("Send the diagram"), "Send the diagram");
            assert!(!is_accept("Send the diagram"));
            assert_eq!(do_selected(3), "Accept selected (3)");
            assert_eq!(do_selected(0), "Accept all");
            assert_eq!(resolve(true), "Complete");
            assert_eq!(resolve(false), "Complete");
            assert_eq!(steps(), "Objectives");
            assert_eq!(next_steps(), "Objectives");
            assert_eq!(ongoing(), "Quest Log");
        });
    }
}
