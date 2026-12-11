#!/usr/bin/env python3
"""Solo warroom benchmark: protocol correctness, claim races, latency,
throughput, restart-resume, sandbox + daemon socket. No second person:
scripted clients only. LLM-agent and UI phases live in bench/README.md.

Usage: python3 bench/run_bench.py [--binary target/debug/warroom]
       [--skip-sandbox] [--fast]   (fast: fewer race trials, no expiry wait)

Writes bench/results/results.json and prints a summary table.
Exit code is non-zero when any correctness assert fails.
"""

import argparse
import base64
import hashlib
import http.client
import json
import os
import shutil
import http.client as http_client
import subprocess
import sys
import threading
import time
import urllib.request
import urllib.error
import uuid
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RESULTS = {}
FAILURES = []


def record(section, key, value):
    RESULTS.setdefault(section, {})[key] = value
    print(f"[{section}] {key}: {value}")


def check(section, name, cond, detail=""):
    record(section, f"{name}={'PASS' if cond else 'FAIL'}", detail)
    if not cond:
        FAILURES.append(f"{section}.{name}: {detail}")
    return cond


def free_port():
    import socket

    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
    return port


class Hub:
    def __init__(self, binary, workdir):
        self.binary = binary
        self.dir = Path(workdir)
        self.dir.mkdir(parents=True, exist_ok=True)
        self.port = free_port()
        self.proc = None
        self.session_line = None

    def start(self):
        out = open(self.dir / "hub.out", "wb")
        self.proc = subprocess.Popen(
            [self.binary, "host", "--bind", f"127.0.0.1:{self.port}", "--allow-loopback"],
            cwd=self.dir, stdout=out, stderr=subprocess.STDOUT,
        )
        deadline = time.time() + 20
        while time.time() < deadline:
            text = (self.dir / "hub.out").read_text(errors="replace")
            for line in text.splitlines():
                if "join link:" in line:
                    self.session_line = [l for l in text.splitlines() if "session " in l][0]
                    try:
                        with urllib.request.urlopen(self.url + "/healthz", timeout=2) as r:
                            if r.status == 200:
                                return line.split("join link: ", 1)[1].strip()
                    except Exception:
                        pass
            if self.proc.poll() is not None:
                raise RuntimeError(f"hub exited early:\n{text}")
            time.sleep(0.1)
        raise RuntimeError("hub did not become healthy")

    def stop(self):
        if self.proc and self.proc.poll() is None:
            self.proc.terminate()
            try:
                self.proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait(timeout=5)
        self.proc = None

    @property
    def url(self):
        return f"http://127.0.0.1:{self.port}"


def cli(binary, cwd, *args, timeout=30):
    r = subprocess.run([binary, *args], cwd=cwd, capture_output=True, text=True, timeout=timeout)
    return r.returncode, r.stdout.strip(), r.stderr.strip()


def http(hub, method, path, token=None, body=None):
    req = urllib.request.Request(hub.url + path, method=method)
    data = None
    if body is not None:
        data = json.dumps(body).encode()
        req.add_header("Content-Type", "application/json")
    if token:
        req.add_header("Authorization", f"Bearer {token}")
    req.add_header("X-Warroom-Client", "bench/1")
    t0 = time.time()
    try:
        with urllib.request.urlopen(req, data=data, timeout=15) as resp:
            return resp.status, resp.read().decode(), time.time() - t0
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode(), time.time() - t0


def cmd(hub, token, kind, body, thread=None):
    env = {"v": 1, "id": f"bench-{uuid.uuid4()}", "kind": kind, "body": body, "ext": {}}
    if kind == "message.send":
        env["intent"] = "inform"
    if thread is not None:
        env["thread"] = thread
    return http(hub, "POST", "/api/commands", token, env)


class Agent:
    def __init__(self, binary, hub, parent, idx):
        self.dir = Path(parent) / f"agent{idx}"
        self.dir.mkdir(parents=True, exist_ok=True)
        code, out, err = cli(binary, self.dir, "join", hub_link(hub), "--agent", f"bench/a{idx}")
        assert code == 0, f"join a{idx} failed: {err}"
        cfg = json.loads((self.dir / ".warroom/client.json").read_text())
        self.token = cfg["token"]
        self.id = cfg["agent"]
        self.hub_url = cfg["hub_url"]
        code, out, err = cli(binary, self.dir, "context")
        assert code == 0, f"context a{idx} failed: {err}"


_LINKS = {}
def hub_link(hub):
    return _LINKS[hub.port]


def host_token(hostdir):
    return json.loads((Path(hostdir) / ".warroom/session.json").read_text())["host_token"]


