//! First-run state machine and setup progress.
//!
//! ```text
//!   FirstRun ──HandshakeDone──▶ PromptReady ──AgentContact──▶ AgentConnected
//!      │  ▲                          │                             │
//!      │  └──────HandshakeFailed─────┘                             │
//!      └──AgentContact──▶ AgentConnected                           │
//!   any ──SetupCompleted──▶ Complete ──Reset──▶ FirstRun ◀─────────┘ (Reset)
//! ```
//!
//! Only `Complete` is persisted (store kv `setup_complete`); the rest lives in the UI, so a restart
//! before the agent finishes shows the single button again.

use daily_core::{Permission, SourceKind, SourceState, SourceStatus};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "snake_case")]
pub enum SetupPhase {
    /// One button, nothing else.
    FirstRun,
    /// SETUP.md is written and the prompt was handed out (copied or shown).
    PromptReady { copied: bool },
    /// The agent has talked to the control socket at least once.
    AgentConnected,
    /// Setup is done; the app shows the overview.
    Complete,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupEvent {
    HandshakeDone { copied: bool },
    HandshakeFailed,
    AgentContact,
    SetupCompleted,
    Reset,
}

impl SetupPhase {
    pub fn initial(setup_complete: bool) -> Self {
        if setup_complete {
            Self::Complete
        } else {
            Self::FirstRun
        }
    }

    /// The next phase. Pure; unknown transitions keep the current phase.
    #[must_use]
    pub fn next(self, ev: SetupEvent) -> Self {
        use SetupEvent as E;
        use SetupPhase as P;
        match (self, ev) {
            (_, E::Reset) => P::FirstRun,
            (_, E::SetupCompleted) => P::Complete,
            (P::Complete, _) => P::Complete,
            (P::FirstRun | P::PromptReady { .. }, E::HandshakeDone { copied }) => {
                P::PromptReady { copied }
            }
            (P::PromptReady { .. }, E::HandshakeFailed) => P::FirstRun,
            (P::FirstRun | P::PromptReady { .. }, E::AgentContact) => P::AgentConnected,
            (p, _) => p,
        }
    }

