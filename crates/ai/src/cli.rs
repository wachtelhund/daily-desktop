//! `claude -p` invocation: binary lookup, flags, cache, repair, per-job logic.

use crate::cache::{AiCache, cache_key};
use crate::error::{AiError, AiResult};
use crate::exec::{CancelToken, exec};
use crate::jobs::{self, Job, JobKind, JobOutput, item_ref_str};
use crate::parse::{StreamItem, classify_error, first_line, parse_envelope, parse_stream_line};
use crate::prompts;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

/// Default hard limit per CLI call.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(90);

/// The logged-in `claude` CLI (subscription; Daily never handles API keys).
#[derive(Clone)]
pub struct ClaudeCli {
    /// Program name (looked up on the search path) or an absolute path.
    /// Default: `$DAILY_CLAUDE_BIN` or `claude`.
    pub bin: String,
    /// PATH used to find `bin` and handed to the child. `None` = this process's
    /// PATH plus the usual install locations (an app started from Finder gets a
    /// minimal PATH).
    pub search_path: Option<OsString>,
    /// Model alias (`haiku`, `sonnet`, `opus`, …) or full model name. Default:
    /// `$DAILY_AI_MODEL`, else the CLI's own default.
    pub model: Option<String>,
    /// Model for light, high-volume jobs (prioritisation, insights). Falls back to `model`.
    pub fast_model: Option<String>,
    /// Hard limit per CLI call.
    pub timeout: Duration,
    /// Pass `--json-schema` so the CLI validates structured answers.
    pub json_schema: bool,
    /// One repair round-trip when an answer does not parse.
    pub repair: bool,
    /// Validated answers by input hash.
    pub cache: Option<Arc<dyn AiCache>>,
}

impl Default for ClaudeCli {
    fn default() -> Self {
        let env = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
        Self {
            bin: env("DAILY_CLAUDE_BIN").unwrap_or_else(|| "claude".into()),
            search_path: None,
            model: env("DAILY_AI_MODEL"),
            fast_model: env("DAILY_AI_FAST_MODEL"),
            timeout: DEFAULT_TIMEOUT,
            json_schema: true,
            repair: true,
            cache: None,
        }
    }
}

/// Live controls for one run.
#[derive(Default)]
pub struct RunCtl<'a> {
    pub cancel: CancelToken,
    /// Skip the cache lookup (the new answer is still cached).
    pub fresh: bool,
    /// Streaming text deltas (draft replies).
    pub on_partial: Option<&'a mut dyn FnMut(&str)>,
}

/// One CLI call as planned by a job.
struct Call<'a> {
    kind: JobKind,
    prompt: String,
    schema: Option<&'static str>,
    stream: bool,
    model: Option<&'a str>,
}

/// A model name must look like an alias or id, never like a flag.
pub fn valid_model(m: &str) -> bool {
    !m.is_empty()
        && m.len() <= 100
        && !m.starts_with('-')
        && m.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '[' | ']' | ':' | '@')
        })
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

fn fallback_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(h) = home() {
        v.push(h.join(".local/bin"));
        v.push(h.join(".claude/local"));
    }
    v.push("/opt/homebrew/bin".into());
    v.push("/usr/local/bin".into());
    v
}

fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    p.metadata()
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

impl ClaudeCli {
    pub fn with_cache(mut self, cache: Arc<dyn AiCache>) -> Self {
        self.cache = Some(cache);
        self
    }

    pub fn with_model(mut self, model: impl Into<String>) -> Self {
        self.model = Some(model.into());
        self
    }

    /// The directories searched for `bin`, in order.
    fn search_dirs(&self) -> Vec<PathBuf> {
        match &self.search_path {
            Some(p) => std::env::split_paths(p).collect(),
            None => {
                let mut v: Vec<PathBuf> = std::env::var_os("PATH")
                    .map(|p| std::env::split_paths(&p).collect())
                    .unwrap_or_default();
                v.extend(fallback_dirs());
                v
            }
        }
    }

