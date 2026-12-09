//! End-to-end tests against a fake `claude` shell script placed on the
//! search PATH. Nothing here runs the real CLI or touches real data.

use daily_ai::{
    AiError, AiRunner, ClaudeCli, Context, Job, JobEvent, JobOutput, MailInput, MemoryCache,
    RunCtl, event_inputs, mail_inputs,
};
use daily_core::{AiEngine, ItemRef, Priority, fixtures};
use serde_json::json;
use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// Records each call (args, stdin) and answers with `out.<n>` or `out`.
const RECORDING: &str = r#"n=$(cat "$D/count" 2>/dev/null || echo 0); n=$((n+1)); echo "$n" > "$D/count"
printf '%s\n' "$@" > "$D/args.$n"
cat > "$D/stdin.$n"
if [ -f "$D/out.$n" ]; then cat "$D/out.$n"; else cat "$D/out"; fi
"#;

struct Fake {
    dir: PathBuf,
}

impl Fake {
    fn new(body: &str) -> Self {
        static SEQ: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "daily-ai-fake-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("claude");
        std::fs::write(&script, format!("#!/bin/sh\nD='{}'\n{body}", dir.display())).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        Self { dir }
    }

    fn recording() -> Self {
        Self::new(RECORDING)
    }

    fn cli(&self) -> ClaudeCli {
        let mut path = OsString::from(&self.dir);
        path.push(":/usr/bin:/bin");
        ClaudeCli {
            bin: "claude".into(),
            search_path: Some(path),
            model: None,
            fast_model: None,
            timeout: Duration::from_secs(10),
            json_schema: true,
            repair: true,
            cache: None,
        }
    }

    fn put(&self, name: &str, content: &str) {
        std::fs::write(self.dir.join(name), content).unwrap();
    }

    fn get(&self, name: &str) -> String {
        std::fs::read_to_string(self.dir.join(name)).unwrap_or_default()
    }

