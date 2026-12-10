//! "Ongoing": the home. Daily is an abstraction layer over the user's agent:
//! the agent pushes *matters* (`daily ingest matters`), each a thing in
//! motion with a one-line status, a state, the next steps for the user and an
//! optional "Do it for me". This page shows them in the agent's order; the
//! detail view adds the full checklist, the Do-it preview and a collapsed
//! list of source chips (labels only: never mail bodies or issue text).
//!
//! Nothing here is fabricated locally: without pushed matters the page says
//! the agent fills it.

use super::sources::Ref;
use super::widgets::{clamp, faint, fit, label, mono, muted};
use super::{App, Message};
use crate::motion;
use crate::theme::{self, color, layout, radius, size, space};
use crate::ui::widgets::text;
use chrono::{DateTime, Datelike, Local, Utc};
use daily_core::Snapshot;
use daily_core::matters::{Matter, MatterState};
use iced::widget::{Column, Space, button, column, container, row};
use iced::{Alignment, Color, Element, Length};

/// Next steps shown on a home card.
const CARD_STEPS: usize = 3;
/// Two card columns from this content width.
const TWO_COLUMNS: f32 = 1040.0;

/// Matter indices in display order: agent priority (1 first), ties by most
/// recently updated; done matters only for 24 h after their last update.
pub fn order(snap: &Snapshot, now: DateTime<Utc>) -> Vec<u32> {
    let mut v: Vec<u32> = snap
        .matters
        .iter()
        .enumerate()
        .filter(|(_, m)| m.visible_at(now))
        .map(|(i, _)| i as u32)
        .collect();
    v.sort_by(|&a, &b| {
        let (a, b) = (&snap.matters[a as usize], &snap.matters[b as usize]);
        // v0.10.4: not done first, then rarity (legendary first), then the
        // agent's priority, ties by id. v0.8.1: never `updated_at` or the
        // status: a background push must not shuffle the cards.
        (a.state == MatterState::Done)
            .cmp(&(b.state == MatterState::Done))
            .then(rarity_rank(a.rarity).cmp(&rarity_rank(b.rarity)))
            .then(a.priority.cmp(&b.priority))
            .then(a.id.cmp(&b.id))
    });
    v
}

/// Attention order of the rarity classes: legendary 0, epic 1, rare 2,
/// common 3 (the enum's own `Ord` is not this order).
pub fn rarity_rank(r: daily_core::matters::Rarity) -> u8 {
    use daily_core::matters::Rarity as R;
    match r {
        R::Legendary => 0,
        R::Epic => 1,
        R::Rare => 2,
        R::Common => 3,
    }
}

pub fn state_label(s: MatterState) -> &'static str {
    match s {
        MatterState::Active => "ACTIVE",
        MatterState::Waiting => "WAITING",
        MatterState::Blocked => "BLOCKED",
        MatterState::Done => "DONE",
    }
}

fn state_color(s: MatterState) -> Color {
    match s {
        MatterState::Active => color::OK.get(),
        MatterState::Waiting => color::ACCENT.get(),
        MatterState::Blocked => color::URGENT.get(),
        MatterState::Done => color::OK.get(),
    }
}

/// "just now", "12m ago", "3h ago", "2d ago".
pub fn ago(t: DateTime<Utc>, now: DateTime<Local>) -> String {
    let m = (now.with_timezone(&Utc) - t).num_minutes().max(0);
    match m {
        0 => "just now".into(),
        1..60 => format!("{m}m ago"),
        60..1440 => format!("{}h ago", m / 60),
        _ => format!("{}d ago", m / 1440),
    }
}

/// "Due today", "Due tomorrow", "Due Fri 11 Dec", "Overdue 2 d".
pub fn due_label(due: DateTime<Utc>, now: DateTime<Local>) -> String {
    let d = due.with_timezone(&Local).date_naive();
    let days = (d - now.date_naive()).num_days();
    match days {
        ..0 => format!("Overdue {} d", -days),
        0 => "Due today".into(),
        1 => "Due tomorrow".into(),
        _ => format!("Due {}", d.format("%a %-d %b")),
    }
}

/// A step's checkbox state: the user's local toggle wins over the agent's push.
pub fn step_done(app: &App, m: &Matter, i: usize) -> bool {
    let s = &m.next_steps[i];
    app.step_overrides
        .get(&(m.id.clone(), s.id.clone()))
        .copied()
        .unwrap_or(s.done)
}

/// Something for the user to do: an open step, a "Do it for me" offer, or an
/// agent proposal waiting on the matter. Done and informational matters are
/// not cards on home; they sit behind the "Nothing for you right now" footer.
pub fn actionable(app: &App, m: &Matter) -> bool {
    if m.state == MatterState::Done {
        return false;
    }
    m.do_it.is_some()
        || (0..m.next_steps.len()).any(|i| !step_done(app, m, i))
        || m.actions
            .iter()
            .any(|a| app.fixes.matter_status_of(&m.id, a) == super::fix::ActionStatus::Proposed)
        || app.fixes.list.iter().any(|f| {
            f.target.kind == super::fix::Kind::Matter
                && f.target.id == m.id
                && matches!(f.state, super::fix::State::Proposal { .. })
        })
}

/// The matter's own actions (`actions[]` of the matter push) as generic
/// action cards; dismissed ones are left out. `None` when there are none.
pub fn action_cards(app: &App, mi: u32) -> Option<Element<'_, Message>> {
    use super::fix::{ActionStatus, Slot, action_card};
    let m = app.snap.matters.get(mi as usize)?;
    let mut c = Column::new().spacing(space::SM);
    let mut any = false;
    for (ai, a) in m.actions.iter().enumerate() {
        if app.fixes.matter_status_of(&m.id, a) == ActionStatus::Dismissed {
            continue;
        }
        any = true;
        c = c.push(action_card(
            &app.fixes,
            Slot::Matter(mi, ai),
            &m.id,
            a,
            app.clock.boot,
            app.clock.now,
        ));
    }
    any.then(|| c.into())
}

/// Home split: (actionable, the rest), both in display order.
pub fn split(app: &App) -> (Vec<u32>, Vec<u32>) {
    let (mut list, quiet) = split_fresh(app);
    // The order shown is the settled one (App::settle_order): cards it does
    // not know yet go last, in priority order.
    let at = |i: &u32| {
        let id = &app.snap.matters[*i as usize].id;
        app.card_order
            .iter()
            .position(|x| x == id)
            .unwrap_or(usize::MAX)
    };
    list.sort_by_key(at);
    (list, quiet)
}