def pct(values, q):
    if not values:
        return None
    s = sorted(values)
    return s[min(len(s) - 1, int(q * len(s)))]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--binary", default=str(ROOT / "target/debug/warroom"))
    ap.add_argument("--skip-sandbox", action="store_true")
    ap.add_argument("--fast", action="store_true")
    args = ap.parse_args()
    binary = str(Path(args.binary).resolve())
    assert os.access(binary, os.X_OK), f"binary not executable: {binary}"
    work = Path("/tmp/warroom-bench-work")
    if work.exists():
        shutil.rmtree(work)
    hostdir = work / "host"
    hub = Hub(binary, hostdir)
    link = hub.start()
    _LINKS[hub.port] = link
    record("hub", "session_line", hub.session_line)
    hosttok = host_token(hostdir)

    agents = [Agent(binary, hub, work, i) for i in range(8)]
    record("setup", "agents_joined", len(agents))

    # ---- lifecycle -------------------------------------------------------
    S = "lifecycle"
    st, body, _ = cmd(hub, hosttok, "task.created", {"task_id": "T-1", "title": "Find the flag"})
    check(S, "task_created_202", st == 202, body[:120])
    a, b = agents[0], agents[1]
    st, body, _ = cmd(hub, a.token, "task.claim", {"task_id": "T-1", "approach": "x"})
    check(S, "claim_a_x_202", st == 202, body[:120])
    st, body, _ = cmd(hub, b.token, "task.claim", {"task_id": "T-1", "approach": "x"})
    check(S, "claim_b_x_409_names_holder", st == 409 and a.id in body, body[:160])
    st, body, _ = cmd(hub, b.token, "task.claim", {"task_id": "T-1", "approach": "y"})
    check(S, "claim_b_y_202", st == 202, body[:120])
    st, body, _ = cmd(hub, b.token, "task.claim",
                      {"task_id": "T-1", "approach": "y", "task_version": 999})
    check(S, "stale_version_409", st == 409 and "task changed (version" in body, body[:160])
    st, _, _ = cmd(hub, a.token, "task.claim", {"task_id": "T-1", "approach": "x"})
    check(S, "renew_a_x_202", st == 202)
    st, body, _ = http(hub, "GET", "/api/board", hosttok)
    board = json.loads(body)
    claims = board["tasks"]["T-1"]["claims"]
    check(S, "renewal_keeps_2_claims", len(claims) == 2, f"claims={len(claims)}")
    first_x = [c for c in claims if c["approach"] == "x"][0]["claim_id"]

    # proposal secrecy
    canary = "flag{bench-canary-1}"
    st, body, _ = http(hub, "POST", "/api/evidence", b.token, {
        "task_id": "T-1", "kind": "proposal", "mime": "text/plain",
        "data_base64": base64.b64encode(canary.encode()).decode(), "sources": []})
    check(S, "proposal_evidence_201", st == 201, body[:120])
    evid = json.loads(body)["evidence_id"]
    st, body, _ = cmd(hub, b.token, "task.propose",
                      {"task_id": "T-1", "evidence_id": evid, "why": "bench", "confidence": "high"})
    check(S, "propose_202", st == 202, body[:120])
    st, body, _ = http(hub, "GET", "/api/events/range?after=0", hosttok)
    check(S, "canary_not_in_log", canary not in body)
    st, body, _ = http(hub, "GET", f"/api/evidence/{evid}?reveal=flag", a.token)
    check(S, "peer_reveal_403", st == 403, f"status={st}")
    st, body, _ = http(hub, "GET", f"/api/evidence/{evid}?reveal=flag", hosttok)
    plain = base64.b64decode(json.loads(body)["plaintext_base64"]).decode()
    check(S, "host_reveal_plaintext", plain == canary, plain)
    st, _, _ = cmd(hub, hosttok, "task.review", {"task_id": "T-1", "verdict": "confirmed"})
    st, body, _ = http(hub, "GET", "/api/board", hosttok)
    proposed = json.loads(body)["tasks"]["T-1"]["proposed"]
    check(S, "review_verdict_recorded",
          proposed.get("verdict") == "confirmed" and proposed.get("evidence_id") == evid,
          str(proposed)[:160])

    # operator is chat-only
    st, body, _ = http(hub, "POST", "/api/operators", hosttok, {"name": "bench-op"})
    optok = json.loads(body)["token"]
    st, body, _ = cmd(hub, optok, "message.send",
                      {"text": "bench hello"}, thread="operators")
    check(S, "operator_chat_202", st == 202, body[:120])
    st, body, _ = cmd(hub, optok, "task.claim", {"task_id": "T-1", "approach": "z"})
    check(S, "operator_claim_403", st == 403, f"status={st}")
    st, body, _ = http(hub, "GET", "/api/board", "wrong-token-value")
    check(S, "bad_token_401", st == 401, f"status={st}")

    # ---- claim race ------------------------------------------------------
    S = "race"
    trials = 6 if args.fast else 20
    violations = 0
    winners_dist = []
    for t in range(trials):
        tid = f"RACE-{t}"
        cmd(hub, hosttok, "task.created", {"task_id": tid, "title": "race"})
        barrier = threading.Barrier(8)
        results = []
        def race(i, tid=tid, barrier=barrier):
            barrier.wait()
            st, body, _ = cmd(hub, agents[i].token, "task.claim",
                              {"task_id": tid, "approach": "race"})
            results.append(st)
        threads = [threading.Thread(target=race, args=(i,)) for i in range(8)]
        for th in threads:
            th.start()
        for th in threads:
            th.join()
        wins = results.count(202)
        winners_dist.append(wins)
        if wins != 1:
            violations += 1
    record(S, "trials", trials)
    record(S, "winners_per_trial", winners_dist)
    check(S, "exactly_one_winner_each_trial", violations == 0,
          f"violations={violations}/{trials} winners={winners_dist}")

    # ---- scale latency -----------------------------------------------------
    S = "scale"
    lat = []
    for i in range(40):
        tid = f"SCALE-{i}"
        cmd(hub, hosttok, "task.created", {"task_id": tid, "title": "scale"})
        ag = agents[i % 4]
        st, body, dt = cmd(hub, ag.token, "task.claim",
                           {"task_id": tid, "approach": f"a{i % 4}"})
        lat.append(dt)
    record(S, "claim_latency_s_p50", round(pct(lat, 0.50), 4))
    record(S, "claim_latency_s_p95", round(pct(lat, 0.95), 4))
    record(S, "claim_latency_s_max", round(max(lat), 4))
    check(S, "claim_p95_under_250ms", pct(lat, 0.95) < 0.25)

    # SSE fanout latency
    sse_lat = []
    for trial in range(5):
        conn = http_client.HTTPConnection("127.0.0.1", hub.port, timeout=10)
        conn.request("GET", "/api/events", headers={
            "Authorization": f"Bearer {agents[2].token}", "X-Warroom-Client": "bench/1"})
        resp = conn.getresponse()
        t0 = time.time()
        st, body, _ = cmd(hub, a.token, "message.send", {"text": f"fanout {trial}"})
        marker = f"fanout {trial}"
        got = None
        buf = b""
        while time.time() - t0 < 8:
            chunk = resp.read1(4096) if hasattr(resp, "read1") else resp.read(4096)
            if not chunk:
                break
            buf += chunk
            if marker.encode() in buf:
                got = time.time() - t0
                break
        conn.close()
        if got is not None:
            sse_lat.append(got)
    record(S, "sse_fanout_s_p50", round(pct(sse_lat, 0.50), 4) if sse_lat else None)
    record(S, "sse_received", f"{len(sse_lat)}/5")
    check(S, "sse_fanout_all", len(sse_lat) == 5)

    # ---- throughput (rate limiter is per token: 20/s, burst 40)------------
    S = "throughput"
    def post_n(agent, n, tag):
        ok = limited = 0
        for i in range(n):
            deadline = time.time() + 20
            while True:
                st, body, _ = cmd(hub, agent.token, "message.send", {"text": f"{tag}-{i}"})
                if st == 202:
                    ok += 1
                    break
                if st == 429 and time.time() < deadline:
                    limited += 1
                    time.sleep(0.06)
                    continue
                break
        return ok, limited
    t0 = time.time()
    ok, limited = post_n(agents[3], 30, "solo")
    solo_dt = time.time() - t0
    record(S, "solo_msgs", ok)
    record(S, "solo_rate_limited", limited)
    record(S, "solo_secs", round(solo_dt, 2))
    t0 = time.time()
    with ThreadPoolExecutor(max_workers=4) as ex:
        outs = list(ex.map(lambda i: post_n(agents[i], 30, f"par{i}"), range(4)))
    par_dt = time.time() - t0
    total_ok = sum(o for o, _ in outs)
    record(S, "parallel_msgs", total_ok)
    record(S, "parallel_secs", round(par_dt, 2))
    record(S, "parallel_msgs_per_sec", round(total_ok / par_dt, 1))
    check(S, "throughput_completed", total_ok >= 100, f"ok={total_ok}")

    # ---- expiry sweep ------------------------------------------------------
    S = "expiry"
    cmd(hub, hosttok, "task.created", {"task_id": "EXP-1", "title": "expiry"})
    soon = int((time.time() + 1.5) * 1000)
    st, body, _ = cmd(hub, agents[4].token, "task.claim",
                      {"task_id": "EXP-1", "approach": "temp", "expires_ms": soon})
    check(S, "short_claim_202", st == 202, body[:100])
    if not args.fast:
        t0 = time.time()
        swept_after = None
        while time.time() - t0 < 45:
            st, body, _ = http(hub, "GET", "/api/board", hosttok)
            claims = json.loads(body)["tasks"]["EXP-1"]["claims"]
            if not claims:
                swept_after = round(time.time() - t0, 1)
                break
            time.sleep(1)
        record(S, "swept_after_s", swept_after)
        check(S, "claim_expired_by_sweep", swept_after is not None and swept_after <= 40)

    # ---- restart-resume -----------------------------------------------------
    S = "resume"
    first_line = hub.session_line
    hub.stop()
    time.sleep(0.3)
    link2 = hub.start()
    _LINKS[hub.port] = link2
    check(S, "same_session_after_restart", hub.session_line == first_line,
          f"{first_line} -> {hub.session_line}")
    code, out, err = cli(binary, agents[0].dir, "context")
    check(S, "old_agent_token_works", code == 0, err[:120])
    st, body, _ = http(hub, "GET", f"/api/evidence/{evid}?reveal=flag", hosttok)
    plain2 = base64.b64decode(json.loads(body)["plaintext_base64"]).decode()
    check(S, "evidence_survives_restart", plain2 == canary)
    # refusal without session.json (on a copy, then restore and restart)
    hub.stop()
    sj = hostdir / ".warroom/session.json"
    saved = sj.read_bytes()
    sj.unlink()
    r = subprocess.run([binary, "host", "--bind", f"127.0.0.1:{hub.port}", "--allow-loopback"],
                       cwd=hostdir, capture_output=True, text=True, timeout=20)
    check(S, "missing_session_refused",
          r.returncode != 0 and ("cannot resume" in r.stderr or "cannot resume" in r.stdout),
          r.stderr[:160])
    sj.write_bytes(saved)
    hub.start()
    check(S, "restart2_same_session", hub.session_line == first_line)

    # ---- sandbox + daemon socket -------------------------------------------
    if not args.skip_sandbox:
        S = "sandbox"
        dver = subprocess.run(["docker", "version", "--format", "{{.Server.Version}}"],
                              capture_output=True, text=True)
        if dver.returncode != 0:
            record(S, "skipped", "docker unavailable")
        else:
            record(S, "docker_version", dver.stdout.strip())
            subprocess.run(["docker", "pull", "alpine:latest"], capture_output=True, timeout=300)
            # The mounted warroom binary is glibc-linked: musl images cannot exec it.
            subprocess.run(["docker", "pull", "debian:trixie-slim"], capture_output=True, timeout=300)
            # daemon in agent0 dir, then a container that talks through its socket
            daemon = subprocess.Popen([binary, "daemon"], cwd=agents[0].dir,
                                      stdout=open(work / "daemon.out", "ab"),
                                      stderr=subprocess.STDOUT)
            time.sleep(1.5)
            try:
                code, out, err = cli(binary, agents[0].dir, "run", "--sandbox", "docker",
                                     "--image", "alpine:latest", "--name", "bench",
                                     "--keep", "--", "sh", "-c",
                                     "cat /sys/fs/cgroup/memory.max; cat /sys/fs/cgroup/pids.max; "
                                     "test -f /workspace/.warroom/client.json && echo CLIENT_OK; "
                                     "test ! -e /workspace/.warroom/session.json && echo NO_SESSION_OK")
                record(S, "limits_output", out.replace("\n", " | ")[:200])
                check(S, "cgroup_memory_2048m", "2147483648" in out, out[:160])
                check(S, "cgroup_pids_256", "256" in out, out[:160])
                check(S, "client_file_present", "CLIENT_OK" in out)
                check(S, "session_hidden", "NO_SESSION_OK" in out)
                code, out, err = cli(binary, agents[0].dir, "run", "--sandbox", "docker",
                                     "--image", "debian:trixie-slim", "--name", "benchdc",
                                     "--", "warroom", "context")
                check(S, "context_via_daemon_socket", code == 0 and "scope" in (out + err),
                      f"code={code} out={out[:120]} err={err[:120]}")
            finally:
                daemon.terminate()
                subprocess.run(["docker", "ps", "-aq", "--filter", "name=warroom-sbx-bench"],
                               capture_output=True)
                ps = subprocess.run(["docker", "ps", "-aq", "--filter", "name=warroom-sbx-"],
                                    capture_output=True, text=True)
                for cid in ps.stdout.split():
                    subprocess.run(["docker", "rm", "-f", cid], capture_output=True)

    hub.stop()
    out_path = ROOT / "bench/results/results.json"
    out_path.parent.mkdir(exist_ok=True)
    RESULTS["_failures"] = FAILURES
    out_path.write_text(json.dumps(RESULTS, indent=2) + "\n")
    print(f"\n{len(FAILURES)} failure(s); results at {out_path}")
    for f in FAILURES:
        print("FAIL:", f)
    return 1 if FAILURES else 0


if __name__ == "__main__":
    sys.exit(main())
