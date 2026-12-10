//! One-tap agent actions in Act (v0.10.2): three or four buttons above the
//! matter chat's composer. Each sends a well-formed Act request on the matter
//! through the same path as a typed message (`App::quick_send`).
//!
//! The agent may suggest its own (`suggested_actions` on the matter, at most
//! four); else Nod picks defaults from the matter's kind ([`defaults`]).

use super::Message;
use super::widgets::text;
use crate::theme::{self, color, radius, size, space};
use daily_core::matters::{MAX_SUGGESTED_ACTIONS, Matter, MatterSourceType as S, SuggestedAction};
use iced::widget::{Row, button, container, row};
use iced::{Alignment, Element, Length};

/// What a matter is mostly about, for the default actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    /// Mail, a message thread or chat (Discord included).
    Conversation,
    /// A GitHub pull request or issue.
    Code,
    /// A project, a calendar event, a document or anything else.
    Other,
}

/// The family of `m`: its first source that says something (Arc / doc /
/// other sources do not decide while a mail or PR follows).
///
/// A source is code only when its own fields prove a real code-host pull
/// request or issue ([`is_code_ref`]); tags, titles and labels never decide.
pub fn family(m: &Matter) -> Family {
    for s in &m.sources {
        if is_code_ref(s) {
            return Family::Code;
        }
        match s.kind {
            S::Mail | S::Thread | S::Discord => return Family::Conversation,
            S::Event => return Family::Other,
            // A `pr` / `issue` ref with no code-host evidence (an agent's
            // "issue" meaning a problem, a ticket id) says nothing.
            S::Pr | S::Issue | S::Arc | S::Doc | S::Other => {}
        }
    }
    Family::Other
}

/// Code-host source ids that hold pull requests and issues.
const CODE_SOURCES: [&str; 1] = ["github"];

/// `s` is a real pull request or issue: a new-style ref into the GitHub source
/// (`source_id`), or a `pr` / `issue` ref whose reference is `owner/repo#N` or
/// whose link is a code-host PR / issue page (`…/pull/N`, `…/issues/N`,
/// `…/merge_requests/N`). Exact field checks only, never text matching.
pub fn is_code_ref(s: &daily_core::matters::MatterSource) -> bool {
    if let Some(id) = s.source_id.as_deref() {
        return CODE_SOURCES.contains(&id);
    }
    matches!(s.kind, S::Pr | S::Issue)
        && (is_repo_number(&s.reference) || s.url.as_deref().is_some_and(is_code_url))
}