/// The cards in the agent's priority order (ties by id), and the quiet
/// matters, as of this snapshot.
pub fn split_fresh(app: &App) -> (Vec<u32>, Vec<u32>) {
    // Indices can outlive a snapshot swap until the next rebuild: skip those.
    app.derived
        .ongoing
        .iter()
        .filter(|&&i| (i as usize) < app.snap.matters.len())
        // Snoozed matters sit in their own section (v0.10.0).
        .filter(|&&i| !app.is_snoozed(&app.snap.matters[i as usize].id))
        .partition(|&&i| actionable(app, &app.snap.matters[i as usize]))
}

/// The matter's rarity (v0.8.3): its name in the rarity colour, small caps
/// on a faint tint of it with a 1px border in the colour.
pub fn rarity_badge<'a>(r: daily_core::matters::Rarity) -> Element<'a, Message> {
    container(
        text(theme::rarity_label(r).to_uppercase())
            .size(size::SMALL)
            .font(theme::MONO_BOLD)
            .color(theme::rarity_color(r))
            .wrapping(text::Wrapping::None),
    )
    .padding([space::XXS, space::SM])
    .style(theme::rarity_badge(r))
    .into()
}

fn state_chip<'a>(s: MatterState) -> Element<'a, Message> {
    let c = state_color(s);
    container(
        text(state_label(s))
            .size(size::SMALL)
            .font(theme::MONO_BOLD)
            .color(c),
    )
    .padding([space::XXS, space::SM])
    .style(theme::pill(c))
    .into()
}

/// Thin progress bar (flat fill) with the phase label before it.
fn progress<'a>(phase: Option<&'a str>, p: Option<f32>) -> Option<Element<'a, Message>> {
    if phase.is_none() && p.is_none() {
        return None;
    }
    let mut r = row![].spacing(space::MD).align_y(Alignment::Center);
    if let Some(ph) = phase {
        r = r.push(
            container(fit(
                ph,
                size::SMALL.get(),
                theme::SANS_SEMIBOLD.get(),
                color::TEXT_MUTED.get(),
            ))
            .width(Length::FillPortion(2)),
        );
    }
    if let Some(p) = p {
        let p = p.clamp(0.0, 1.0);
        let fill = (p * 1000.0).round() as u16;
        let track = container(row![
            container(Space::new())
                .width(Length::FillPortion(fill.max(1)))
                .height(Length::Fixed(layout::PROGRESS_H))
                .style(theme::agent_segment),
            Space::new().width(Length::FillPortion((1000 - fill).max(1))),
        ])
        .width(Length::FillPortion(3))
        .height(Length::Fixed(layout::PROGRESS_H))
        .style(theme::agent_track);
        r = r.push(track).push(
            mono(format!("{:>3}%", (p * 100.0).round() as u32))
                .size(size::SMALL)
                .color(color::TEXT_FAINT),
        );
    }
    Some(r.into())
}

/// "Blocked: …" (orange) or "Waiting on …" (violet), if any.
fn blocker<'a>(m: &'a Matter) -> Option<Element<'a, Message>> {
    if let Some(b) = m.blocking.as_deref().filter(|s| !s.trim().is_empty()) {
        return Some(
            row![
                text("Blocked")
                    .size(size::SMALL)
                    .font(theme::SANS_SEMIBOLD)
                    .color(color::URGENT),
                fit(b, size::SMALL.get(), theme::SANS.get(), color::TEXT.get()),
            ]
            .spacing(space::SM)
            .align_y(Alignment::Center)
            .into(),
        );
    }
    m.waiting_on
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(|w| {
            row![
                text("Waiting on")
                    .size(size::SMALL)
                    .font(theme::SANS_SEMIBOLD)
                    .color(color::ACCENT),
                fit(w, size::SMALL.get(), theme::SANS.get(), color::TEXT.get()),
            ]
            .spacing(space::SM)
            .align_y(Alignment::Center)
            .into()
        })
}

fn checkbox<'a>(done: bool) -> Element<'a, Message> {
    let mark: Element<'a, Message> = if done {
        text("✓")
            .size(size::SMALL)
            .color(color::TEXT_ON_ACCENT)
            .into()
    } else {
        text("").into()
    };
    container(mark)
        .center_x(Length::Fixed(layout::CHECK))
        .center_y(Length::Fixed(layout::CHECK))
        .style(theme::checkbox(done))
        .into()
}

/// One next step: checkbox + text (+ its own "Do it" when the agent offers one).
fn step_row<'a>(
    app: &'a App,
    mi: u32,
    m: &'a Matter,
    si: usize,
    wide: bool,
) -> Element<'a, Message> {
    let s = &m.next_steps[si];
    let done = step_done(app, m, si);
    let p = app.step_progress(&m.id, &s.id);
    // Ticked: the line draws in; unticked: it retracts.
    let strike = if done { p } else { 1.0 - p };
    let tone = if done {
        motion::Lerp::lerp(
            color::TEXT.get(),
            color::TEXT_FAINT.get(),
            p.clamp(0.0, 1.0),
        )
    } else {
        motion::Lerp::lerp(
            color::TEXT_FAINT.get(),
            color::TEXT.get(),
            p.clamp(0.0, 1.0),
        )
    };
    let txt: Element<'a, Message> = if wide {
        row![
            super::anim::strike(
                text(s.text.as_str()).size(size::BODY).color(tone),
                strike,
                color::TEXT_FAINT.get()
            ),
            Space::new().width(Length::Fill)
        ]
        .width(Length::Fill)
        .into()
    } else {
        // Struck over the shortened text only.
        super::widgets::fit_struck(
            &s.text,
            size::SMALL.get(),
            tone,
            strike,
            color::TEXT_FAINT.get(),
        )
    };
    if !wide {
        // Cards: the box marks the step done.
        return row![
            button(checkbox(done))
                .padding(0)
                .style(theme::button_link)
                .on_press(Message::StepToggle(mi, si as u32)),
            txt,
        ]
        .spacing(space::MD)
        .align_y(Alignment::Center)
        .into();
    }
    // Matter page: the left box picks steps for the agent ("Do selected");
    // done steps can't be picked. "Done" on the right is the user's own tick.
    let pick: Element<'a, Message> = if done {
        Space::new().width(layout::CHECK).into()
    } else {
        let on = app.step_select.contains(&(m.id.clone(), s.id.clone()));
        button(checkbox(on))
            .padding(0)
            .style(theme::button_link)
            .on_press(Message::StepSelect(mi, si as u32))
            .into()
    };
    let mut r = row![pick, txt]
        .spacing(space::MD)
        .align_y(Alignment::Center);
    if s.do_it && !done {
        // Locked while a run on the matter is in flight (v0.10.5).
        let go = matches!(app.offer(&m.id, true), super::Offer::Send)
            .then_some(Message::DoIt(mi, Some(si as u32)));
        r = r.push(if theme::quest() {
            super::quest_window::action("Do it", go)
        } else {
            button(text("Do it").size(size::SMALL).font(theme::SANS_SEMIBOLD))
                .padding([space::XS, space::MD])
                .style(theme::button_fix)
                .on_press_maybe(go)
                .into()
        });
    }
    r = r.push(
        button(
            row![
                checkbox(done),
                text(if done { "Done" } else { "Mark done" })
                    .size(size::SMALL)
                    .color(if done {
                        color::TEXT_MUTED
                    } else {
                        color::TEXT_FAINT
                    }),
            ]
            .spacing(space::SM)
            .align_y(Alignment::Center),
        )
        .padding([space::XS, space::SM])
        .style(theme::button_link)
        .on_press(Message::StepToggle(mi, si as u32)),
    );
    r.into()
}