    /// Absolute path of the CLI, or [`AiError::SetupNeeded`].
    pub fn resolve_bin(&self) -> AiResult<PathBuf> {
        if self.bin.contains('/') {
            let p = PathBuf::from(&self.bin);
            return if is_executable(&p) {
                Ok(p)
            } else {
                Err(AiError::CLAUDE)
            };
        }
        self.search_dirs()
            .into_iter()
            .map(|d| d.join(&self.bin))
            .find(|p| is_executable(p))
            .ok_or(AiError::CLAUDE)
    }

    /// Cheap readiness probe: the CLI exists and answers `--version`
    /// (does not spend a model call). Login problems surface on the first job.
    pub fn probe(&self) -> AiResult<String> {
        let mut c = Command::new(self.resolve_bin()?);
        c.arg("--version");
        let out = exec(
            c,
            b"",
            Duration::from_secs(10),
            &CancelToken::new(),
            &mut |_| {},
        )?;
        if !out.success {
            return Err(classify_error(&out.stderr));
        }
        Ok(first_line(&out.stdout, 80))
    }

    fn model_for(&self, kind: JobKind) -> Option<&str> {
        if kind.is_light() {
            self.fast_model.as_deref().or(self.model.as_deref())
        } else {
            self.model.as_deref()
        }
    }

    /// CLI flags for one call (prompt goes on stdin).
    fn args(&self, model: Option<&str>, schema: Option<&str>, stream: bool) -> Vec<String> {
        let mut a: Vec<String> = vec!["-p".into(), "--output-format".into()];
        if stream {
            a.extend([
                "stream-json".into(),
                "--verbose".into(),
                "--include-partial-messages".into(),
            ]);
        } else {
            a.push("json".into());
        }
        // No tools: the model can only answer, never act (and mail content
        // cannot talk it into running anything). No MCP servers, no session file.
        a.extend([
            "--tools".into(),
            String::new(),
            "--strict-mcp-config".into(),
            "--no-session-persistence".into(),
            "--system-prompt".into(),
            prompts::SYSTEM.into(),
        ]);
        if let Some(m) = model {
            a.extend(["--model".into(), m.into()]);
        }
        if let (true, Some(s)) = (self.json_schema, schema) {
            a.extend(["--json-schema".into(), s.into()]);
        }
        a
    }

    fn command(&self, args: &[String]) -> AiResult<Command> {
        let bin = self.resolve_bin()?;
        let mut c = Command::new(&bin);
        c.args(args);
        // Child PATH: the bin's own dir first (node-based installs), then the search path.
        let mut dirs: Vec<PathBuf> = bin.parent().map(Path::to_path_buf).into_iter().collect();
        dirs.extend(self.search_dirs());
        dirs.extend(["/usr/bin".into(), "/bin".into()]);
        if let Ok(p) = std::env::join_paths(dirs) {
            c.env("PATH", p);
        }
        // A neutral cwd so no project CLAUDE.md or settings get picked up.
        c.current_dir(std::env::temp_dir());
        Ok(c)
    }