    fn calls(&self) -> u32 {
        self.get("count").trim().parse().unwrap_or(0)
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn envelope(text: &str) -> String {
    json!({"type":"result","subtype":"success","is_error":false,"result":text}).to_string()
}

fn ctx() -> Context {
    Context {
        mail: mail_inputs(&fixtures::mail()),
        events: event_inputs(&fixtures::events()),
        pull_requests: fixtures::pull_requests(),
        issues: fixtures::issues(),
        now: fixtures::now(),
    }
}

fn priorities_answer() -> String {
    let items: Vec<_> = fixtures::mail()
        .iter()
        .enumerate()
        .map(|(i, m)| json!({"id": m.id, "score": if i == 0 { 92 } else { 20 }, "priority": if i == 0 { "urgent" } else { "low" }, "why": "Test reason"}))
        .collect();
    json!({ "items": items }).to_string()
}

#[test]
fn prioritize_through_the_engine_trait() {
    let f = Fake::recording();
    f.put("out", &envelope(&priorities_answer()));
    let mut cli = f.cli();
    cli.fast_model = Some("haiku".into());
    let mail = fixtures::mail();
    let insights = cli.prioritize(&mail).unwrap();
    assert_eq!(insights.len(), mail.len());
    assert_eq!(insights[0].priority, Priority::Urgent);
    assert_eq!(insights[0].item, ItemRef::Mail(mail[0].id.clone()));

    let args = f.get("args.1");
    assert!(args.starts_with("-p\n--output-format\njson\n"));
    assert!(args.contains("\n--tools\n\n"), "tools must be disabled");
    assert!(args.contains("--model\nhaiku\n"));
    assert!(args.contains("--json-schema\n"));
    let stdin = f.get("stdin.1");
    assert!(stdin.contains("<data>") && stdin.contains(&mail[0].subject));
}

#[test]
fn structured_output_wins_over_result_text() {
    let f = Fake::recording();
    let structured: serde_json::Value = serde_json::from_str(&priorities_answer()).unwrap();
    f.put(
        "out",
        &json!({"type":"result","subtype":"success","is_error":false,"result":"","structured_output":structured}).to_string(),
    );
    let out = f
        .cli()
        .run(
            &Job::Prioritize {
                mail: mail_inputs(&fixtures::mail()),
            },
            &mut RunCtl::default(),
        )
        .unwrap();
    assert!(matches!(out, JobOutput::Priorities(v) if v.len() == fixtures::mail().len()));
}

#[test]
fn big_inbox_is_batched() {
    let f = Fake::recording();
    // Every call gets all 30 ids back; each batch keeps only the ids it sent.
    let mut mail = Vec::new();
    for i in 0..30 {
        let mut m = MailInput::from(&fixtures::mail()[0]);
        m.id = format!("fixture-batch-{i}");
        mail.push(m);
    }
    let items: Vec<_> = mail
        .iter()
        .map(|m| json!({"id": m.id, "score": 50, "priority": "normal", "why": "x"}))
        .collect();
    f.put("out", &envelope(&json!(items).to_string()));
    let out = f
        .cli()
        .run(
            &Job::Prioritize { mail: mail.clone() },
            &mut RunCtl::default(),
        )
        .unwrap();
    assert_eq!(f.calls(), 2, "25 + 5");
    assert!(matches!(out, JobOutput::Priorities(v) if v.len() == 30));
}

#[test]
fn cache_skips_the_cli_unless_fresh() {
    let f = Fake::recording();
    f.put("out", &envelope(&priorities_answer()));
    let cache = Arc::new(MemoryCache::default());
    let cli = f.cli().with_cache(cache.clone());
    let job = Job::Prioritize {
        mail: mail_inputs(&fixtures::mail()),
    };
    let a = cli.run(&job, &mut RunCtl::default()).unwrap();
    let b = cli.run(&job, &mut RunCtl::default()).unwrap();
    assert_eq!(a, b);
    assert_eq!(f.calls(), 1);
    assert_eq!(cache.len(), 1);

    let mut fresh = RunCtl {
        fresh: true,
        ..RunCtl::default()
    };
    cli.run(&job, &mut fresh).unwrap();
    assert_eq!(f.calls(), 2);

    // A different model is a different key.
    cli.clone()
        .with_model("sonnet")
        .run(&job, &mut RunCtl::default())
        .unwrap();
    assert_eq!(f.calls(), 3);
}

#[test]
fn unparseable_answer_gets_one_repair_round() {
    let f = Fake::recording();
    f.put(
        "out.1",
        &envelope("Here is my assessment: everything is important!"),
    );
    f.put(
        "out.2",
        &envelope(r#"{"text":"Two meetings today.","priorities":[]}"#),
    );
    let cache = Arc::new(MemoryCache::default());
    let cli = f.cli().with_cache(cache.clone());
    let out = cli
        .run(&Job::DayOverview { ctx: ctx() }, &mut RunCtl::default())
        .unwrap();
    assert!(matches!(out, JobOutput::Overview(b) if b.text == "Two meetings today."));
    assert_eq!(f.calls(), 2);
    assert!(f.get("stdin.2").contains("Previous answer"));
    // The repaired answer is what gets cached.
    cli.run(&Job::DayOverview { ctx: ctx() }, &mut RunCtl::default())
        .unwrap();
    assert_eq!(f.calls(), 2);

    // Still garbage after repair: a parse error, not a loop.
    let g = Fake::recording();
    g.put("out", &envelope("nej"));
    let e = g
        .cli()
        .run(&Job::DayOverview { ctx: ctx() }, &mut RunCtl::default())
        .unwrap_err();
    assert!(matches!(e, AiError::Parse(_)));
    assert_eq!(g.calls(), 2);
}

/// "Let AI fix it" and AI-sheet assist run through the user's agent: no
/// local model call, a clear error instead.
#[test]
fn fix_and_assist_never_call_a_local_model() {
    let f = Fake::recording();
    let job = Job::Fix {
        task: "Fix the most important thing".into(),
        focus: None,
        ctx: ctx(),
    };
    let e = f.cli().run(&job, &mut RunCtl::default()).unwrap_err();
    assert!(matches!(e, AiError::AgentOnly(_)));
    assert!(e.to_string().contains("runs through your agent"));

    let m = MailInput::from(&fixtures::mail()[0]);
    let task = daily_core::AiTask {
        item: ItemRef::Mail(m.id.clone()),
        action: daily_core::AiAction::Summarize,
        title: m.subject.clone(),
        context: m.text().to_owned(),
        extra: String::new(),
    };
    let e = f.cli().assist(&task).unwrap_err();
    assert!(e.to_string().contains("runs through your agent"), "{e}");
    assert_eq!(f.calls(), 0, "claude was never started");
}

#[test]
fn draft_streams_partials_through_the_runner() {
    let f = Fake::recording();
    let lines = [
        json!({"type":"system","subtype":"init"}),
        json!({"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hi "}}}),
        json!({"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Anna!"}}}),
        json!({"type":"result","subtype":"success","is_error":false,"result":"Hi Anna!"}),
    ];
    let body: String = lines.iter().map(|l| format!("{l}\n")).collect();
    f.put("out", &body);

    let runner = AiRunner::new(f.cli(), 2, None);
    let mail = MailInput::from(&fixtures::mail()[0]);
    let h = runner.submit(Job::DraftReply {
        mail,
        instructions: Some("Say yes".into()),
    });
    let mut events = Vec::new();
    for ev in h.events().iter() {
        let last = ev.is_final();
        events.push(ev);
        if last {
            break;
        }
    }
    assert_eq!(
        events,
        [
            JobEvent::Started,
            JobEvent::Partial("Hi ".into()),
            JobEvent::Partial("Anna!".into()),
            JobEvent::Done(JobOutput::Draft("Hi Anna!".into())),
        ]
    );
    let args = f.get("args.1");
    assert!(args.contains("stream-json\n--verbose\n--include-partial-messages\n"));
    assert!(!args.contains("--json-schema"));
    assert!(f.get("stdin.1").contains("Say yes"));
}