/// The primary "Do it for me" and Act. While a request on the matter is in
/// flight the primary is "Open", which shows it, and a working line sits
/// above the buttons; once it is done, failed or needs you the buttons are
/// back and the line says how it went (v0.8.0, v0.8.1).
fn actions<'a>(app: &'a App, mi: u32, m: &'a Matter) -> Element<'a, Message> {
    run_buttons(app, mi, m, app.matter_run(&m.id).as_ref())
}

/// The run line for `m`, if it has a run to show (full card width, above
/// the buttons).
fn run_status<'a>(app: &'a App, m: &Matter) -> Option<Element<'a, Message>> {
    app.matter_run(&m.id).map(|r| run_line(app, r))
}

/// How the matter's run is going: a calm sweep while it works (static when
/// motion is reduced), else one line in the state's colour.
fn run_line<'a>(app: &'a App, r: super::MatterRun) -> Element<'a, Message> {
    use super::RunPhase as P;
    let (label, tone) = match r.phase {
        P::Working => ("Working on it", color::ACCENT),
        P::NeedsYou => ("Needs you", color::URGENT),
        P::Done => ("Done", color::OK),
        P::Failed => ("Failed", color::URGENT),
    };
    let mut line = row![
        text(label)
            .size(size::SMALL)
            .font(theme::SANS_SEMIBOLD)
            .color(tone)
            .wrapping(text::Wrapping::None),
    ]
    .spacing(space::SM)
    .align_y(Alignment::Center);
    if r.phase == P::Working {
        return column![line, super::fix::sweep(r.since, app.clock.now)]
            .spacing(space::SM)
            .into();
    }
    if let Some(d) = r.detail {
        // The agent's summary is Markdown (or its stated format): inline
        // styling renders, on one line with "…" (v0.10.4).
        let format = app
            .tray
            .formats
            .get(&r.request_id)
            .copied()
            .unwrap_or_default();
        line = line.push(super::rich::fit_line(
            super::rich::line(&d, format),
            size::SMALL.get(),
            color::TEXT_MUTED.get(),
        ));
    }
    line.into()
}

fn run_buttons<'a>(
    app: &App,
    mi: u32,
    m: &'a Matter,
    run: Option<&super::MatterRun>,
) -> Element<'a, Message> {
    use super::RunPhase as P;
    let mut r = row![].spacing(space::SM).align_y(Alignment::Center);
    if let Some(run) = run.filter(|r| r.phase == P::Working) {
        r = r.push(
            button(
                text("Open")
                    .size(size::SMALL)
                    .font(theme::SANS_SEMIBOLD)
                    .wrapping(text::Wrapping::None),
            )
            .padding([space::SM, space::LG])
            .style(theme::button_cta)
            .on_press(Message::OpenRun(run.request_id.clone())),
        );
    } else if let Some(d) = &m.do_it {
        // A reply or proposal waits: the offer opens it (v0.10.5).
        let review = matches!(app.offer(&m.id, false), super::Offer::Review(_));
        let label_text = if review {
            super::names::REVIEW.to_owned()
        } else {
            super::names::do_it(&d.label)
        };
        let accept = super::names::is_accept(&label_text);
        let b = button(
            text(label_text)
                .size(size::SMALL)
                .font(theme::SANS_SEMIBOLD)
                .wrapping(text::Wrapping::None),
        )
        .padding([space::SM, space::LG])
        .style(theme::button_cta)
        .on_press(Message::DoIt(mi, None));
        r = r.push(if accept {
            super::quest_window::tip(b, super::names::ACCEPT_TIP)
        } else {
            b.into()
        });
    }
    // Act is the primary when nothing else is: no offer and no run to open.
    let act_primary = m.do_it.is_none() && !run.is_some_and(|r| r.phase == P::Working);
    r = r.push(super::fix::act_button(
        Message::ActFor(super::FixSubject::Matter(mi)),
        act_primary,
    ));
    // The user's own close: calm, at the far end, always one line and as
    // tall as "Do it for me" ("Resolve" when the full label can't fit).
    if m.state != MatterState::Done {
        // Snooze (v0.10.0): put it away until later.
        r = r.push(super::snooze::button_classic(app, mi, m));
        r = r.push(
            container(
                iced::widget::responsive(move |area| {
                    container(
                        button(
                            text(resolve_label(area.width))
                                .size(size::SMALL)
                                .wrapping(text::Wrapping::None),
                        )
                        .padding([space::SM, space::MD])
                        .style(theme::button_ghost)
                        .on_press(Message::Resolve(mi)),
                    )
                    .align_right(Length::Fill)
                    .into()
                })
                .height(Length::Fixed(button_height())),
            )
            .width(Length::Fill)
            .clip(true),
        );
    }
    r.width(Length::Fill).into()
}

/// A one-line SMALL button with `[space::SM, _]` padding: the row's height.
pub fn button_height() -> f32 {
    (size::SMALL * super::widgets::LINE).ceil() + 2.0 * space::SM
}

/// Width a ghost button with `label` needs (conservative estimate).
fn ghost_width(label: &str) -> f32 {
    label.chars().count() as f32 * size::SMALL * super::widgets::ADVANCE_SANS
        + 2.0 * space::MD
        + 2.0
}

/// "Mark resolved" when it fits `width`, else "Resolve" (never wraps).
/// Quest: "Complete".
pub fn resolve_label(width: f32) -> &'static str {
    super::names::resolve(width >= ghost_width("Mark resolved"))
}

fn meta_line<'a>(app: &'a App, m: &'a Matter) -> Element<'a, Message> {
    let mut r = row![].spacing(space::MD).align_y(Alignment::Center);
    if let Some(d) = m.due {
        let s = due_label(d, app.now);
        let c = if s.starts_with("Overdue") || s == "Due today" {
            color::ACCENT
        } else {
            color::TEXT_MUTED
        };
        r = r.push(mono(s).size(size::SMALL).color(c));
    }
    r.push(
        mono(format!("updated {}", ago(m.updated_at, app.now)))
            .size(size::SMALL)
            .color(color::TEXT_FAINT),
    )
    .into()
}

