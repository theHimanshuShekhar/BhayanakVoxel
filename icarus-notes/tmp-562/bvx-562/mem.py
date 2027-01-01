import json, os, subprocess, sys, time
repo, filters = sys.argv[1], sys.argv[2].split(",")
limit_kb, limit_s = 8 * 1024 * 1024, 600
build = subprocess.run(["cargo", "test", "-p", "planet-gen", "--lib", "--no-run", "--message-format=json-render-diagnostics"],
                       cwd=repo, stdout=subprocess.PIPE, text=True)
if build.returncode:
    sys.exit("build failed")
exe = [m["executable"] for m in map(json.loads, build.stdout.splitlines())
       if m.get("reason") == "compiler-artifact" and m.get("executable") and m["profile"]["test"]][-1]
cwd = os.path.join(repo, "crates/planet-gen")
env = dict(os.environ, CARGO_MANIFEST_DIR=cwd)
listed = subprocess.run([exe, "--list"], cwd=cwd, env=env, stdout=subprocess.PIPE, text=True).stdout
names = [l[:-6] for l in listed.splitlines() if l.endswith(": test") and any(f in l for f in filters)]
print(len(names), "tests", flush=True)
for name in names:
    log = "/tmp/bvx-562/one.log"
    began = time.time()
    with open(log, "w") as out:
        p = subprocess.Popen([exe, "--exact", name, "--test-threads=1", "--nocapture"], cwd=cwd, env=env,
                             stdout=out, stderr=subprocess.STDOUT)
        peak, killed = 0, ""
        while True:
            pid, status, usage = os.wait4(p.pid, os.WNOHANG)
            if pid:
                break
            try:
                for line in open(f"/proc/{p.pid}/status"):
                    if line.startswith("VmHWM:"):
                        peak = max(peak, int(line.split()[1]))
            except OSError:
                pass
            if peak > limit_kb:
                killed = " (stopped: over 8 GB)"; p.kill()
            elif time.time() - began > limit_s:
                killed = " (stopped: over 600 s)"; p.kill()
            time.sleep(0.1)
    p.returncode = os.waitstatus_to_exitcode(status)
    peak = max(peak, usage.ru_maxrss)
    ok = p.returncode == 0
    print(f"{'PASS' if ok else 'FAIL'} {time.time() - began:7.1f} s {peak/1024:7.0f} MB  {name}{killed}", flush=True)
    if not ok:
        print("\n".join([l for l in open(log).read().splitlines() if l.strip()][-14:]), flush=True)