#[test]
fn not_logged_in_is_setup_needed() {
    let f = Fake::new(
        r#"cat >/dev/null
echo '{"type":"result","subtype":"success","is_error":true,"result":"Not logged in · Please run /login"}'
exit 1
"#,
    );
    let e = f
        .cli()
        .run(&Job::DayOverview { ctx: ctx() }, &mut RunCtl::default())
        .unwrap_err();
    assert_eq!(e, AiError::SetupNeeded { tool: "claude" });
    // Through the shared trait it is "setup needed" for the claude tool.
    let mail = fixtures::mail();
    assert!(matches!(
        f.cli().prioritize(&mail),
        Err(daily_core::Error::SetupNeeded { ref tool, .. }) if tool == "claude"
    ));
}

#[test]
fn missing_cli_is_setup_needed() {
    let f = Fake::recording();
    let mut cli = f.cli();
    cli.search_path = Some(OsString::from("/usr/bin:/bin"));
    let e = cli
        .run(&Job::DayOverview { ctx: ctx() }, &mut RunCtl::default())
        .unwrap_err();
    assert!(e.is_setup_needed());
}

#[test]
fn cli_failure_reports_first_stderr_line() {
    let f = Fake::new(
        "cat >/dev/null\necho 'API Error: 529 Overloaded' >&2\necho 'detail line' >&2\nexit 2\n",
    );
    let e = f
        .cli()
        .run(&Job::DayOverview { ctx: ctx() }, &mut RunCtl::default())
        .unwrap_err();
    assert_eq!(e, AiError::Command("API Error: 529 Overloaded".into()));
}

#[test]
fn slow_cli_times_out() {
    let f = Fake::new("exec sleep 10\n");
    let mut cli = f.cli();
    cli.timeout = Duration::from_millis(200);
    let t = Instant::now();
    let e = cli
        .run(&Job::DayOverview { ctx: ctx() }, &mut RunCtl::default())
        .unwrap_err();
    assert!(matches!(e, AiError::Timeout(_)));
    assert!(t.elapsed() < Duration::from_secs(5));
}