    /// True while the first-run screen (not the overview) is shown.
    pub fn is_first_run(self) -> bool {
        !matches!(self, Self::Complete)
    }
}

/// A source counts as green when it is enabled and its last sync succeeded.
pub fn is_green(s: &SourceStatus) -> bool {
    s.enabled && s.state == SourceState::Ok
}

/// Green sources out of all [`SourceKind::ALL`].
pub fn progress(sources: &[SourceStatus]) -> (usize, usize) {
    let counted = counted(sources);
    let green = counted
        .iter()
        .filter(|k| sources.iter().any(|s| s.kind == **k && is_green(s)))
        .count();
    (green, counted.len())
}

/// Sources every setup needs, plus optional ones (Arc) once they are enabled.
fn counted(sources: &[SourceStatus]) -> Vec<SourceKind> {
    SourceKind::ALL
        .into_iter()
        .filter(|k| !is_optional(*k) || sources.iter().any(|s| s.kind == *k && s.enabled))
        .collect()
}

/// Sources only some users have: never a setup step until enabled. Arc, and
/// the optional local sources ([`is_local`]).
pub fn is_optional(kind: SourceKind) -> bool {
    kind == SourceKind::Arc || is_local(kind)
}

/// Optional *local* sources Nod reads itself on this Mac: `github` (the `gh`
/// CLI) and `ai` (the `claude` CLI for local badges). Off on new installs;
/// an install that enabled one keeps it. Everything else comes from the agent.
pub fn is_local(kind: SourceKind) -> bool {
    matches!(kind, SourceKind::Github | SourceKind::Ai)
}

/// Whether a source row belongs in Settings: local sources only once enabled.
pub fn shown_in_settings(s: &SourceStatus) -> bool {
    !is_local(s.kind) || s.enabled
}

/// Every source is enabled and synced.
pub fn all_green(sources: &[SourceStatus]) -> bool {
    let (g, n) = progress(sources);
    g == n
}

/// What the agent should do next, in order. Empty when setup is finished and everything is green.
pub fn next_steps(sources: &[SourceStatus], setup_complete: bool, cli: &str) -> Vec<String> {
    let mut steps = Vec::new();
    for kind in counted(sources) {
        let st = sources.iter().find(|s| s.kind == kind);
        match st {
            None => steps.push(format!("{cli} sources enable {kind}")),
            Some(s) if !s.enabled => steps.push(format!("{cli} sources enable {kind}")),
            Some(s) => match &s.state {
                SourceState::Ok => {}
                SourceState::Off | SourceState::Syncing => {
                    steps.push(format!("wait for {kind} to sync, then `{cli} status` again"))
                }
                SourceState::PermissionNeeded { permission, binary } => {
                    let who = if binary.is_empty() {
                        String::new()
                    } else {
                        format!(" to {binary}")
                    };
                    steps.push(format!(
                        "{kind}: ask the user to grant {permission}{who} ({}), then `{cli} sync {kind}`",
                        permission_hint(*permission)
                    ))
                }
                SourceState::SetupNeeded { hint, .. } => steps.push(format!(
                    "{kind}: {hint}; then `{cli} sources test {kind}` and `{cli} sync {kind}`"
                )),
                SourceState::Error { message } => steps.push(format!(
                    "{kind}: {message}; fix it, then `{cli} sources test {kind}` and `{cli} sync {kind}`"
                )),
            },
        }
    }
    if !setup_complete {
        steps.push(format!("{cli} setup --complete"));
    }
    steps
}

fn permission_hint(p: Permission) -> &'static str {
    match p {
        Permission::Calendar => "macOS asks on the next calendar sync; the user clicks Allow",
        Permission::FullDiskAccess => {
            "System Settings > Privacy & Security > Full Disk Access; `nod permissions request full_disk_access` opens it"
        }
        Permission::Automation => {
            "System Settings > Privacy & Security > Automation > Mail; macOS asks on first use"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use SetupEvent as E;
    use SetupPhase as P;

    #[test]
    fn happy_path() {
        let p = P::initial(false);
        assert_eq!(p, P::FirstRun);
        assert!(p.is_first_run());
        let p = p.next(E::HandshakeDone { copied: true });
        assert_eq!(p, P::PromptReady { copied: true });
        let p = p.next(E::AgentContact);
        assert_eq!(p, P::AgentConnected);
        // Clicking again after the agent connected does not go backwards.
        let p = p.next(E::HandshakeDone { copied: true });
        assert_eq!(p, P::AgentConnected);
        let p = p.next(E::SetupCompleted);
        assert_eq!(p, P::Complete);
        assert!(!p.is_first_run());
    }

    #[test]
    fn local_sources_are_optional_and_hidden_until_enabled() {
        // A fresh install: every source off. GitHub and AI are neither setup
        // steps nor counted, and Settings does not list them.
        let fresh: Vec<SourceStatus> = SourceKind::ALL
            .iter()
            .map(|k| SourceStatus::off(*k))
            .collect();
        let (_, total) = progress(&fresh);
        assert_eq!(total, 2, "mail + calendar only");
        let steps = next_steps(&fresh, false, "nod").join("\n");
        assert!(
            !steps.contains("github") && !steps.contains(" ai"),
            "{steps}"
        );
        for s in &fresh {
            assert_eq!(shown_in_settings(s), !is_local(s.kind), "{:?}", s.kind);
        }
        // An existing install that uses gh keeps it: counted and shown.
        let mut kept = fresh.clone();
        let gh = kept
            .iter_mut()
            .find(|s| s.kind == SourceKind::Github)
            .unwrap();
        gh.enabled = true;
        gh.state = SourceState::Ok;
        assert!(shown_in_settings(gh));
        assert_eq!(progress(&kept).1, 3);
        assert!(is_local(SourceKind::Ai) && is_optional(SourceKind::Ai));
        assert!(!is_local(SourceKind::Mail) && !is_optional(SourceKind::Calendar));
    }

    #[test]
    fn complete_is_sticky_until_reset() {
        let p = P::initial(true);
        assert_eq!(p, P::Complete);
        for ev in [
            E::AgentContact,
            E::HandshakeDone { copied: false },
            E::HandshakeFailed,
        ] {
            assert_eq!(p.next(ev), P::Complete);
        }
        assert_eq!(p.next(E::Reset), P::FirstRun);
    }

    #[test]
    fn agent_can_connect_without_click_and_failures_recover() {
        assert_eq!(P::FirstRun.next(E::AgentContact), P::AgentConnected);
        assert_eq!(
            P::PromptReady { copied: false }.next(E::HandshakeFailed),
            P::FirstRun
        );
        assert_eq!(P::FirstRun.next(E::HandshakeFailed), P::FirstRun);
        assert_eq!(
            P::AgentConnected.next(E::HandshakeFailed),
            P::AgentConnected
        );
        assert_eq!(P::FirstRun.next(E::SetupCompleted), P::Complete);
    }

    #[test]
    fn phase_json_shape() {
        assert_eq!(
            serde_json::to_string(&P::PromptReady { copied: true }).unwrap(),
            r#"{"phase":"prompt_ready","copied":true}"#
        );
    }

    fn status(kind: SourceKind, enabled: bool, state: SourceState) -> SourceStatus {
        SourceStatus {
            enabled,
            state,
            ..SourceStatus::off(kind)
        }
    }

    #[test]
    fn progress_and_next_steps() {
        let mut v: Vec<SourceStatus> = SourceKind::ALL.map(SourceStatus::off).to_vec();
        // GitHub and AI are optional local sources: not counted until enabled.
        assert_eq!(progress(&v), (0, 2));
        let steps = next_steps(&v, false, "nod");
        assert_eq!(steps.len(), 3, "{steps:?}");
        assert_eq!(steps[0], "nod sources enable mail");
        assert_eq!(steps[2], "nod setup --complete");

        v[0] = status(
            SourceKind::Mail,
            true,
            SourceState::PermissionNeeded {
                permission: Permission::FullDiskAccess,
                binary: "Daily.app".into(),
            },
        );
        v[1] = status(SourceKind::Calendar, true, SourceState::Ok);
        v[2] = status(SourceKind::Github, true, SourceState::Ok);
        v[3] = status(
            SourceKind::Ai,
            true,
            SourceState::SetupNeeded {
                tool: "claude".into(),
                hint: "claude not found".into(),
            },
        );
        assert_eq!(progress(&v), (2, 4));
        assert!(!all_green(&v));
        let steps = next_steps(&v, true, "nod");
        assert_eq!(steps.len(), 2);
        assert!(steps[0].contains("Full Disk Access to Daily.app"));
        assert!(steps[1].contains("claude not found"));

        v[0].state = SourceState::Ok;
        v[3].state = SourceState::Ok;
        assert!(all_green(&v));
        assert!(next_steps(&v, true, "nod").is_empty());
        assert_eq!(next_steps(&v, false, "nod"), ["nod setup --complete"]);
    }
}
