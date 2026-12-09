//! HTTPS POST through the system curl. The URL and every header (signatures, a bearer token)
//! go in a curl config on stdin and the body in a private temp file, so none of them shows up
//! in the process list. Errors never carry the URL or a header value.

use daily_agentlink::webhook::{self, AgentConfig};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::process::{Command, Stdio};

/// One header: name and value.
pub type Header = (String, String);

/// Sends one body with extra headers; `Ok(http status)` or `Err(reason)` (borrowing form).
pub type Sender<'a> = dyn Fn(&AgentConfig, &[u8], &[Header]) -> Result<u16, String> + 'a;

/// Sends one body with extra headers; `Ok(http status)` or `Err(reason)`.
pub type SendFn = dyn Fn(&AgentConfig, &[u8], &[Header]) -> Result<u16, String> + Send + Sync;

/// A curl config string value: quotes and backslashes escaped, no line breaks.
fn quote(s: &str) -> Result<String, String> {
    if s.chars().any(|c| c == '\n' || c == '\r') {
        return Err("a header or URL contains a line break".into());
    }
    Ok(format!(
        "\"{}\"",
        s.replace('\\', "\\\\").replace('"', "\\\"")
    ))
}

/// The curl config (stdin) for one POST.
fn curl_config(
    cfg: &AgentConfig,
    headers: &[(String, String)],
    body_path: &str,
) -> Result<String, String> {
    let mut c = format!("url = {}\n", quote(&cfg.webhook_url)?);
    c.push_str("header = \"Content-Type: application/json\"\n");
    for (k, v) in headers {
        c.push_str(&format!("header = {}\n", quote(&format!("{k}: {v}"))?));
    }
    c.push_str(&format!(
        "data-binary = {}\n",
        quote(&format!("@{body_path}"))?
    ));
    Ok(c)
}

pub fn curl_send(cfg: &AgentConfig, body: &[u8], headers: &[Header]) -> Result<u16, String> {
    // The per-user temp dir ($TMPDIR is private to the user on macOS); the file itself is 0600.
    let tmp = std::env::temp_dir().join(format!(
        "nod-agent-out-{}-{}.json",
        std::process::id(),
        webhook::new_request_id().map_err(|e| e.to_string())?
    ));
    let write = || -> std::io::Result<()> {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(body)
    };
    write().map_err(|e| format!("could not stage the request: {}", e.kind()))?;
    let config = match curl_config(cfg, headers, &tmp.to_string_lossy()) {
        Ok(c) => c,
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
    };
    let proto = if cfg.is_loopback_http() {
        "=http,https"
    } else {
        "=https"
    };
    let out = Command::new("/usr/bin/curl")
        .args([
            "-sS",
            "-o",
            "/dev/null",
            "-w",
            "%{http_code}",
            "--max-time",
            "20",
            "--connect-timeout",
            "8",
            "--proto",
            proto,
            "--proto-redir",
            "=https",
            "-X",
            "POST",
            "-K",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .and_then(|mut c| {
            if let Some(mut stdin) = c.stdin.take() {
                stdin.write_all(config.as_bytes())?;
            }
            c.wait_with_output()
        });
    let _ = std::fs::remove_file(&tmp);
    let out = out.map_err(|e| format!("could not run curl: {}", e.kind()))?;
    let code: u16 = String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse()
        .unwrap_or(0);
    if code == 0 {
        return Err(format!(
            "could not reach the webhook (curl exit {})",
            out.status.code().unwrap_or(-1)
        ));
    }
    Ok(code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read};
    use std::net::TcpListener;

    fn cfg(url: &str) -> AgentConfig {
        AgentConfig {
            webhook_url: url.into(),
            agent_name: None,
        }
    }

    #[test]
    fn config_quotes_and_refuses_line_breaks() {
        let h = vec![("Authorization".to_owned(), r#"Bearer a"b\c"#.to_owned())];
        let c = curl_config(&cfg("https://agent.example.invalid/x"), &h, "/tmp/b.json").unwrap();
        assert!(
            c.contains(r#"header = "Authorization: Bearer a\"b\\c""#),
            "{c}"
        );
        let bad = vec![("X-A".to_owned(), "v\nurl = evil".to_owned())];
        assert!(curl_config(&cfg("https://agent.example.invalid/x"), &bad, "/b").is_err());
    }

    /// A loopback receiver: one request, records the headers and body, answers 202.
    #[test]
    fn sends_headers_and_body_to_a_local_receiver() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let t = std::thread::spawn(move || {
            let (s, _) = l.accept().unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut headers = Vec::new();
            let mut len = 0usize;
            loop {
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                let line = line.trim_end().to_owned();
                if line.is_empty() {
                    break;
                }
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length: ") {
                    len = v.parse().unwrap();
                }
                headers.push(line);
            }
            let mut body = vec![0; len];
            r.read_exact(&mut body).unwrap();
            let mut s = s;
            s.write_all(b"HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .unwrap();
            (headers, body)
        });
        let h = vec![(
            "Authorization".to_owned(),
            "Bearer test-0123456789".to_owned(),
        )];
        let code = curl_send(
            &cfg(&format!("http://127.0.0.1:{port}/hook")),
            b"{\"k\":1}",
            &h,
        )
        .unwrap();
        assert_eq!(code, 202);
        let (headers, body) = t.join().unwrap();
        assert!(
            headers
                .iter()
                .any(|l| l == "Authorization: Bearer test-0123456789")
        );
        assert!(
            headers
                .iter()
                .any(|l| l == "Content-Type: application/json")
        );
        assert_eq!(body, b"{\"k\":1}");
    }
}
