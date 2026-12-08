//! End-to-end tests against a fake `claude` shell script placed on the
//! search PATH. Nothing here runs the real CLI or touches real data.

use daily_ai::{
    ActionKind, AiError, AiRunner, ClaudeCli, Context, Job, JobEvent, JobOutput, MemoryCache,
    RunCtl,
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
        mail: fixtures::mail(),
        events: fixtures::events(),
        pull_requests: fixtures::pull_requests(),
        issues: fixtures::issues(),
        now: fixtures::now(),
    }
}

fn priorities_answer() -> String {
    let items: Vec<_> = fixtures::mail()
        .iter()
        .enumerate()
        .map(|(i, m)| json!({"id": m.id, "score": if i == 0 { 92 } else { 20 }, "priority": if i == 0 { "urgent" } else { "low" }, "why": "Testskäl"}))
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
                mail: fixtures::mail(),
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
        let mut m = fixtures::mail().remove(0);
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
        mail: fixtures::mail(),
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
    f.put("out.1", &envelope("Här är min bedömning: allt är viktigt!"));
    f.put(
        "out.2",
        &envelope(r#"{"text":"Två möten i dag.","priorities":[]}"#),
    );
    let cache = Arc::new(MemoryCache::default());
    let cli = f.cli().with_cache(cache.clone());
    let out = cli
        .run(&Job::DayOverview { ctx: ctx() }, &mut RunCtl::default())
        .unwrap();
    assert!(matches!(out, JobOutput::Overview(b) if b.text == "Två möten i dag."));
    assert_eq!(f.calls(), 2);
    assert!(f.get("stdin.2").contains("Förra svaret"));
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

#[test]
fn fix_returns_a_validated_proposal() {
    let f = Fake::recording();
    let c = ctx();
    let mail_id = c.mail[0].id.clone();
    let answer = json!({
        "summary": "Svara Anna och granska PR:en.",
        "actions": [
            {"kind":"reply","title":"Svara Anna","detail":null,"ref":format!("mail:{mail_id}"),"draft":"Hej Anna!"},
            {"kind":"review","title":"Granska","detail":"CI är grön","ref":"pr:finns/inte#1","draft":null}
        ]
    });
    f.put("out", &envelope(&answer.to_string()));
    let job = Job::Fix {
        task: "Fixa det viktigaste".into(),
        focus: Some(ItemRef::Mail(mail_id.clone())),
        ctx: c,
    };
    let JobOutput::Plan(plan) = f.cli().run(&job, &mut RunCtl::default()).unwrap() else {
        panic!("expected a plan");
    };
    assert_eq!(plan.actions.len(), 2);
    assert_eq!(plan.actions[0].kind, ActionKind::Reply);
    assert_eq!(plan.actions[0].item, Some(ItemRef::Mail(mail_id.clone())));
    assert_eq!(plan.actions[1].item, None, "unknown refs are dropped");
    let stdin = f.get("stdin.1");
    assert!(stdin.contains("Fixa det viktigaste") && stdin.contains(&format!("mail:{mail_id}")));

    let empty = Job::Fix {
        task: "  ".into(),
        focus: None,
        ctx: ctx(),
    };
    assert!(matches!(
        f.cli().run(&empty, &mut RunCtl::default()),
        Err(AiError::Invalid(_))
    ));
}

#[test]
fn draft_streams_partials_through_the_runner() {
    let f = Fake::recording();
    let lines = [
        json!({"type":"system","subtype":"init"}),
        json!({"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hej "}}}),
        json!({"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Anna!"}}}),
        json!({"type":"result","subtype":"success","is_error":false,"result":"Hej Anna!"}),
    ];
    let body: String = lines.iter().map(|l| format!("{l}\n")).collect();
    f.put("out", &body);

    let runner = AiRunner::new(f.cli(), 2, None);
    let mail = fixtures::mail().remove(0);
    let h = runner.submit(Job::DraftReply {
        mail,
        body: "Kan du titta på avtalet?".into(),
        instructions: Some("Säg ja".into()),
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
            JobEvent::Partial("Hej ".into()),
            JobEvent::Partial("Anna!".into()),
            JobEvent::Done(JobOutput::Draft("Hej Anna!".into())),
        ]
    );
    let args = f.get("args.1");
    assert!(args.contains("stream-json\n--verbose\n--include-partial-messages\n"));
    assert!(!args.contains("--json-schema"));
    assert!(f.get("stdin.1").contains("Säg ja"));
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
    let f = Fake::new(
        r#"n=$(cat "$D/count" 2>/dev/null || echo 0); echo $((n+1)) > "$D/count"
exec sleep 10
"#,
    );
    let runner = AiRunner::new(f.cli(), 1, None);
    let running = runner.submit(Job::DayOverview { ctx: ctx() });
    let queued = runner.submit(Job::DayOverview { ctx: ctx() });
    assert_eq!(running.events().recv().unwrap(), JobEvent::Started);
    let until = Instant::now() + Duration::from_secs(5);
    while f.calls() == 0 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(10));
    }
    queued.cancel();
    let t = Instant::now();
    running.cancel();
    assert_eq!(running.wait().unwrap_err(), AiError::Cancelled);
    assert_eq!(queued.wait().unwrap_err(), AiError::Cancelled);
    assert!(t.elapsed() < Duration::from_secs(5));
    assert_eq!(f.calls(), 1, "the queued job never started a process");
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