    /// One raw CLI call: returns the model's text.
    fn invoke(
        &self,
        prompt: &str,
        model: Option<&str>,
        schema: Option<&str>,
        stream: bool,
        ctl: &mut RunCtl<'_>,
    ) -> AiResult<String> {
        if let Some(m) = model.filter(|m| !valid_model(m)) {
            return Err(AiError::Invalid(format!("model alias {m:?}")));
        }
        let cmd = self.command(&self.args(model, schema, stream))?;
        let cancel = ctl.cancel.clone();
        let mut done: Option<AiResult<String>> = None;
        let mut on_line = |line: &str| {
            if !stream {
                return;
            }
            match parse_stream_line(line) {
                Some(StreamItem::Delta(d)) => {
                    if let Some(f) = ctl.on_partial.as_mut() {
                        f(&d);
                    }
                }
                Some(StreamItem::Done(r)) => done = Some(r),
                None => {}
            }
        };
        let out = exec(cmd, prompt.as_bytes(), self.timeout, &cancel, &mut on_line)?;
        let result = if stream {
            done.unwrap_or_else(|| Err(AiError::Parse("stream ended without a result".into())))
        } else {
            parse_envelope(out.stdout.as_bytes())
        };
        match result {
            Ok(text) => Ok(text),
            // A non-zero exit without a readable envelope: the reason is on stderr.
            Err(AiError::Parse(_)) if !out.success => {
                let msg = if out.stderr.trim().is_empty() {
                    format!("claude exited with {}", out.status)
                } else {
                    out.stderr
                };
                Err(classify_error(&msg))
            }
            Err(e) => Err(e),
        }
    }

    /// Cache → CLI → validate → (repair) → cache.
    fn call<T>(
        &self,
        c: Call<'_>,
        ctl: &mut RunCtl<'_>,
        parse: &dyn Fn(&str) -> AiResult<T>,
    ) -> AiResult<T> {
        let key = cache_key(
            c.kind.as_str(),
            c.model,
            &format!("{}\n{}", c.schema.unwrap_or(""), c.prompt),
        );
        if let (false, Some(cache)) = (ctl.fresh, &self.cache)
            && let Some(hit) = cache.get(&key)
            && let Ok(v) = parse(&hit)
        {
            return Ok(v);
        }
        let text = self.invoke(&c.prompt, c.model, c.schema, c.stream, ctl)?;
        let (text, value) = match parse(&text) {
            Ok(v) => (text, v),
            // Malformed JSON, or an answer not in English: one rewrite round.
            Err(AiError::Parse(_)) if self.repair => {
                if ctl.cancel.is_cancelled() {
                    return Err(AiError::Cancelled);
                }
                let prompt = match c.schema {
                    Some(schema) => prompts::repair(schema, &text),
                    None => prompts::rewrite_english(&text),
                };
                let fixed = self.invoke(&prompt, c.model, c.schema, false, ctl)?;
                let v = parse(&fixed)?;
                (fixed, v)
            }
            Err(e) => return Err(e),
        };
        if let Some(cache) = &self.cache {
            cache.put(&key, &text);
        }
        Ok(value)
    }

    /// Run one prompt and return the model's text (no cache, no schema).
    pub fn ask(&self, prompt: &str) -> AiResult<String> {
        self.invoke(
            prompt,
            self.model.as_deref(),
            None,
            false,
            &mut RunCtl::default(),
        )
    }