/// A home card (with the keyboard focus ring when it has the focus).
fn card<'a>(app: &'a App, mi: u32) -> Element<'a, Message> {
    let m = &app.snap.matters[mi as usize];
    let on = app.find.focus.as_deref() == Some(m.id.as_str());
    super::find::mark(app, &m.id, super::find::ring(card_of(app, mi, m), on))
}

/// The card for `m` (`mi` its index, for the card's messages).
fn card_of<'a>(app: &'a App, mi: u32, m: &'a Matter) -> Element<'a, Message> {
    let done = m.state == MatterState::Done;
    let mut head = row![state_chip(m.state), rarity_badge(m.rarity)]
        .spacing(space::SM)
        .align_y(Alignment::Center);
    for t in m.tags.iter().take(2) {
        head = head.push(faint(format!("#{t}")).size(size::SMALL));
    }
    head = head
        .push(Space::new().width(Length::Fill))
        .push(meta_line(app, m));
    if theme::quest() && !done {
        head = head.push(super::snooze::chip_quest(mi));
    }
    let ink = if done {
        color::TEXT_MUTED.get()
    } else {
        color::TEXT.get()
    };
    // While searching: the matched characters lit (v0.10.0).
    let hit = app.find.out.hits.get(&m.id);
    let head_line: Element<'a, Message> = match hit.filter(|h| !h.title.is_empty()) {
        Some(h) => super::find::lit(
            &m.title,
            &h.title,
            size::BODY.get(),
            theme::SANS_SEMIBOLD.get(),
            theme::SANS_BOLD.get(),
            ink,
        ),
        None => super::widgets::clamp_in(
            &m.title,
            size::BODY.get(),
            theme::SANS_SEMIBOLD.get(),
            ink,
            2,
        ),
    };
    let mut title = column![
        head_line,
        clamp(&m.status, size::BODY.get(), color::TEXT_MUTED.get(), 2),
    ]
    .spacing(space::XS);
    if let Some(l) = hit.and_then(super::find::hit_line) {
        title = title.push(l);
    }
    let title: Element<'a, Message> = title.into();
    // Quest: the quest marker ("!" / "?") left of the title (v0.9.0).
    let title = match super::marker::of(app, m).filter(|_| theme::quest()) {
        Some(mk) => row![super::marker::view(mk), title]
            .spacing(space::SM)
            .align_y(Alignment::Start)
            .into(),
        None => title,
    };
    let mut c = column![head, title].spacing(space::MD);
    if let Some(p) = progress(m.phase.as_deref(), m.progress()) {
        c = c.push(p);
    }
    if let Some(b) = blocker(m) {
        c = c.push(b);
    }
    let open: Vec<usize> = (0..m.next_steps.len()).collect();
    if !open.is_empty() {
        let mut steps = Column::new().spacing(space::XS);
        for &si in open.iter().take(CARD_STEPS) {
            steps = steps.push(step_row(app, mi, m, si, false));
        }
        if open.len() > CARD_STEPS {
            steps = steps
                .push(faint(format!("+{} more steps", open.len() - CARD_STEPS)).size(size::SMALL));
        }
        c = c.push(steps);
    }
    if theme::quest() {
        // Quest: a small window, its buttons in the footer bar.
        if !done && let Some(l) = run_status(app, m) {
            c = c.push(l);
        }
        let foot = (!done).then(|| quest_footer(app, mi, m, true));
        let el = button(super::quest_window::card_window(c, foot))
            .padding(0)
            .width(Length::Fill)
            .style(theme::button_link)
            .on_press(Message::OpenMatter(mi));
        return super::press::hover_edge(el, 0.0);
    }
    if !done {
        if let Some(l) = run_status(app, m) {
            c = c.push(l);
        }
        c = c.push(
            row![
                // Fills the row: "Mark resolved" takes the room up to Details.
                actions(app, mi, m),
                button(text("Details →").size(size::SMALL).color(color::ACCENT))
                    .padding(0)
                    .style(theme::button_link)
                    .on_press(Message::OpenMatter(mi)),
            ]
            .spacing(space::LG)
            .align_y(Alignment::Center),
        );
    }
    let body = container(c).padding(space::XL).width(Length::Fill).style(
        if m.state == MatterState::Blocked {
            theme::card_accent
        } else {
            theme::card
        },
    );
    // Done matters read muted (title, no actions) and leave after 24 h.
    let el = button(body)
        .padding(0)
        .width(Length::Fill)
        .style(theme::button_link)
        .on_press(Message::OpenMatter(mi));
    super::press::hover_edge(el, radius::LG)
}

/// Placeholder matter cards while the first matters are on their way.
fn skeleton_cards<'a>() -> Element<'a, Message> {
    let bar = |w: f32, h: f32| -> Element<'a, Message> {
        row![
            container(Space::new())
                .width(Length::FillPortion((w * 100.0) as u16))
                .height(Length::Fixed(h))
                .style(theme::skeleton),
            Space::new().width(Length::FillPortion(((1.0 - w) * 100.0).max(1.0) as u16)),
        ]
        .into()
    };
    let card = |w: f32| -> Element<'a, Message> {
        container(
            column![
                bar(0.14, size::SMALL.get()),
                bar(w, size::BODY.get()),
                bar(w * 0.8, size::SMALL.get()),
                bar(0.9, 4.0),
                bar(0.55, size::SMALL.get()),
                bar(0.45, size::SMALL.get()),
            ]
            .spacing(space::MD),
        )
        .padding(space::LG)
        .width(Length::Fill)
        .style(theme::card)
        .into()
    };
    column![
        row![card(0.7), card(0.6)].spacing(space::LG),
        row![card(0.5), card(0.65)].spacing(space::LG),
    ]
    .spacing(space::LG)
    .into()
}

/// What Ongoing shows with no matters.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Empty {
    /// Data is on its way (a sync is running, or sources are waiting for their
    /// first sync): card-shaped skeletons instead of a wrong "empty".
    Loading,
    /// Nothing is coming: the empty state (`connect`: no agent is connected).
    Nothing { connect: bool },
}

pub(crate) fn when_empty(app: &App) -> Empty {
    if app.sync_gate(app.clock.now) == super::sync_now::Gate::Running {
        return Empty::Loading;
    }
    let synced = app.snap.sources.iter().any(|s| s.last_sync.is_some())
        || app.snap.declared.iter().any(|d| d.synced_at.is_some());
    // Only a source that will sync makes "not synced yet" mean "loading": a local source
    // that is on, or a declared one while an agent is connected to deliver it.
    let coming = app.snap.sources.iter().any(|s| s.enabled)
        || (!app.agent_missing && !app.snap.declared.is_empty());
    if !synced && coming {
        Empty::Loading
    } else {
        Empty::Nothing {
            connect: app.agent_missing,
        }
    }
}

