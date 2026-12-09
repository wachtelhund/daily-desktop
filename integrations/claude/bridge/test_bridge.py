#!/usr/bin/env python3
"""Tests for nod_claude_bridge.py with fake `claude` and `nod` executables (no API calls).

    python3 integrations/claude/bridge/test_bridge.py
"""

import importlib.util
import json
import os
import shutil
import stat
import sys
import tempfile
import threading
import time
import unittest
import urllib.error
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
SECRET = "test-only-" + "ab" * 16  # fake; the bridge treats it as opaque text

FAKE_CLAUDE = r'''#!/usr/bin/env python3
import json, os, sys
stdin = sys.stdin.read()
with open(os.environ["FAKE_LOG"], "a") as f:
    f.write(json.dumps({"argv": sys.argv[1:], "stdin": stdin,
                        "secret_in_env": "NOD_BRIDGE_SECRET" in os.environ}) + "\n")
mode = open(os.environ["FAKE_MODE"]).read().strip()
if mode == "crash":
    sys.exit(3)
reply = open(os.environ["FAKE_REPLY"]).read()
print(json.dumps({"type": "result", "subtype": "success", "is_error": False, "result": reply}))
'''

FAKE_NOD = r'''#!/usr/bin/env python3
import json, os, sys
assert sys.argv[1:] == ["ingest", "agent", "-"], sys.argv
payload = json.loads(sys.stdin.read())
assert payload["schema"] == "v1" and payload["source"] == "agent", payload
with open(os.environ["FAKE_PUSHES"], "a") as f:
    f.write(json.dumps(payload) + "\n")
'''


def executable(path, text):
    with open(path, "w") as f:
        f.write(text)
    os.chmod(path, os.stat(path).st_mode | stat.S_IXUSR)


class BridgeTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.mkdtemp(prefix="nod-bridge-test-")
        t = cls.tmp
        executable(os.path.join(t, "claude"), FAKE_CLAUDE)
        executable(os.path.join(t, "nod"), FAKE_NOD)
        with open(os.path.join(t, "SKILL.md"), "w") as f:
            f.write("---\nname: nod\ndescription: test\n---\n")
        cls.env = {
            "NOD_BRIDGE_HOME": os.path.join(t, "state"),
            "CLAUDE_BIN": os.path.join(t, "claude"),
            "NOD_BIN": os.path.join(t, "nod"),
            "NOD_BRIDGE_SKILL": os.path.join(t, "SKILL.md"),
            "NOD_BRIDGE_SECRET": SECRET,
            "NOD_BRIDGE_READ_TOOLS": "mcp__mail__search mcp__mail__get_thread",
            "NOD_BRIDGE_WRITE_TOOLS": "mcp__mail__send",
            "FAKE_LOG": os.path.join(t, "claude.log"),
            "FAKE_PUSHES": os.path.join(t, "pushes.log"),
            "FAKE_MODE": os.path.join(t, "mode"),
            "FAKE_REPLY": os.path.join(t, "reply"),
        }
        os.environ.update(cls.env)
        spec = importlib.util.spec_from_file_location(
            "bridge", os.path.join(HERE, "nod_claude_bridge.py"))
        cls.b = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(cls.b)
        ready = threading.Event()
        holder = {}

        def on_ready(srv):
            holder["srv"] = srv
            ready.set()

        threading.Thread(target=cls.b.serve, kwargs={"port": 0, "ready": on_ready},
                         daemon=True).start()
        assert ready.wait(10)
        cls.srv = holder["srv"]
        cls.url = "http://127.0.0.1:%d/nod" % cls.srv.server_address[1]

    @classmethod
    def tearDownClass(cls):
        cls.srv.shutdown()
        shutil.rmtree(cls.tmp, ignore_errors=True)

    def setUp(self):
        for k in ("FAKE_LOG", "FAKE_PUSHES"):
            open(self.env[k], "w").close()
        self.set_reply("ok", "{}")
        self.b.AUTH = "hmac"

    # -- helpers ------------------------------------------------------------

    def set_reply(self, mode, reply):
        with open(self.env["FAKE_MODE"], "w") as f:
            f.write(mode)
        with open(self.env["FAKE_REPLY"], "w") as f:
            f.write(reply if isinstance(reply, str) else json.dumps(reply))

    def post(self, obj, headers=None, sign=True, t=None, header="X-Nod-Signature"):
        body = json.dumps(obj).encode()
        h = {"Content-Type": "application/json"}
        if sign:
            h[header] = self.b.sign(SECRET, int(time.time()) if t is None else t, body)
        h.update(headers or {})
        req = urllib.request.Request(self.url, data=body, headers=h, method="POST")
        try:
            with urllib.request.urlopen(req, timeout=10) as r:
                return r.status, json.loads(r.read())
        except urllib.error.HTTPError as e:
            return e.code, json.loads(e.read())

    def lines(self, key):
        with open(self.env[key]) as f:
            return [json.loads(x) for x in f if x.strip()]

    def pushes(self):
        return [i for p in self.lines("FAKE_PUSHES") for i in p["items"]]

    def wait_done(self, rid):
        p = os.path.join(self.env["NOD_BRIDGE_HOME"], "done", rid)
        for _ in range(200):
            if os.path.exists(p):
                return
            time.sleep(0.05)
        self.fail("request %s not handled" % rid)

    def allowed(self, call):
        a = call["argv"]
        return a[a.index("--allowedTools") + 1].split(",")

    # -- tests --------------------------------------------------------------

    def test_ping_answers_and_does_nothing(self):
        code, body = self.post({"schema": "v1", "request_id": "p-1", "kind": "ping",
                                "title": "Connection test"})
        self.assertEqual((code, body["ok"]), (200, True))
        time.sleep(0.3)
        self.assertEqual(self.lines("FAKE_LOG"), [])
        self.assertEqual(self.lines("FAKE_PUSHES"), [])
        self.assertFalse(os.listdir(os.path.join(self.env["NOD_BRIDGE_HOME"], "queue")))

    def test_rejects_bad_stale_and_missing_signatures(self):
        ping = {"schema": "v1", "request_id": "p-2", "kind": "ping"}
        self.assertEqual(self.post(ping, sign=False)[0], 401)
        self.assertEqual(self.post(ping, t=int(time.time()) - 3600)[0], 401)
        bad = {"X-Nod-Signature": "t=%d,v1=%s" % (time.time(), "0" * 64)}
        self.assertEqual(self.post(ping, sign=False, headers=bad)[0], 401)
        # The legacy header name is accepted too.
        self.assertEqual(self.post(ping, header="X-Daily-Signature")[0], 200)
        self.assertEqual(self.post({"schema": "v1", "kind": "ask"})[0], 400)

    def test_header_auth_mode(self):
        self.b.AUTH = "header"
        ping = {"schema": "v1", "request_id": "p-3", "kind": "ping"}
        self.assertEqual(self.post(ping, sign=False)[0], 401)
        wrong = {"Authorization": "Bearer nope"}
        self.assertEqual(self.post(ping, sign=False, headers=wrong)[0], 401)
        right = {"Authorization": SECRET}
        self.assertEqual(self.post(ping, sign=False, headers=right)[0], 200)

    def test_ask_runs_claude_read_only_and_pushes_result(self):
        self.set_reply("ok", "Here you go:\n```json\n" + json.dumps(
            {"items": [{"request_id": "r-ask", "kind": "ask", "status": "done",
                        "summary": "Two mails need a reply today."}]}) + "\n```")
        req = {"schema": "v1", "request_id": "r-ask", "kind": "ask",
               "title": "Question", "prompt": "What needs me today?"}
        self.assertEqual(self.post(req)[0], 202)
        self.wait_done("r-ask")
        calls = self.lines("FAKE_LOG")
        self.assertEqual(len(calls), 1)
        c = calls[0]
        self.assertIn("What needs me today?", c["stdin"])
        self.assertNotIn("What needs me today?", " ".join(c["argv"]))
        self.assertFalse(c["secret_in_env"])
        for flag in ("-p", "--output-format", "json", "--permission-mode", "dontAsk",
                     "--append-system-prompt-file"):
            self.assertIn(flag, c["argv"])
        allowed = self.allowed(c)
        self.assertIn("mcp__mail__search", allowed)
        self.assertNotIn("mcp__mail__send", allowed)
        self.assertNotIn("mcp__nod__ingest_agent", allowed)
        pushes = self.pushes()
        self.assertEqual([p["status"] for p in pushes], ["running", "done"])
        self.assertEqual(pushes[1]["summary"], "Two mails need a reply today.")
        # Delivered again (Nod retry): acknowledged, not run twice.
        code, body = self.post(req)
        self.assertEqual((code, body.get("duplicate")), (200, True))
        time.sleep(0.3)
        self.assertEqual(len(self.lines("FAKE_LOG")), 1)

    def test_approve_gets_write_tools_and_only_touches_its_requests(self):
        self.set_reply("ok", {"items": [
            {"request_id": "r-fix", "kind": "fix", "status": "done",
             "proposal": {"actions": [{"id": "a1", "status": "sent",
                                       "link": "https://mail.example.invalid/t/1"}]}},
            {"request_id": "r-other", "kind": "fix", "status": "failed"},
            {"request_id": "r-appr", "status": "done", "summary": "Sent."}]})
        req = {"schema": "v1", "request_id": "r-appr", "kind": "approve", "title": "Reply",
               "approve": {"request_id": "r-fix", "action_id": "a1", "kind": "mail.reply",
                           "params": {"thread_id": "t-1"}, "inputs": {"body": "Hi"}}}
        self.assertEqual(self.post(req)[0], 202)
        self.wait_done("r-appr")
        self.assertIn("mcp__mail__send", self.allowed(self.lines("FAKE_LOG")[0]))
        ids = [p["request_id"] for p in self.pushes()]
        self.assertEqual(ids, ["r-appr", "r-fix", "r-appr"])
        self.assertEqual(self.pushes()[2]["kind"], "approve")

    def test_claude_failure_reports_failed(self):
        self.set_reply("crash", "")
        self.assertEqual(self.post({"schema": "v1", "request_id": "r-bad", "kind": "fix",
                                    "item": {"type": "mail", "id": "m-1"}})[0], 202)
        self.wait_done("r-bad")
        last = self.pushes()[-1]
        self.assertEqual((last["status"], last["kind"]), ("failed", "fix"))
        self.assertIn("exited with 3", last["error"])

    def test_unparsable_answer_reports_failed(self):
        self.set_reply("ok", "I could not do that.")
        self.post({"schema": "v1", "request_id": "r-prose", "kind": "ask", "prompt": "?"})
        self.wait_done("r-prose")
        self.assertEqual(self.pushes()[-1]["status"], "failed")

    def test_steps_wait_for_the_next_sync(self):
        step = {"schema": "v1", "request_id": "s-1", "kind": "step_done",
                "matter": {"id": "m-1", "step_id": "s1"}}
        self.assertEqual(self.post(step)[0], 200)
        time.sleep(0.3)
        self.assertEqual(self.lines("FAKE_LOG"), [])
        self.assertEqual(self.post({"schema": "v1", "request_id": "r-sync", "kind": "sync",
                                    "scope": "all", "title": "Syncing everything"})[0], 202)
        self.wait_done("r-sync")
        c = self.lines("FAKE_LOG")[0]
        self.assertIn('"step_id": "s1"', c["stdin"])
        self.assertEqual([p["status"] for p in self.pushes()], ["running", "done"])
        steps = os.path.join(self.env["NOD_BRIDGE_HOME"], "steps.jsonl")
        self.assertEqual(os.path.getsize(steps), 0)

    def test_sync_command_runs_once(self):
        self.assertEqual(self.b.sync_once(), 0)
        self.assertEqual(len(self.lines("FAKE_LOG")), 1)
        c = self.lines("FAKE_LOG")[0]
        self.assertIn("nod ingest sources", c["stdin"])
        allowed = self.allowed(c)
        for t in ("mcp__nod__ingest_sources", "mcp__nod__ingest_items",
                  "Bash(nod ingest sources *)", "Bash(nod ingest items *)"):
            self.assertIn(t, allowed)
        # Runs may push data, never change Nod's settings, updates or results.
        for t in allowed:
            self.assertFalse(any(x in t for x in (
                "sources_configure", "update_", "setup_complete", "ingest_agent",
                "nod sources", "nod update", "nod agent", "nod ingest agent")), t)
        self.assertNotIn("mcp__mail__send", allowed)
        self.assertEqual(self.lines("FAKE_PUSHES"), [])

    def test_extract_json(self):
        e = self.b.extract_json
        self.assertEqual(e('{"a": 1}'), {"a": 1})
        self.assertEqual(e('Done.\n```json\n{"a": 2}\n```'), {"a": 2})
        self.assertEqual(e('Result: {"a": 3} as asked'), {"a": 3})
        self.assertIsNone(e("nothing here"))

    def test_install_renders_valid_plists(self):
        import subprocess
        out = os.path.join(self.tmp, "plists")
        os.makedirs(out)
        env = dict(os.environ, CLAUDE_BIN=self.env["CLAUDE_BIN"], NOD_BIN=self.env["NOD_BIN"])
        subprocess.run(
            [os.path.join(HERE, "..", "install.sh"), "--render-only", out, "--interval", "20",
             "--read-tools", "mcp__mail__search", "--write-tools", "mcp__mail__send & more"],
            check=True, env=env)
        for name in sorted(os.listdir(out)):
            p = os.path.join(out, name)
            subprocess.run(["plutil", "-lint", "-s", p], check=True)
            with open(p) as f:
                text = f.read()
            self.assertNotIn("@", text.split("-->", 1)[1])
        with open(os.path.join(out, "dev.wachtelhund.nod.claude-sync.plist")) as f:
            self.assertIn("<integer>1200</integer>", f.read())
        with open(os.path.join(out, "dev.wachtelhund.nod.claude-bridge.plist")) as f:
            self.assertIn("mcp__mail__send &amp; more", f.read())

    def test_secret_loaded_lazily_and_rotated(self):
        store = {"v": None}
        cache = self.b.SecretCache(loader=lambda: store["v"])
        body = b'{"kind":"ping"}'
        hdr = {"X-Nod-Signature": self.b.sign("new", int(time.time()), body)}
        self.assertIsNone(cache.check(hdr, body))  # not connected yet
        store["v"] = "old"
        self.assertFalse(cache.check({"X-Nod-Signature": "t=1,v1=00"}, body))
        store["v"] = "new"  # rotated in Nod: re-read once on mismatch
        self.assertTrue(cache.check(hdr, body))

    def test_signature_format(self):
        sig = self.b.sign("k", 1700000000, b"{}")
        self.assertTrue(sig.startswith("t=1700000000,v1="))
        self.assertTrue(self.b.verify_hmac("k", sig, b"{}", now=1700000100))
        self.assertFalse(self.b.verify_hmac("k", sig, b"{} ", now=1700000100))
        self.assertFalse(self.b.verify_hmac("k", sig, b"{}", now=1700000400))


if __name__ == "__main__":
    sys.dont_write_bytecode = True
    unittest.main(verbosity=1)