#[test]
fn runner_cancels_running_and_queued_jobs() {
    // No wall-clock races: the fake marks its start atomically (rename) with its pid, then
    // execs a sleep far longer than any test run, and the CLI timeout is longer still. Only
    // a cancel can end the job; the outcome never depends on how loaded the machine is.
    let f = Fake::new(
        r#"echo $$ > "$D/started.$$.tmp" && mv "$D/started.$$.tmp" "$D/started.$$"
exec sleep 3600
"#,
    );
    let mut cli = f.cli();
    cli.timeout = Duration::from_secs(7200);
    let runner = AiRunner::new(cli, 1, None);
    let running = runner.submit(Job::DayOverview { ctx: ctx() });
    let queued = runner.submit(Job::DayOverview { ctx: ctx() });
    assert_eq!(running.events().recv().unwrap(), JobEvent::Started);
    // Wait (event-driven by the fake's marker, no deadline that decides the result) until
    // the running job's process exists, so the cancel below hits a live process.
    let started = || -> Vec<String> {
        std::fs::read_dir(&f.dir)
            .unwrap()
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|n| n.starts_with("started.") && !n.ends_with(".tmp"))
            .collect()
    };
    while started().is_empty() {
        std::thread::sleep(Duration::from_millis(10));
    }
    queued.cancel();
    running.cancel();
    assert_eq!(running.wait().unwrap_err(), AiError::Cancelled);
    assert_eq!(queued.wait().unwrap_err(), AiError::Cancelled);
    let marks = started();
    assert_eq!(marks.len(), 1, "the queued job never started a process");
    // The cancelled process was killed and reaped before wait() returned.
    let pid = std::fs::read_to_string(f.dir.join(&marks[0])).unwrap();
    let alive = std::process::Command::new("kill")
        .args(["-0", pid.trim()])
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap()
        .success();
    assert!(!alive, "the cancelled claude process is gone");
}