fn empty_state<'a>(connect: bool) -> Element<'a, Message> {
    container(
        column![
            super::quest_frame::empty_title(if theme::quest() {
                // B: Ongoing is the Quest Log in the Quest look.
                "Nothing in your Quest Log yet"
            } else {
                "Nothing ongoing yet"
            }),
            muted(
                "Your agent fills this page: the matters it is following across mail, sites, \
                 code and chat, each with its status and the next steps for you.",
            )
            .font(theme::SANS)
            .center()
            .width(Length::Fixed(layout::EMPTY_W)),
            faint(if connect {
                "Connect your agent in Settings to fill it."
            } else {
                "It pushes them with nod ingest matters. Quest! shows nothing it made up."
            })
            .font(theme::SANS)
            .size(size::SMALL),
        ]
        .spacing(space::MD)
        .align_x(Alignment::Center),
    )
    .padding([space::XXXL, space::XL])
    .width(Length::Fill)
    .center_x(Length::Fill)
    .style(theme::card)
    .into()
}

pub fn header(app: &App) -> Option<super::page::Header<'_>> {
    // Quest: the matter page is a window that carries its own title plate.
    if theme::quest() && app.open_matter().is_some() {
        return None;
    }
    if let Some(mi) = app.open_matter() {
        let m = &app.snap.matters[mi as usize];
        let back = button(
            text(format!("← {}", super::names::ongoing()))
                .size(size::SMALL)
                .color(color::ACCENT),
        )
        .padding([space::XS, space::MD])
        .style(theme::chip(false))
        .on_press(Message::CloseMatter);
        return Some(super::page::Header {
            title: m.title.as_str(),
            subtitle: m.status.as_str().into(),
            actions: Some(back.into()),
        });
    }
    let mine = split(app).0;
    let n = mine.len();
    let needs = mine
        .iter()
        .filter(|&&i| app.snap.matters[i as usize].state == MatterState::Blocked)
        .count();
    let mut sub = date_title(app.now);
    if n > 0 {
        sub.push_str(&format!(" · {n} need{} you", if n == 1 { "s" } else { "" }));
    }
    if needs > 0 {
        sub.push_str(&format!(" · {needs} blocked"));
    }
    Some(super::page::Header {
        title: super::names::ongoing(),
        subtitle: sub.into(),
        // Find (v0.10.3): only once ⌘F opened it, and only with something to find.
        actions: (!app.derived.ongoing.is_empty())
            .then(|| super::find::search_field(app))
            .flatten(),
    })
}

pub fn view(app: &App) -> Element<'_, Message> {
    let p = app.matter_progress();
    if let Some(mi) = app.open_matter() {
        return super::anim::slide_from(
            detail(app, mi),
            p,
            color::BG.get(),
            motion::dist::SLIDE * 2.0,
        );
    }
    if app.matter_back {
        return super::anim::slide_from(
            list_view(app),
            p,
            color::BG.get(),
            -motion::dist::SLIDE * 2.0,
        );
    }
    list_view(app)
}

fn list_view(app: &App) -> Element<'_, Message> {
    if app.derived.ongoing.is_empty() {
        return match when_empty(app) {
            Empty::Loading => skeleton_cards(),
            Empty::Nothing { connect } => empty_state(connect),
        };
    }
    // Find (v0.10.3: no chips): the search on both lists.
    let (list, quiet) = split(app);
    let keep = |i: &u32| app.find.out.keeps(&app.snap.matters[*i as usize].id);
    let list: Vec<u32> = list.into_iter().filter(keep).collect();
    let quiet: Vec<u32> = quiet.into_iter().filter(keep).collect();
    let body = if app.find.out.active
        && list.is_empty()
        && quiet.is_empty()
        && app.snoozed_matches().is_empty()
    {
        super::find::empty_filter()
    } else {
        cards_view(app, list, quiet)
    };
    super::find::viewport(app, body)
}

fn cards_view(app: &App, list: Vec<u32>, quiet: Vec<u32>) -> Element<'_, Message> {
    let footer: Element<'_, Message> =
        column![quiet_footer(app, quiet), super::snooze::section(app)]
            .spacing(space::XS)
            .into();
    if list.is_empty() && app.find.out.active {
        // Filtering: the quiet matches are the result.
        return footer;
    }
    if list.is_empty() {
        return column![
            container(
                column![
                    text("Nothing needs you right now")
                        .size(size::BODY)
                        .font(theme::SANS_SEMIBOLD),
                    muted("Your agent is on it. New decisions and steps for you land here."),
                ]
                .spacing(space::SM)
                .align_x(Alignment::Center),
            )
            .padding(space::XXL)
            .center_x(Length::Fill)
            .style(theme::card),
            footer,
        ]
        .spacing(space::LG)
        .into();
    }
    // The rarity aura behind all the cards (v0.8.3), at their drawn places;
    // hidden while cards leave or glide (it would sit where they were).
    let moving = app.card_exit().is_some()
        || list
            .iter()
            .any(|&mi| app.card_move(&app.snap.matters[mi as usize].id).is_some());
    let items = list
        .iter()
        .map(|&mi| aura_item(app, &app.snap.matters[mi as usize]))
        .collect();
    let cards = iced::widget::responsive(move |area| {
        let two = area.width >= TWO_COLUMNS;
        // Grid position of index `i` (two columns fill row by row).
        let at = |i: usize| -> iced::Vector {
            if two {
                iced::Vector::new(
                    (i % 2) as f32 * (area.width + space::LG) / 2.0,
                    (i / 2) as f32 * motion::dist::CARD_ROW,
                )
            } else {
                iced::Vector::new(0.0, i as f32 * motion::dist::CARD_ROW)
            }
        };
        let cards: Vec<Element<'_, Message>> = match app.card_exit() {
            // Cards left: draw the old order, those fading out in place
            // (they take no input); the rest move once they are gone.
            Some(p) => app
                .card_prev
                .iter()
                .filter(|id| app.find.out.keeps(id))
                .filter_map(|id| {
                    if let Some(m) = app.card_leaving.iter().find(|m| &m.id == id) {
                        let c = super::anim::veiled(card_of(app, 0, m), p, color::BG.get());
                        return Some(super::shift::shift(c, true, |_| Some(iced::Vector::ZERO)));
                    }
                    let mi = app.snap.matters.iter().position(|m| &m.id == id)? as u32;
                    Some(measured(app, mi, card(app, mi), None))
                })
                .collect(),
            None => list
                .iter()
                .enumerate()
                .map(|(n, &mi)| {
                    let c = card(app, mi);
                    match app.card_move(&app.snap.matters[mi as usize].id) {
                        // Moved: glide from where it was drawn.
                        Some((p, super::CardFrom::Rect(r))) => measured(app, mi, c, Some((p, r))),
                        // Never drawn: from its old index (estimated rows).
                        Some((p, super::CardFrom::Index(from))) => {
                            let d = at(from) - at(n);
                            measured(app, mi, super::anim::offset(c, d * (1.0 - p)), None)
                        }
                        // New in this push: fade + rise in.
                        Some((p, super::CardFrom::New)) if p <= 0.0 => {
                            super::shift::shift(c, true, |_| None)
                        }
                        Some((p, super::CardFrom::New)) => {
                            measured(app, mi, super::anim::enter(c, p, color::BG.get()), None)
                        }
                        None => measured(
                            app,
                            mi,
                            super::anim::enter(c, app.card_progress(n.min(8)), color::BG.get()),
                            None,
                        ),
                    }
                })
                .collect(),
        };
        if two {
            // Two columns, filled row by row so priority reads left to right.
            let mut left = Column::new().spacing(space::LG).width(Length::Fill);
            let mut right = Column::new().spacing(space::LG).width(Length::Fill);
            for (i, c) in cards.into_iter().enumerate() {
                if i % 2 == 0 {
                    left = left.push(c);
                } else {
                    right = right.push(c);
                }
            }
            row![left, right].spacing(space::LG).into()
        } else {
            Column::with_children(cards).spacing(space::LG).into()
        }
    })
    .height(Length::Shrink);
    let cards = super::aura::layer(
        cards,
        items,
        &app.card_rects,
        app.clock.boot,
        app.clock.now,
        moving,
    );
    // The pointer over the cards holds their order (v0.8.1).
    let cards = iced::widget::mouse_area(cards)
        .on_enter(Message::CardsHover(true))
        .on_exit(Message::CardsHover(false));
    column![cards, footer].spacing(space::LG).into()
}