/// `owner/repo#123`.
fn is_repo_number(r: &str) -> bool {
    let Some((repo, n)) = r.trim().rsplit_once('#') else {
        return false;
    };
    let name = |p: &str| {
        !p.is_empty()
            && p.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    !n.is_empty()
        && n.chars().all(|c| c.is_ascii_digit())
        && repo
            .split_once('/')
            .is_some_and(|(o, r)| name(o) && name(r))
}

/// `https://host/owner/repo/(pull|pulls|issues|merge_requests)/123[...]`.
fn is_code_url(u: &str) -> bool {
    let Some(rest) = u
        .strip_prefix("https://")
        .or_else(|| u.strip_prefix("http://"))
    else {
        return false;
    };
    let path = rest.split(['?', '#']).next().unwrap_or_default();
    let seg: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    seg.windows(2).skip(3).any(|w| {
        matches!(w[0], "pull" | "pulls" | "issues" | "merge_requests")
            && !w[1].is_empty()
            && w[1].chars().all(|c| c.is_ascii_digit())
    })
}

/// The default one-tap actions of a family: (label, what the agent should do).
pub fn defaults(f: Family) -> [(&'static str, &'static str); 4] {
    const READY: (&str, &str) = (
        "Prepare a ready action",
        "Work out the single most useful next action and propose it ready to run, so I \
         can approve it with one press.",
    );
    match f {
        Family::Conversation => [
            (
                "Draft a reply",
                "Answer the latest message in its thread in the right tone, ready for me to \
                 approve.",
            ),
            (
                "Gather missing context",
                "Find what is missing to move this forward (earlier messages, documents, \
                 dates, people) and summarize it briefly.",
            ),
            (
                "Propose 2–3 options",
                "Give 2–3 concrete ways to handle it, each with its trade-off, and say \
                 which you recommend.",
            ),
            READY,
        ],
        Family::Code => [
            (
                "Summarize & review",
                "Summarize the change or issue and review it: what it does, risks, open \
                 questions, and whether it is ready.",
            ),
            (
                "Draft a comment",
                "Keep it clear and constructive, ready for me to approve.",
            ),
            (
                "Propose next steps",
                "Give the 2–3 steps that move it forward, in order, and who does each.",
            ),
            READY,
        ],
        Family::Other => [
            (
                "Dig up context",
                "Look through messages, documents, events and people around it and \
                 summarize what matters now.",
            ),
            (
                "Propose 2–3 options",
                "Give 2–3 concrete ways to handle it, each with its trade-off, and say \
                 which you recommend.",
            ),
            (
                "Draft a follow-up",
                "Keep it short, to the right person, ready for me to approve.",
            ),
            READY,
        ],
    }
}

/// The one-tap actions shown for `m`: the agent's suggestions when it gave
/// any (capped), else the defaults for its kind.
pub fn for_matter(m: &Matter) -> Vec<SuggestedAction> {
    if !m.suggested_actions.is_empty() {
        return m
            .suggested_actions
            .iter()
            .filter_map(|a| SuggestedAction::clean(&a.label, &a.prompt))
            .take(MAX_SUGGESTED_ACTIONS)
            .collect();
    }
    defaults(family(m))
        .into_iter()
        .map(|(label, prompt)| SuggestedAction {
            label: label.to_owned(),
            prompt: prompt.to_owned(),
        })
        .collect()
}

/// The request text a one-tap action sends: the action, the matter, then
/// what to do. The agent gets the matter itself attached, as with any Act.
pub fn prompt(a: &SuggestedAction, title: &str) -> String {
    format!(
        "{} for this matter: {}. {}",
        a.label,
        title.trim(),
        a.prompt
    )
}

/// The row of one-tap buttons for the open chat on `m`. `busy`: a request on
/// the matter is in flight, so the buttons wait (no double dispatch).
pub fn view<'a>(m: &Matter, busy: bool) -> Element<'a, Message> {
    let quest = theme::quest();
    let mut r = Row::new().spacing(space::SM).align_y(Alignment::Center);
    for (i, a) in for_matter(m).into_iter().enumerate() {
        let on = (!busy).then_some(Message::Quick(i as u8));
        r = r.push(if quest {
            super::quest_window::action_secondary(a.label, on)
        } else {
            chip(i, a.label, on)
        });
    }
    let r = r.wrap().vertical_spacing(space::SM);
    let hint = if busy {
        "Your agent is working on this matter…"
    } else {
        "One tap (or ⌘1–⌘4) sends it to your agent · or type your own below"
    };
    iced::widget::column![r, super::widgets::faint(hint).size(size::SMALL)]
        .spacing(space::XS)
        .width(Length::Fill)
        .into()
}

/// A Classic one-tap button: the key number in mono, then the label.
fn chip<'a>(i: usize, label: String, on: Option<Message>) -> Element<'a, Message> {
    let live = on.is_some();
    let key = container(
        super::widgets::mono(format!("{}", i + 1))
            .size(size::SMALL)
            .color(if live {
                color::ACCENT
            } else {
                color::TEXT_FAINT
            }),
    )
    .padding([0.0, space::XS])
    .style(move |_: &iced::Theme| iced::widget::container::Style {
        border: iced::Border {
            color: if live {
                theme::alpha(color::ACCENT.get(), theme::tone::EDGE)
            } else {
                color::BORDER.get()
            },
            width: theme::stroke::HAIRLINE,
            radius: radius::SM.into(),
        },
        ..Default::default()
    });
    button(
        row![
            key,
            text(label)
                .size(size::SMALL)
                .font(theme::SANS_SEMIBOLD)
                .wrapping(iced::widget::text::Wrapping::None),
        ]
        .spacing(space::SM)
        .align_y(Alignment::Center),
    )
    .padding([space::SM, space::MD])
    .style(theme::button_secondary)
    .on_press_maybe(on)
    .into()
}

/// Snap screens (v0.10.2): the action bar with and without an offer, and Act
/// with its one-tap actions (defaults, the agent's own, in flight).
#[cfg(test)]
pub fn screens() -> Vec<(&'static str, &'static str, super::App)> {
    use super::snap::demo_app;
    use super::{FixSubject, demo};
    let no_offer = || {
        let mut s = demo::snapshot();
        for m in &mut s.matters {
            m.do_it = None;
        }
        s
    };
    // The chat on the first matter of `fam` (Act), as the user opens it.
    let chat = |s: daily_core::Snapshot, fam: Option<Family>, f: &dyn Fn(&mut Matter)| {
        let mut s = s;
        let mi = s
            .matters
            .iter()
            .position(|m| fam.is_none_or(|x| family(m) == x))
            .unwrap_or(0);
        f(&mut s.matters[mi]);
        let id = s.matters[mi].id.clone();
        let mut a = demo_app(s);
        a.agent_missing = false;
        let mi = a.snap.matters.iter().position(|m| m.id == id).unwrap_or(0) as u32;
        let _ = a.update(Message::ActFor(FixSubject::Matter(mi)));
        a.agent_name = Some("Atlas".into());
        a.modal_since = a.clock.boot;
        a
    };
    // A request sent in a screen: started a fixed 12 s before the snap clock
    // (not the real `Instant::now()`), so "working… 12s" and its time never
    // drift with how long the screens take to build. The same for its
    // Activity row: the card's "Working on it" sweep runs from that row's
    // start, so it is pinned too (v0.10.4: the sweep's phase made
    // act-quick-sent / act-turns differ between runs).
    let pin = |a: &mut super::App| {
        let at = a.clock.now - std::time::Duration::from_secs(12);
        for f in &mut a.fixes.list {
            f.since = at;
        }
        for e in &mut a.tray.list {
            e.since = at;
        }
    };
    vec![
        (
            "act-primary-card",
            "v0.10.2: cards with no Do it for me: Act is the primary",
            demo_app(no_offer()),
        ),
        (
            "act-primary-detail",
            "v0.10.2: matter header with no Do it for me: Act is the primary",
            {
                let mut a = demo_app(no_offer());
                let _ = a.update(Message::OpenMatter(0));
                a
            },
        ),
        (
            "act-quick-mail",
            "v0.10.2: Act on a mail matter: one-tap actions above the composer",
            chat(demo::snapshot(), Some(Family::Conversation), &|_| {}),
        ),
        (
            "act-quick-github",
            "v0.10.2: Act on a GitHub matter with no offer: its one-tap actions",
            chat(no_offer(), Some(Family::Code), &|_| {}),
        ),
        (
            "act-quick-suggested",
            "v0.10.2: the agent's own suggested actions replace the defaults",
            chat(demo::snapshot(), None, &|m| {
                m.suggested_actions = vec![
                    SuggestedAction {
                        label: "Book the transformer survey".into(),
                        prompt: "Find a slot next week and propose it.".into(),
                    },
                    SuggestedAction {
                        label: "Chase the grid operator".into(),
                        prompt: "Draft a short follow-up on the application.".into(),
                    },
                    SuggestedAction {
                        label: "Compare with the Oslo depot".into(),
                        prompt: "Compare timelines and costs.".into(),
                    },
                ];
            }),
        ),
        (
            "act-turns",
            "v0.10.4: Act drawer with several turns: each on its own surface, three zones",
            {
                let mut a = chat(demo::snapshot(), Some(Family::Conversation), &|_| {});
                // Sent first: sending reloads the stored thread.
                let _ = a.update(Message::Quick(1));
                pin(&mut a);
                use super::chat::{Role, Turn};
                let at = |m: i64| {
                    (demo::now() - chrono::Duration::minutes(m)).with_timezone(&chrono::Utc)
                };
                let turn = |role, text: &str, m, rid: &str| Turn {
                    format: Default::default(),
                    role,
                    text: text.into(),
                    ts: at(m),
                    request_id: rid.into(),
                };
                if let Some(c) = a.chat.as_mut() {
                    c.history = vec![
                        turn(
                            Role::User,
                            "Where do we stand with the grid operator?",
                            52,
                            "t1",
                        ),
                        turn(
                            Role::Agent,
                            "The application is complete on their side. They are waiting for \
                             the revised single-line diagram before they schedule the survey.",
                            51,
                            "t1",
                        ),
                        turn(Role::User, "Who has the latest diagram?", 40, "t2"),
                        turn(
                            Role::Agent,
                            "Lena Ortiz sent **revision C** on Monday. It already includes the \
                             second transformer bay.",
                            39,
                            "t2",
                        ),
                        turn(
                            Role::User,
                            "Good. Send it over and ask for a survey date.",
                            12,
                            "t3",
                        ),
                    ];
                }
                a
            },
        ),
        (
            "act-long-title",
            "v0.10.4: a very long matter title: the composer placeholder stays on one line",
            chat(demo::snapshot(), Some(Family::Conversation), &|m| {
                m.title = "Harbor Street bus depot: grid connection, transformer survey, \
                           revised single-line diagram and the second charging bay extension"
                    .into();
            }),
        ),
        (
            "act-long-title-collapsed",
            "v0.10.4: a long title on the collapsed summary row: cut, never under Show summary",
            {
                let mut a = chat(demo::snapshot(), Some(Family::Conversation), &|m| {
                    m.title = "Some Company: several questions about the customer contract \
                               before the meeting"
                        .into();
                });
                let _ = a.update(Message::ToggleSummary);
                a
            },
        ),
        (
            "act-composer-typed",
            "v0.10.4: a long message typed: the composer grew to six lines and scrolls",
            {
                let mut a = chat(demo::snapshot(), Some(Family::Conversation), &|_| {});
                super::snap_ui3::type_into(
                    &mut a,
                    "Please send Lena the revised diagram today.\nAsk her for two survey slots \
                     next week, mornings if possible, and mention the second bay.\nCopy the \
                     grid operator on the reply so they see the date.\nIf she has not answered \
                     by Thursday, remind her once.\nKeep it short and friendly.\nThen note \
                     the date in the matter.\nAnd book the room.",
                );
                a
            },
        ),
        (
            "act-quick-sent",
            "v0.10.2: a one-tap action sent: the turn shows, the buttons wait",
            {
                let mut a = chat(demo::snapshot(), Some(Family::Conversation), &|_| {});
                let _ = a.update(Message::Quick(0));
                pin(&mut a);
                a
            },
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use daily_core::matters::{MatterSource, MatterState};

    fn matter(kinds: &[S]) -> Matter {
        let mut m: Matter = serde_json::from_value(serde_json::json!({
            "id": "m", "title": "Harbor Street depot", "status": "ok", "state": "active",
            "priority": 1, "updated_at": "2026-12-10T08:00:00Z"
        }))
        .unwrap();
        // A `pr` / `issue` here is a real one (`owner/repo#N`).
        m.sources = kinds
            .iter()
            .map(|&kind| MatterSource {
                kind,
                reference: if matches!(kind, S::Pr | S::Issue) {
                    "example/app#12".into()
                } else {
                    "r".into()
                },
                label: "l".into(),
                url: None,
                source_id: None,
            })
            .collect();
        assert_eq!(m.state, MatterState::Active);
        m
    }

    fn labels(m: &Matter) -> Vec<String> {
        for_matter(m).into_iter().map(|a| a.label).collect()
    }

    #[test]
    fn defaults_follow_the_matters_kind() {
        let conv = [
            "Draft a reply",
            "Gather missing context",
            "Propose 2–3 options",
            "Prepare a ready action",
        ];
        assert_eq!(labels(&matter(&[S::Mail])), conv);
        assert_eq!(labels(&matter(&[S::Discord])), conv);
        assert_eq!(labels(&matter(&[S::Arc, S::Thread])), conv);
        let code = [
            "Summarize & review",
            "Draft a comment",
            "Propose next steps",
            "Prepare a ready action",
        ];
        assert_eq!(labels(&matter(&[S::Pr])), code);
        assert_eq!(labels(&matter(&[S::Doc, S::Issue, S::Mail])), code);
        let other = [
            "Dig up context",
            "Propose 2–3 options",
            "Draft a follow-up",
            "Prepare a ready action",
        ];
        assert_eq!(labels(&matter(&[])), other);
        assert_eq!(labels(&matter(&[S::Event, S::Mail])), other);
        assert_eq!(labels(&matter(&[S::Arc, S::Doc])), other);
        // Every default has a real instruction.
        for f in [Family::Conversation, Family::Code, Family::Other] {
            assert!(
                defaults(f)
                    .iter()
                    .all(|(l, p)| !l.is_empty() && p.len() > 20)
            );
        }
    }

    fn src(kind: S, reference: &str, url: Option<&str>, source_id: Option<&str>) -> MatterSource {
        MatterSource {
            kind,
            reference: reference.into(),
            label: "l".into(),
            url: url.map(Into::into),
            source_id: source_id.map(Into::into),
        }
    }

    fn with(sources: Vec<MatterSource>, tags: &[&str]) -> Matter {
        let mut m = matter(&[]);
        m.sources = sources;
        m.tags = tags.iter().map(|t| (*t).to_owned()).collect();
        m
    }

    /// v0.10.4 regression: the PR / issue set only for real code-host PRs and
    /// issues, decided by the source fields, never by tags or text.
    #[test]
    fn code_actions_only_for_real_prs_and_issues() {
        // An email matter tagged like a project, with a loose "issue" ref.
        let mail = with(
            vec![
                src(S::Issue, "#bess", None, None),
                src(S::Mail, "msg-1", None, None),
            ],
            &["#bess", "#resilion"],
        );
        assert_eq!(family(&mail), Family::Conversation);
        assert_eq!(labels(&mail)[0], "Draft a reply");
        // A project: arc + doc + an "issue" that is a ticket name, PR-ish tags.
        let project = with(
            vec![
                src(
                    S::Arc,
                    "site:s-7",
                    Some("https://projects.example.invalid/sites/s-7"),
                    None,
                ),
                src(S::Issue, "grid connection delay", None, None),
                src(
                    S::Pr,
                    "PR-review",
                    Some("https://docs.example.invalid/pr/review"),
                    None,
                ),
                src(S::Doc, "plan", None, None),
            ],
            &["pr", "github", "issue"],
        );
        assert_eq!(family(&project), Family::Other);
        // A declared non-code source whose ids look like PRs.
        let tickets = with(vec![src(S::Other, "PR-123", None, Some("tickets"))], &[]);
        assert_eq!(family(&tickets), Family::Other);
        // A calendar matter.
        let cal = with(vec![src(S::Event, "ev-1", None, None)], &["bess"]);
        assert_eq!(family(&cal), Family::Other);
        assert_eq!(labels(&cal)[0], "Dig up context");
        // A real PR (legacy ref), a real issue (by its link), a new-style
        // GitHub ref, and a merge request link.
        let pr = with(vec![src(S::Pr, "example/app#412", None, None)], &["bess"]);
        assert_eq!(family(&pr), Family::Code);
        assert_eq!(labels(&pr)[0], "Summarize & review");
        let issue = with(
            vec![src(
                S::Issue,
                "meter export",
                Some("https://code.example.com/example/app/issues/398"),
                None,
            )],
            &[],
        );
        assert_eq!(family(&issue), Family::Code);
        let new_style = with(
            vec![src(S::Other, "example/app#7", None, Some("github"))],
            &[],
        );
        assert_eq!(family(&new_style), Family::Code);
        let mr = with(
            vec![src(
                S::Pr,
                "mr",
                Some("https://git.example.com/group/repo/-/merge_requests/5?tab=diff"),
                None,
            )],
            &[],
        );
        assert_eq!(family(&mr), Family::Code);
        // Order still decides: a mail first wins over a real PR after it.
        let mail_then_pr = with(
            vec![
                src(S::Mail, "msg-1", None, None),
                src(S::Pr, "example/app#412", None, None),
            ],
            &[],
        );
        assert_eq!(family(&mail_then_pr), Family::Conversation);
    }

    #[test]
    fn code_ref_shapes() {
        for r in ["example/app#1", "ex-org/app.rs#4096", "a_b/c#0"] {
            assert!(is_repo_number(r), "{r}");
        }
        for r in [
            "#12",
            "app#12",
            "example/app#",
            "example/app#12a",
            "a/b/c#1",
            "/x#1",
            "#bess",
        ] {
            assert!(!is_repo_number(r), "{r}");
        }
        for u in [
            "https://code.example.com/example/app/pull/412",
            "https://code.example.com/example/app/pulls/412/files",
            "https://code.example.com/example/app/issues/9#issuecomment-1",
        ] {
            assert!(is_code_url(u), "{u}");
        }
        for u in [
            "https://code.example.com/pull/412",
            "https://code.example.com/example/app/pull/",
            "https://code.example.com/example/app/pull/new",
            "https://example.com/blog/issues/the-pull-request",
            "ftp://code.example.com/example/app/pull/1",
            "",
        ] {
            assert!(!is_code_url(u), "{u}");
        }
    }

    #[test]
    fn agent_suggestions_replace_the_defaults() {
        let mut m = matter(&[S::Mail]);
        m.suggested_actions = (0..6)
            .map(|i| SuggestedAction {
                label: format!(" Call vendor {i} "),
                prompt: "Call them.".into(),
            })
            .chain([SuggestedAction {
                label: " ".into(),
                prompt: "x".into(),
            }])
            .collect();
        m.suggested_actions.insert(
            0,
            SuggestedAction {
                label: "  ".into(),
                prompt: "blank".into(),
            },
        );
        assert_eq!(
            labels(&m),
            [
                "Call vendor 0",
                "Call vendor 1",
                "Call vendor 2",
                "Call vendor 3"
            ]
        );
    }

    #[test]
    fn the_prompt_names_the_action_and_the_matter() {
        let m = matter(&[S::Mail]);
        let a = &for_matter(&m)[0];
        let p = prompt(a, &m.title);
        assert!(p.starts_with("Draft a reply for this matter: Harbor Street depot. "));
        assert!(p.ends_with("ready for me to approve."));
        // The instruction does not repeat the label.
        assert_eq!(p.matches("Draft a reply").count(), 1);
    }
}