#[test]
fn runner_respects_the_concurrency_limit() {
    // Each fake process marks itself running, records how many were running
    // at that moment, lingers, then unmarks itself.
    let f = Fake::new(&format!(
        r#"touch "$D/run.$$"
ls "$D" | grep -c '^run\.' > "$D/peak.$$"
sleep 0.2
rm -f "$D/run.$$"
{RECORDING}"#
    ));
    f.put("out", &envelope(r#"{"text":"ok","priorities":[]}"#));
    let finished = Arc::new(AtomicU32::new(0));
    let sink_finished = finished.clone();
    let runner = AiRunner::new(
        f.cli(),
        2,
        Some(Arc::new(move |_, _, ev: &JobEvent| {
            if ev.is_final() {
                sink_finished.fetch_add(1, Ordering::Relaxed);
            }
        })),
    );
    let handles: Vec<_> = (0..5)
        .map(|_| runner.submit(Job::DayOverview { ctx: ctx() }))
        .collect();
    let mut ids: Vec<_> = handles.iter().map(|h| h.id()).collect();
    for h in handles {
        h.wait().unwrap();
    }
    let peak = std::fs::read_dir(&f.dir)
        .unwrap()
        .filter_map(|e| {
            let e = e.ok()?;
            let name = e.file_name().into_string().ok()?;
            name.starts_with("peak.").then(|| {
                std::fs::read_to_string(e.path())
                    .ok()?
                    .trim()
                    .parse::<u32>()
                    .ok()
            })?
        })
        .max()
        .unwrap();
    assert!((1..=2).contains(&peak), "peak {peak} processes");
    // (`count` in RECORDING is not atomic across concurrent processes, so it is not checked.)
    assert_eq!(finished.load(Ordering::Relaxed), 5);
    ids.dedup();
    assert_eq!(ids.len(), 5);
}

/// Swedish *input* on purpose: proves the AI reads Swedish mail and still
/// answers in English. Means "Contract for the pilot project" / "Hi! Can you
/// look at the contract before Friday? We need an answer."
fn swedish_mail() -> MailInput {
    let mut m = MailInput::from(&fixtures::mail()[0]);
    m.subject = "Avtal f\u{f6}r pilotprojektet".into(); // english-check: allow-swedish-fixture
    m.snippet = "Hej! Kan du titta p\u{e5} avtalet innan fredag?".into(); // english-check: allow-swedish-fixture
    m.with_body(
        "Hej! Kan du titta p\u{e5} avtalet innan fredag? Vi beh\u{f6}ver svar.", // english-check: allow-swedish-fixture
    )
}

#[test]
fn swedish_mail_gets_an_english_insight() {
    let f = Fake::recording();
    // First answer mirrors the input language; the rewrite is English.
    f.put(
        "out.1",
        &envelope(
            r#"{"summary":"Anna vill att du tittar p\u00e5 avtalet innan fredag.","key_points":[],"needs_reply":true,"suggested_action":null,"priority":"high"}"#, // english-check: allow-swedish-fixture
        ),
    );
    f.put(
        "out.2",
        &envelope(
            r#"{"summary":"Anna asks you to review the contract before Friday, or the pilot is postponed.","key_points":["Deadline: Friday"],"needs_reply":true,"suggested_action":"Review the contract and reply to Anna.","priority":"urgent"}"#,
        ),
    );
    let out = f
        .cli()
        .run(
            &Job::MailInsight {
                mail: swedish_mail(),
            },
            &mut RunCtl::default(),
        )
        .unwrap();
    let JobOutput::MailInsight(i) = out else {
        panic!("expected an insight")
    };
    assert!(i.summary.starts_with("Anna asks you"));
    assert!(!daily_ai::language::looks_non_english(&i.summary));
    assert_eq!(f.calls(), 2, "non-English answer got one rewrite round");
    // The Swedish input reached the model untouched, with the English rule.
    let stdin = f.get("stdin.1");
    assert!(stdin.contains("beh\u{f6}ver svar")); // english-check: allow-swedish-fixture
    assert!(stdin.contains(daily_ai::prompts::ENGLISH_RULE));
    assert!(f.get("stdin.2").contains("in English"));
}

/// The offline draft follows the thread's language: a Swedish thread gets a
/// Swedish draft (an English answer is rewritten once), an English thread an
/// English one.
#[test]
fn offline_draft_is_written_in_the_thread_language() {
    let f = Fake::recording();
    f.put(
        "out.1",
        &envelope("Hi Anna,\n\nThanks, I'll review the contract before Friday."),
    );
    f.put(
        "out.2",
        &envelope("Hej Anna! Tack f\u{f6}r brevet, jag tittar p\u{e5} det innan fredag."), // english-check: allow-swedish-fixture
    );
    let job = Job::DraftReply {
        mail: swedish_mail(),
        instructions: None,
    };
    let JobOutput::Draft(d) = f.cli().run(&job, &mut RunCtl::default()).unwrap() else {
        panic!("expected a draft")
    };
    assert!(
        daily_ai::language::looks_non_english(&d),
        "Swedish draft kept"
    );
    assert!(
        f.get("stdin.1")
            .contains("same language as the email thread")
    );
    assert!(
        f.get("stdin.2")
            .contains("Rewrite the text below in natural Swedish")
    );

    // An English thread gets an English draft, no rewrite.
    let g = Fake::recording();
    g.put(
        "out",
        &envelope("Hi Maya,\n\nThanks, I'll send the numbers tomorrow."),
    );
    let mut m = MailInput::from(&fixtures::mail()[0]);
    m.subject = "Quarterly numbers".into();
    let job = Job::DraftReply {
        mail: m.with_body("Hi! Could you send me the quarterly numbers by Friday? Thanks, Maya"),
        instructions: None,
    };
    assert!(g.cli().run(&job, &mut RunCtl::default()).is_ok());
    assert_eq!(g.calls(), 1);

    // The user named a language: their call, kept as is.
    let h = Fake::recording();
    h.put(
        "out",
        &envelope("Hi Anna,\n\nThanks, I'll review the contract before Friday."),
    );
    let job = Job::DraftReply {
        mail: swedish_mail(),
        instructions: Some("Reply in English".into()),
    };
    assert!(h.cli().run(&job, &mut RunCtl::default()).is_ok());
    assert_eq!(h.calls(), 1);
}