/// Card `mi` drawn where it is laid out (and its place recorded), or on its
/// way from `glide.1` (progress `glide.0`).
fn measured<'a>(
    app: &'a App,
    mi: u32,
    el: Element<'a, Message>,
    glide: Option<(f32, iced::Rectangle)>,
) -> Element<'a, Message> {
    let id = app.snap.matters[mi as usize].id.as_str();
    super::shift::shift(el, false, move |b| {
        app.note_rect(id, b);
        Some(match glide {
            Some((p, from)) => iced::Vector::new(from.x - b.x, from.y - b.y) * (1.0 - p),
            None => iced::Vector::ZERO,
        })
    })
}

/// "Nothing for you right now (N)": done and informational matters, collapsed.
fn quiet_footer(app: &App, quiet: Vec<u32>) -> Element<'_, Message> {
    if quiet.is_empty() {
        return Space::new().into();
    }
    let open = app.quiet_shown();
    let toggle = button(
        row![
            text(if open { "▾" } else { "▸" })
                .size(size::SMALL)
                .color(color::TEXT_FAINT),
            text(format!("Nothing for you right now ({})", quiet.len()))
                .size(size::SMALL)
                .color(color::TEXT_MUTED),
        ]
        .spacing(space::SM)
        .align_y(Alignment::Center),
    )
    .padding([space::SM, space::MD])
    .style(theme::button_link)
    .on_press(Message::ToggleQuiet);
    let mut col = column![toggle].spacing(space::XS);
    if open {
        for mi in quiet {
            let m = &app.snap.matters[mi as usize];
            let focused = app.find.focus.as_deref() == Some(m.id.as_str());
            col = col.push(super::find::mark(
                app,
                &m.id,
                button(
                    row![
                        state_chip(m.state),
                        container(fit(
                            &m.title,
                            size::SMALL.get(),
                            theme::SANS_SEMIBOLD.get(),
                            color::TEXT.get()
                        ))
                        .width(Length::FillPortion(2)),
                        container(fit(
                            &m.status,
                            size::SMALL.get(),
                            theme::SANS.get(),
                            color::TEXT_MUTED.get()
                        ))
                        .width(Length::FillPortion(3)),
                        mono(ago(m.updated_at, app.now))
                            .size(size::SMALL)
                            .color(color::TEXT_FAINT)
                            .wrapping(text::Wrapping::None),
                    ]
                    .spacing(space::MD)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .padding([space::SM, space::MD])
                .style(theme::row_item(focused))
                .on_press(Message::OpenMatter(mi))
                .into(),
            ));
        }
    }
    col.into()
}

// --- Detail ------------------------------------------------------------------------

/// A source chip: the declared source's icon and label, then the ref's own
/// label; opens the item as read-only evidence. A ref to a source the agent
/// has not declared shows its label only.
fn source_chip<'a>(app: &App, mi: u32, si: usize, r: &Ref) -> Element<'a, Message> {
    let mut row_ = row![].spacing(space::SM).align_y(Alignment::Center);
    if let Some(d) = super::sources::source_of(app, r) {
        row_ = row_
            .push(super::icons::icon(d.icon, color::TEXT_MUTED.get()))
            .push(
                text(d.label.clone())
                    .size(size::SMALL)
                    .color(color::TEXT_MUTED),
            );
    }
    row_ = row_.push(
        text(r.label.clone())
            .size(size::SMALL)
            .wrapping(text::Wrapping::None),
    );
    button(row_)
        .padding([space::XS, space::MD])
        .style(theme::chip(false))
        .on_press(Message::OpenEvidence(mi, si as u32))
        .into()
}

/// A boxed block of the matter page: Classic draws `style`'s box; on the
/// Quest parchment the block stands free (the parchment is the page).
fn boxed<'a>(
    content: impl Into<Element<'a, Message>>,
    pad: f32,
    style: fn(&iced::Theme) -> container::Style,
) -> Element<'a, Message> {
    if theme::quest() {
        container(content).width(Length::Fill).into()
    } else {
        container(content)
            .padding(pad)
            .width(Length::Fill)
            .style(style)
            .into()
    }
}

/// A titled section: Classic's panel, or a Quest heading on the parchment.
fn titled<'a>(
    title: &'a str,
    action: Option<Element<'a, Message>>,
    body: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    if theme::quest() {
        super::quest_window::section(title, action, body)
    } else {
        super::widgets::section(title, action, body).into()
    }
}

/// A matter's aura: its rarity, pulsing while it works (0.8.1 working state).
pub(super) fn aura_item(app: &App, m: &daily_core::matters::Matter) -> super::aura::Item {
    super::aura::Item {
        id: m.id.clone(),
        rarity: m.rarity,
        working: app
            .matter_run(&m.id)
            .is_some_and(|r| r.phase == super::RunPhase::Working),
    }
}