    /// Run a job to completion on the calling (worker) thread.
    pub fn run(&self, job: &Job, ctl: &mut RunCtl<'_>) -> AiResult<JobOutput> {
        let kind = job.kind();
        let model = self.model_for(kind);
        let plan = |prompt: String, schema: Option<&'static str>, stream: bool| Call {
            kind,
            prompt,
            schema,
            stream,
            model,
        };
        match job {
            Job::Prioritize { mail } => {
                let mut all = Vec::with_capacity(mail.len());
                let now = chrono::Utc::now();
                for batch in mail.chunks(prompts::PRIORITIZE_BATCH) {
                    if ctl.cancel.is_cancelled() {
                        return Err(AiError::Cancelled);
                    }
                    let call = plan(
                        prompts::prioritize(batch, now),
                        Some(prompts::PRIORITIZE_SCHEMA),
                        false,
                    );
                    all.extend(self.call(call, ctl, &|t| jobs::parse_priorities(t, batch))?);
                }
                Ok(JobOutput::Priorities(all))
            }
            Job::MailInsight { mail } => {
                let call = plan(
                    prompts::mail_insight(mail, chrono::Utc::now()),
                    Some(prompts::INSIGHT_SCHEMA),
                    false,
                );
                Ok(JobOutput::MailInsight(self.call(
                    call,
                    ctl,
                    &jobs::parse_mail_insight,
                )?))
            }
            Job::DraftReply { mail, instructions } => {
                let call = plan(
                    prompts::draft_reply(mail, instructions.as_deref()),
                    None,
                    true,
                );
                let instructions = instructions.as_deref();
                Ok(JobOutput::Draft(
                    self.call(call, ctl, &|t| jobs::parse_text(t, instructions))?,
                ))
            }
            Job::Assist { task } => {
                let call = plan(prompts::assist(task), None, true);
                let extra = Some(task.extra.as_str());
                Ok(JobOutput::Text(
                    self.call(call, ctl, &|t| jobs::parse_text(t, extra))?,
                ))
            }
            Job::DayOverview { ctx } => {
                let call = plan(
                    prompts::day_overview(ctx),
                    Some(prompts::BRIEF_SCHEMA),
                    false,
                );
                Ok(JobOutput::Overview(
                    self.call(call, ctl, &|t| jobs::parse_overview(t, ctx))?,
                ))
            }
            Job::Fix { task, focus, ctx } => {
                if task.trim().is_empty() {
                    return Err(AiError::Invalid("empty task".into()));
                }
                let focus = focus.as_ref().map(item_ref_str);
                let call = plan(
                    prompts::fix(task, focus.as_deref(), ctx),
                    Some(prompts::PLAN_SCHEMA),
                    false,
                );
                Ok(JobOutput::Plan(
                    self.call(call, ctl, &|t| jobs::parse_plan(t, ctx))?,
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_alias_validation() {
        for ok in ["haiku", "sonnet", "opus", "claude-sonnet-5-5", "sonnet[1m]"] {
            assert!(valid_model(ok), "{ok}");
        }
        for bad in [
            "",
            "--dangerously-skip-permissions",
            "a b",
            "x;rm",
            "\u{f6}",
        ] {
            assert!(!valid_model(bad), "{bad}");
        }
    }

    #[test]
    fn args_shape() {
        let c = ClaudeCli::default();
        let a = c.args(Some("haiku"), Some("{}"), false);
        let s = a.join(" ");
        assert!(s.starts_with("-p --output-format json"));
        assert!(s.contains("--model haiku"));
        assert!(s.contains("--json-schema {}"));
        assert!(s.contains("--no-session-persistence"));
        // `--tools ""` disables every tool.
        let i = a.iter().position(|x| x == "--tools").unwrap();
        assert_eq!(a[i + 1], "");

        let s = c.args(None, None, true).join(" ");
        assert!(s.contains("stream-json --verbose --include-partial-messages"));
        assert!(!s.contains("--model") && !s.contains("--json-schema"));

        let no_schema = ClaudeCli {
            json_schema: false,
            ..ClaudeCli::default()
        };
        assert!(
            !no_schema
                .args(None, Some("{}"), false)
                .join(" ")
                .contains("--json-schema")
        );
    }

    #[test]
    fn light_jobs_use_fast_model() {
        let c = ClaudeCli {
            model: Some("sonnet".into()),
            fast_model: Some("haiku".into()),
            ..ClaudeCli::default()
        };
        assert_eq!(c.model_for(JobKind::Prioritize), Some("haiku"));
        assert_eq!(c.model_for(JobKind::DraftReply), Some("sonnet"));
    }

    #[test]
    fn missing_bin_is_setup_needed() {
        let c = ClaudeCli {
            bin: "daily-test-no-such-claude".into(),
            search_path: Some(OsString::from("/nonexistent-daily-dir")),
            ..ClaudeCli::default()
        };
        assert_eq!(c.resolve_bin().unwrap_err(), AiError::CLAUDE);
        assert!(c.ask("x").unwrap_err().is_setup_needed());
        assert!(c.probe().unwrap_err().is_setup_needed());
    }
}