/// The matter page. Quest: the same page inside a quest window (title plate
/// with the title, its status and the way back; parchment for the rest).
fn detail(app: &App, mi: u32) -> Element<'_, Message> {
    let body = detail_body(app, mi);
    if !theme::quest() {
        return body;
    }
    let m = &app.snap.matters[mi as usize];
    // Quest: a fixed window. The title plate (its X goes back to the Quest
    // Log), the parchment scrolls inside, the buttons sit in the footer bar.
    // The slim plate names where this window belongs; the matter's title
    // is the large heading on the parchment.
    let banner = super::quest_window::banner(super::names::ongoing(), Some(Message::CloseMatter));
    let sheet = iced::widget::scrollable(
        container(
            column![
                super::quest_window::title_block(&m.title, Some(m.status.clone())),
                body
            ]
            .spacing(space::LG),
        )
        .padding(iced::Padding::ZERO.right(space::LG)),
    )
    .style(theme::scrollbar)
    .height(Length::Fill);
    let win =
        super::quest_window::inner_window(banner, sheet, Some(quest_footer(app, mi, m, false)));
    container(
        // The window wears the matter's rarity aura (square, like its frame).
        // Its bloom stays within the margin round the window.
        container(super::aura::around_within(
            win,
            aura_item(app, m),
            0.0,
            space::SM,
            app.clock.boot,
            app.clock.now,
        ))
        .max_width(layout::CONTENT_MAX)
        .height(Length::Fill),
    )
    .padding(space::SM)
    .center_x(Length::Fill)
    .height(Length::Fill)
    .into()
}

/// Quest: the window's footer bar for matter `mi`: the agent's offer (or
/// Open while it works) and Act on the left; Complete (and on cards
/// Details) on the right. Same buttons and messages as Classic.
fn quest_footer<'a>(app: &'a App, mi: u32, m: &'a Matter, card: bool) -> Element<'a, Message> {
    use super::RunPhase as P;
    use super::quest_window::{action, action_tip, footer};
    let mut left = Vec::new();
    let working = app.matter_run(&m.id).filter(|r| r.phase == P::Working);
    // Act is secondary (the iron plate) next to the offer or Open (v0.10.2).
    let act_secondary = working.is_some() || m.do_it.is_some();
    match working {
        Some(run) => left.push(action(
            "Open",
            Some(Message::OpenRun(run.request_id.clone())),
        )),
        None => {
            if let Some(d) = &m.do_it {
                let review = matches!(app.offer(&m.id, false), super::Offer::Review(_));
                let l = if review {
                    super::names::REVIEW.to_owned()
                } else {
                    super::names::do_it(&d.label)
                };
                left.push(if super::names::is_accept(&l) {
                    action_tip(l, Some(Message::DoIt(mi, None)), super::names::ACCEPT_TIP)
                } else {
                    action(l, Some(Message::DoIt(mi, None)))
                });
            }
        }
    }
    let act = Some(Message::ActFor(super::FixSubject::Matter(mi)));
    left.push(if act_secondary {
        super::quest_window::action_secondary("Act", act)
    } else {
        action("Act", act)
    });
    let mut right = Vec::new();
    if m.state != MatterState::Done && !card {
        right.push(super::snooze::button_quest(app, mi, m));
    }
    if m.state != MatterState::Done {
        right.push(action(
            super::names::resolve(true),
            Some(Message::Resolve(mi)),
        ));
    }
    if card {
        right.push(action("Details", Some(Message::OpenMatter(mi))));
    }
    footer(left, right)
}

fn detail_body(app: &App, mi: u32) -> Element<'_, Message> {
    let m = &app.snap.matters[mi as usize];
    let mut head = row![state_chip(m.state), rarity_badge(m.rarity)]
        .spacing(space::SM)
        .align_y(Alignment::Center);
    for t in &m.tags {
        head = head.push(faint(format!("#{t}")).size(size::SMALL));
    }
    head = head
        .push(Space::new().width(Length::Fill))
        .push(meta_line(app, m));

    // Title and status are the page header.
    let mut top = column![head].spacing(space::MD);
    if let Some(p) = progress(m.phase.as_deref(), m.progress()) {
        top = top.push(p);
    }
    if let Some(b) = blocker(m) {
        top = top.push(b);
    }
    if let Some(l) = run_status(app, m) {
        top = top.push(l);
    }
    // Quest: the buttons live in the window's footer bar.
    if !theme::quest() {
        top = top.push(actions(app, mi, m));
    }

    let quest = theme::quest();
    let top = boxed(top, space::XL, theme::card_accent);
    // The panel wears the matter's rarity aura (v0.8.4), pulsing while it works.
    // Quest: the whole quest window wears it instead (see `detail`).
    let top = if quest {
        top
    } else {
        super::aura::around(
            top,
            aura_item(app, m),
            super::aura::CORNER,
            app.clock.boot,
            app.clock.now,
        )
    };
    let mut col = column![top].spacing(if quest { space::XL } else { space::LG });

    // Do it for me: exactly what the agent will do.
    if let Some(d) = &m.do_it {
        let what = column![
            text(d.preview.as_str()).size(size::BODY),
            faint("Your agent does this only after you press the button.").size(size::SMALL),
        ]
        .spacing(space::SM);
        col = col.push(if quest {
            super::quest_window::section(&super::names::do_it(&d.label), None, what)
        } else {
            container(column![label("DO IT FOR ME"), what].spacing(space::SM))
                .padding(space::LG)
                .width(Length::Fill)
                .style(theme::preview)
                .into()
        });
    }

    // The agent's actions on this matter: approve, edit, dismiss here.
    if let Some(cards) = action_cards(app, mi) {
        let waiting = m
            .actions
            .iter()
            .filter(|a| app.fixes.matter_status_of(&m.id, a) == super::fix::ActionStatus::Proposed)
            .count();
        col = col.push(titled(
            if quest { "Actions" } else { "ACTIONS" },
            (waiting > 0).then(|| faint(format!("{waiting} to approve")).into()),
            cards,
        ));
    }

    // Next steps, the full checklist.
    let mut steps = Column::new().spacing(space::SM);
    if m.next_steps.is_empty() {
        steps = steps.push(muted("No steps for you right now."));
    }
    for si in 0..m.next_steps.len() {
        steps = steps.push(step_row(app, mi, m, si, true));
    }
    // Do the picked steps, or all open ones when none is picked.
    let open = (0..m.next_steps.len())
        .filter(|&i| !step_done(app, m, i))
        .count();
    if open > 0 {
        let picked = (0..m.next_steps.len())
            .filter(|&i| {
                !step_done(app, m, i)
                    && app
                        .step_select
                        .contains(&(m.id.clone(), m.next_steps[i].id.clone()))
            })
            .count();
        // Locked while a run is in flight; a waiting reply opens (v0.10.5).
        let (label_text, go_msg) = match app.offer(&m.id, false) {
            super::Offer::Send => (
                super::names::do_selected(picked),
                Some(Message::DoIt(mi, None)),
            ),
            super::Offer::Working(_) => (super::names::WORKING.to_owned(), None),
            super::Offer::Review(_) => (
                super::names::REVIEW.to_owned(),
                Some(Message::DoIt(mi, None)),
            ),
        };
        let go: Element<'_, Message> = if quest {
            super::quest_window::action(label_text, go_msg)
        } else {
            button(
                text(label_text)
                    .size(size::SMALL)
                    .font(theme::SANS_SEMIBOLD),
            )
            .padding([space::SM, space::LG])
            .style(theme::button_primary)
            .on_press_maybe(go_msg)
            .into()
        };
        steps = steps.push(
            row![
                go,
                faint(if picked > 0 {
                    "Only the selected steps go to your agent."
                } else {
                    "Select steps on the left to send only those."
                })
                .size(size::SMALL),
            ]
            .spacing(space::MD)
            .align_y(Alignment::Center),
        );
    }
    let left_done = (0..m.next_steps.len())
        .filter(|&i| step_done(app, m, i))
        .count();
    col = col.push(titled(
        super::names::next_steps(),
        Some(faint(format!("{left_done}/{} done", m.next_steps.len())).into()),
        steps,
    ));

    // Sources: collapsed by default; reference chips only.
    let refs = super::sources::refs_of(&m.sources);
    if !refs.is_empty() {
        let open = app.sources_open;
        let toggle = button(
            row![
                text(if open { "▾" } else { "▸" })
                    .size(size::SMALL)
                    .color(color::TEXT_MUTED),
                label("SOURCES"),
                faint(format!("{}", refs.len())).size(size::SMALL),
                Space::new().width(Length::Fill),
                faint(if open {
                    "Hide"
                } else {
                    "What the agent looked at"
                })
                .size(size::SMALL),
            ]
            .spacing(space::SM)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([space::MD, space::LG])
        .style(theme::row_item(false))
        .on_press(Message::ToggleSources);
        let mut sc = column![toggle].spacing(space::SM);
        if open {
            sc = sc.push(
                container(
                    iced::widget::row(
                        refs.iter()
                            .enumerate()
                            .map(|(si, r)| source_chip(app, mi, si, r)),
                    )
                    .spacing(space::SM)
                    .wrap(),
                )
                .padding([0.0, space::LG]),
            );
        }
        col = col.push(boxed(sc, space::SM, theme::card));
    }
    col.into()
}

const WEEKDAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

/// "Tuesday 8 December".
pub fn date_title(now: DateTime<Local>) -> String {
    format!(
        "{} {} {}",
        WEEKDAYS[now.weekday().num_days_from_monday() as usize],
        now.day(),
        super::derived::MONTHS_LONG[now.month0() as usize]
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Quest: the matter page is a quest window with its own title plate (no
    /// page header); Classic keeps the page header. Same buttons, Quest names.
    #[test]
    fn quest_matter_page_is_a_window_with_quest_names() {
        use crate::theme::{Kind, set_kind};
        let mut a = super::super::snap::demo_app(super::super::demo::snapshot());
        let _ = a.update(Message::OpenMatter(0));
        assert!(a.open_matter().is_some());
        set_kind(Kind::Classic);
        assert!(header(&a).is_some());
        assert_eq!(resolve_label(400.0), "Mark resolved");
        assert!(!super::super::page::windowed(&a));
        set_kind(Kind::Quest);
        assert!(header(&a).is_none(), "the window carries the title");
        // ...and the shell does not frame it a second time.
        assert!(super::super::page::windowed(&a));
        let _ = view(&a);
        assert_eq!(resolve_label(400.0), "Complete");
        assert_eq!(resolve_label(10.0), "Complete");
        set_kind(Kind::Classic);
        // Back on the list, Quest keeps its page header.
        let _ = a.update(Message::CloseMatter);
        set_kind(Kind::Quest);
        assert!(header(&a).is_some());
        set_kind(Kind::Classic);
    }

    #[test]
    fn resolve_is_one_line_and_shortens_only_when_it_must() {
        assert_eq!(resolve_label(400.0), "Mark resolved");
        assert_eq!(resolve_label(ghost_width("Mark resolved")), "Mark resolved");
        assert_eq!(resolve_label(ghost_width("Mark resolved") - 1.0), "Resolve");
        assert_eq!(resolve_label(10.0), "Resolve");
        // Same height as the other one-line SMALL buttons in the row.
        assert_eq!(
            button_height(),
            (size::SMALL * super::super::widgets::LINE).ceil() + 2.0 * space::SM
        );
    }
    use chrono::{Duration, TimeZone};

    #[test]
    fn ago_and_due_are_short() {
        let now = Local.with_ymd_and_hms(2026, 12, 8, 9, 41, 0).unwrap();
        let u = now.with_timezone(&Utc);
        assert_eq!(ago(u - Duration::seconds(20), now), "just now");
        assert_eq!(ago(u - Duration::minutes(12), now), "12m ago");
        assert_eq!(ago(u - Duration::hours(3), now), "3h ago");
        assert_eq!(due_label(u, now), "Due today");
        assert_eq!(due_label(u + Duration::days(1), now), "Due tomorrow");
        assert_eq!(due_label(u - Duration::days(2), now), "Overdue 2 d");
        assert_eq!(due_label(u + Duration::days(3), now), "Due Fri 11 Dec");
    }

    /// v0.10.4: not done first, then legendary -> epic -> rare -> common,
    /// then the agent's priority, then id; updated_at / status never move it.
    #[test]
    fn order_is_rarity_first_and_stable() {
        use daily_core::matters::Rarity as R;
        let now = Utc::now();
        let mk = |id: &str, r: R, prio: u32, done: bool| {
            let mut m = super::super::snap_ui3::matter();
            m.id = id.into();
            m.rarity = r;
            m.priority = prio;
            m.updated_at = now;
            if done {
                m.state = MatterState::Done;
            }
            m
        };
        let mut snap = Snapshot {
            matters: vec![
                mk("c1", R::Common, 0, false),
                mk("done-leg", R::Legendary, 0, true),
                mk("r1", R::Rare, 1, false),
                mk("e2", R::Epic, 2, false),
                mk("l9", R::Legendary, 9, false),
                mk("e1", R::Epic, 1, false),
                mk("b-tie", R::Rare, 1, false),
            ],
            ..Default::default()
        };
        let ids = |s: &Snapshot| -> Vec<String> {
            order(s, now)
                .into_iter()
                .map(|i| s.matters[i as usize].id.clone())
                .collect()
        };
        let want = ["l9", "e1", "e2", "b-tie", "r1", "c1", "done-leg"];
        assert_eq!(ids(&snap), want);
        // Pushes that change updated_at, status and push order do not reshuffle.
        snap.matters.reverse();
        for (i, m) in snap.matters.iter_mut().enumerate() {
            m.updated_at = now - Duration::minutes(i as i64);
            m.status = format!("Status {i}");
        }
        assert_eq!(ids(&snap), want);
        assert!(rarity_rank(R::Legendary) < rarity_rank(R::Epic));
        assert!(rarity_rank(R::Rare) < rarity_rank(R::Common));
    }
}
