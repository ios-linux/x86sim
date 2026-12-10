#!/usr/bin/env python3
"""x86Sim corpus: real open-source apps (tests/corpus/corpus.json), each built on Linux and run on an x86Sim device.

For each app: its repository at the pinned commit (shallow fetch, submodules when the entry says so) into
WORK/src/<name>-<commit>, then MCP dev_test on the device of its kind (build with Swift Build or the app's own kind,
install, launch, wait --secs, check it still runs, screenshot), the crash report and log when it died.
An entry may also have: "env" (variables for its build and run, e.g. X86SIM_UNITY_DEVICE), "alive_s" (wait that long
instead of --secs, then the app must still answer: an app whose main thread no longer answers is "hung"), "known" (the
x86Sim issue it fails on until fixed: the report shows it in place of the failure's last line).
One device per kind (corpus-iphone, -ipad, -tv, -watch, -vision; made when missing), booted while this process holds
a phone slot (tests/dev/mcp_dev.py), stopped before the next kind. Apps run one at a time.

Results: WORK/results/<id>.json (+ .png, the MCP log <id>.log), WORK/report.md (a table; frameworks the passing apps
use). A previous result is kept unless --rerun.

Usage: tests/corpus/run.py [--only ID,...] [--tier N] [--device iphone,ipad,tv,watch,vision] [--secs 15]
       [--work ~/scratch/corpus] [--rerun] [--keep] [--list] [--report] [--mcp PATH] [--build-timeout 2400]
Exit status: the number of apps that did not pass.
"""
import argparse
import json
import os
import re
import select
import shutil
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(os.path.dirname(HERE), "dev"))
import mcp_dev  # noqa: E402

DEVICES = {
    "iphone": ("corpus-iphone", "iPhone 17 Pro"),
    "ipad": ("corpus-ipad", "iPad Pro 11-inch (M5)"),
    "tv": ("corpus-tv", "Apple TV 4K (3rd generation) (at 1080p)"),
    "watch": ("corpus-watch", "Apple Watch Series 11 (46mm)"),
    "vision": ("corpus-vision", "Apple Vision Pro (at 1080p)"),
}


class Mcp(mcp_dev.Mcp):
    """mcp_dev.Mcp with a time limit per call: past it the server is killed and the call fails"""

    def __init__(self, path, phone, log, env=None, timeout=600):
        self.timeout = timeout
        self.p = subprocess.Popen([path, "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, bufsize=1, env=env)
        self.phone, self.log, self.n = phone, log, 0
        self.rpc("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "corpus", "version": "1"}})

    def rpc(self, method, params):
        self.n += 1
        self.p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": self.n, "method": method, "params": params}) + "\n")
        end = time.monotonic() + self.timeout
        while True:
            left = end - time.monotonic()
            if left <= 0 or not select.select([self.p.stdout], [], [], left)[0]:
                self.p.kill()
                raise TimeoutError("%s: no answer in %d s" % (params.get("name", method), self.timeout))
            line = self.p.stdout.readline()
            if not line:
                raise RuntimeError("x86sim mcp exited")
            m = json.loads(line)
            if m.get("id") == self.n:
                return m


def sh(args, cwd=None):
    r = subprocess.run(args, cwd=cwd, capture_output=True, text=True)
    if r.returncode:
        raise RuntimeError("%s: %s" % (" ".join(args), (r.stderr or r.stdout).strip()[-600:]))
    return r.stdout


def fetch(app, work):
    """The app's checkout (shared by the entries of one repository and commit)"""
    name = app["repo"].rstrip("/").split("/")[-1]
    d = os.path.join(work, "src", "%s-%s" % (name, app["commit"][:12]))
    if os.path.isfile(os.path.join(d, ".corpus-ok")):
        # every run from the commit's files: a build's own scripts edit sources (Wikipedia's localization tool
        # assumes a case-insensitive disk and adds a second sr-ec.lproj on Linux). Derived data lives in Xcode's
        # DerivedData, outside the checkout; an older build/x86sim one inside it goes (a script phase that formats
        # $SRCROOT, Bilibili's, would read its package checkouts)
        sh(["git", "reset", "-q", "--hard"], d)
        sh(["git", "clean", "-fdq", "-e", ".corpus-ok"], d)
        shutil.rmtree(os.path.join(d, "build", "x86sim"), ignore_errors=True)
        if app.get("submodules"):
            sh(["git", "submodule", "foreach", "-q", "--recursive", "git reset -q --hard && git clean -fdq"], d)
        if app.get("lfs"):
            sh(["git", "lfs", "install", "--local"], d)
            sh(["git", "lfs", "pull", "--include", app["lfs"]], d)
        return d
    os.makedirs(d, exist_ok=True)
    if not os.path.isdir(os.path.join(d, ".git")):
        sh(["git", "init", "-q"], d)
        sh(["git", "remote", "add", "origin", app["repo"]], d)
    sh(["git", "fetch", "-q", "--depth", "1", "origin", app["commit"]], d)
    sh(["git", "checkout", "-q", "--force", "FETCH_HEAD"], d)
    if app.get("submodules"):
        # over HTTPS: a submodule given as git@github.com:... (Delta's) needs no SSH key that way
        sh(["git", "-c", "url.https://github.com/.insteadOf=git@github.com:", "submodule", "update", "-q", "--init", "--recursive", "--depth", "1"], d)
    if app.get("lfs"):
        # the Git LFS files the build uses ("lfs": their paths; Element X copies its development media into the app):
        # a clone without them has pointer files
        sh(["git", "lfs", "install", "--local"], d)
        sh(["git", "lfs", "pull", "--include", app["lfs"]], d)
    open(os.path.join(d, ".corpus-ok"), "w").close()
    return d


def scene_manifest(src, rel):
    """iOS 27 refuses to launch an app built with its SDK that has no UIScene life cycle ("UIScene life cycle is
    required", Apple's simulator too): a storyboard app gets the scene manifest Xcode's template writes, its main
    storyboard as the scene's"""
    import plistlib
    path = os.path.join(src, rel)
    with open(path, "rb") as f:
        d = plistlib.load(f)
    if "UIApplicationSceneManifest" in d:
        return
    board = d.get("UIMainStoryboardFile")
    if not board:
        raise RuntimeError("%s: no UIMainStoryboardFile for a scene manifest" % rel)
    d["UIApplicationSceneManifest"] = {"UIApplicationSupportsMultipleScenes": False, "UISceneConfigurations": {
        "UIWindowSceneSessionRoleApplication": [{"UISceneConfigurationName": "Default Configuration", "UISceneStoryboardFile": board}]}}
    with open(path, "wb") as f:
        plistlib.dump(d, f)


def run_step(src, cmd, a):
    """A command of the project's own (its CI setup), run with bash in the checkout, with Xcode's command line
    (xcodebuild, xcrun, libtool: x86Sim's, of the binary under test) first on PATH as on a Mac. It may build native
    libraries (Provenance's cores): the build's timeout"""
    bin_dir = os.path.join(a.work, "bin")
    sh([a.mcp, "tool", "--wrappers", bin_dir])
    # CORPUS: this folder, for files an entry's steps add to the app (tests/corpus/unity/...)
    env = dict(os.environ, PATH=bin_dir + os.pathsep + os.environ.get("PATH", ""), CORPUS=HERE)
    r = subprocess.run(["bash", "-c", cmd], cwd=src, env=env, capture_output=True, text=True, timeout=a.build_timeout)
    if r.returncode:
        raise RuntimeError("%s: %s" % (cmd, (r.stderr or r.stdout).strip()[-600:]))


PREP = {"scene-manifest": lambda src, arg, a: scene_manifest(src, arg), "run": run_step}


def prep(app, src, a):
    """The entry's prep steps ("NAME:ARG"), each one safe to run again"""
    for step in app.get("prep", []):
        name, _, arg = step.partition(":")
        PREP[name](src, arg, a)


def default_mcp():
    p = mcp_dev.default_mcp()
    return p if os.path.exists(p) else "/srv/projects/x86sim/tools/launcher/target/release/x86sim"


def run_app(app, a, work, phone, log):
    res = {"id": app["id"], "device": app["device"], "phone": phone, "commit": app["commit"], "when": time.strftime("%Y-%m-%d %H:%M")}
    t0 = time.monotonic()
    try:
        src = fetch(app, work)
    except Exception as e:  # noqa: BLE001
        return dict(res, status="fetch-failed", detail=str(e)[-800:])
    res["fetch_s"] = round(time.monotonic() - t0)
    t0 = time.monotonic()
    try:
        prep(app, src, a)
    except Exception as e:  # noqa: BLE001
        return dict(res, status="prep-failed", detail=str(e)[-800:])
    if app.get("prep"):
        res["prep_s"] = round(time.monotonic() - t0)
    env = dict(os.environ)
    env.pop("XCODE_SCHEME", None)
    if app.get("scheme"):
        env["XCODE_SCHEME"] = app["scheme"]
    env.update(app.get("env", {}))
    shot = os.path.join(work, "results", app["id"] + ".png")
    m = Mcp(a.mcp, phone, log, env=env, timeout=a.build_timeout)
    try:
        t0 = time.monotonic()
        try:
            text, err = m.call("dev_test", project=os.path.join(src, app.get("dir") or ""), secs=app.get("alive_s", app.get("secs", a.secs)), screenshot=shot)
        except TimeoutError as e:
            return dict(res, status="timeout", detail=str(e))
        res["run_s"] = round(time.monotonic() - t0)
        if err:
            # the device went away under the app (the host's OOM killer takes a device first): not the app's failure,
            # and the cause is the answer's first line, ahead of the build log
            st = (mcp_dev.phone(m, phone) or {}).get("state")
            if st != "running":
                return dict(res, status="device-lost", detail="%s was %s after the run: %s" % (phone, st, text.strip().splitlines()[0][:300]))
            stage = "run-failed" if "BUILD SUCCEEDED" in text or "== install" in text else "build-failed"
            return dict(res, status=stage, detail=text.strip()[-2500:])
        r = m.data()
        t = r.get("result", {})
        run = t.get("run", {})
        res.update(bundle_id=run.get("bundle_id"), app=run.get("app"), build_run_s=run.get("secs"), pid=t.get("pid"),
                   screenshot=t.get("screenshot"))
        m.timeout = 120
        if t.get("passed") and app.get("alive_s"):
            # running is not enough: a main thread that stopped answering (a stall in the runtime) is a failure too
            m.call("app_state", bundle_id=run.get("bundle_id", ""))
            procs = [p for x in m.data().get("apps", []) for p in x.get("processes", [])]
            busy = [p.get("state", "") for p in procs if not p.get("state", "").startswith(("foreground", "running", "background"))]
            if not procs or busy:
                return dict(res, status="hung" if procs else "died", detail="after %d s: %s" % (app["alive_s"], ", ".join(busy) or "not running"))
            # and an agent reading its screen must not kill it: the first snapshot turns accessibility on inside the
            # running app, which then loads ~130 accessibility bundles (#231: a Unity game died within 1 s)
            m.call("snapshot")
            time.sleep(5)
            m.call("app_state", bundle_id=run.get("bundle_id", ""))
            if not [p for x in m.data().get("apps", []) for p in x.get("processes", [])]:
                logs, _ = m.call("app_logs", bundle_id=run.get("bundle_id", ""), lines=60)
                return dict(res, status="died", detail="after a snapshot: " + logs.strip()[-2400:])
        if t.get("passed"):
            return dict(res, status="ok")
        logs, _ = m.call("app_logs", bundle_id=run.get("bundle_id", ""), lines=60)
        return dict(res, status="died", detail=logs.strip()[-2500:])
    finally:
        try:
            m.close()
        except Exception:  # noqa: BLE001
            m.p.kill()


def report(apps, work):
    rows, ok_fw, all_fw = [], set(), set()
    for app in apps:
        p = os.path.join(work, "results", app["id"] + ".json")
        r = json.load(open(p)) if os.path.exists(p) else {"status": "not run"}
        fw = app.get("frameworks", [])
        all_fw.update(fw)
        if r["status"] == "ok":
            ok_fw.update(fw)
        why = (r.get("detail") or "").strip().splitlines()
        # an app that fails the same way with Xcode, or on a Swift toolchain gap: said so instead of its last line
        if r["status"] != "ok" and (app.get("apple") or app.get("toolchain") or app.get("known")):
            why = ["apple: " + app["apple"]] if app.get("apple") else ["toolchain: " + app["toolchain"]] if app.get("toolchain") else ["known: " + app["known"]]
        rows.append("| %s | %s | %d | %s | %s | %s |" % (app["id"], app["device"], app["tier"], r["status"], r.get("run_s", ""),
                                                      (why[-1][:160] if why and r["status"] != "ok" else "").replace("|", "/")))
    n_ok = sum(1 for x in rows if "| ok |" in x)
    out = ["# x86Sim corpus (%s)" % time.strftime("%Y-%m-%d %H:%M"), "",
           "%d of %d apps pass (built on Linux, installed, still running after the wait)." % (n_ok, len(rows)), "",
           "| app | device | tier | status | build+run s | last line |", "|---|---|---|---|---|---|"] + rows
    out += ["", "Frameworks used by passing apps (%d of %d in the corpus): %s" % (len(ok_fw), len(all_fw), ", ".join(sorted(ok_fw))),
            "", "Not yet covered by a passing app: %s" % ", ".join(sorted(all_fw - ok_fw))]
    open(os.path.join(work, "report.md"), "w").write("\n".join(out) + "\n")
    return n_ok


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--only")
    ap.add_argument("--tier", type=int, default=1)
    ap.add_argument("--device")
    ap.add_argument("--secs", type=int, default=15)
    ap.add_argument("--work", default=os.path.expanduser("~/scratch/corpus"))
    ap.add_argument("--rerun", action="store_true")
    ap.add_argument("--keep", action="store_true", help="leave the devices running")
    ap.add_argument("--list", action="store_true")
    ap.add_argument("--report", action="store_true", help="only rewrite report.md from the results")
    ap.add_argument("--mcp", default=default_mcp())
    ap.add_argument("--build-timeout", type=int, default=2400)
    a = ap.parse_args()
    apps = json.load(open(os.path.join(HERE, "corpus.json")))["apps"]
    if a.only:
        ids = a.only.split(",")
        apps = [x for x in apps if x["id"] in ids]
    else:
        apps = [x for x in apps if x["tier"] <= a.tier]
    if a.device:
        apps = [x for x in apps if x["device"] in a.device.split(",")]
    if a.list:
        for x in apps:
            print("%-22s %-7s tier %d  %s @ %s  %s" % (x["id"], x["device"], x["tier"], x["repo"], x["commit"][:12], x.get("scheme", "")))
        return 0
    os.makedirs(os.path.join(work := a.work, "results"), exist_ok=True)
    if a.report:
        report(apps, work)
        print(os.path.join(work, "report.md"))
        return 0
    failed = 0
    for kind in DEVICES:
        todo = [x for x in apps if x["device"] == kind]
        if not a.rerun:
            todo = [x for x in todo if not os.path.exists(os.path.join(work, "results", x["id"] + ".json"))]
        if not todo:
            continue
        phone, model = DEVICES[kind]
        log = open(os.path.join(work, "results", "%s.log" % phone), "a")
        m = Mcp(a.mcp, phone, log, timeout=1500)
        mcp_dev.ensure_phone(m, phone, model)
        with mcp_dev.phone_slot() as slot:
            print("== %s (%s), slot %s" % (phone, model, slot), flush=True)
            try:
                # a host at its limits (other agents' phones and builds): wait for room, up to 40 minutes
                for _ in range(80):
                    text, err = m.call("sim_start")
                    if not err or "host limit reached" not in text:
                        break
                    print("waiting: %s" % text.strip().splitlines()[-1][:160], flush=True)
                    time.sleep(30)
                if err:
                    raise RuntimeError("sim_start: %s" % text.strip()[-600:])
                print("home screen after %.0f s" % mcp_dev.wait_home(m), flush=True)
                for app in todo:
                    alog = open(os.path.join(work, "results", app["id"] + ".log"), "w")
                    for attempt in (1, 2):
                        try:
                            r = run_app(app, a, work, phone, alog)
                        except Exception as e:  # noqa: BLE001
                            r = {"id": app["id"], "device": kind, "status": "error", "detail": "%s: %s" % (type(e).__name__, e)}
                        if r["status"] != "device-lost" or attempt == 2:
                            break
                        # once more on a fresh boot of the device
                        print("restarting %s (%s)" % (phone, r["detail"][:160]), flush=True)
                        m.must("sim_start")
                        print("home screen after %.0f s" % mcp_dev.wait_home(m), flush=True)
                    json.dump(r, open(os.path.join(work, "results", app["id"] + ".json"), "w"), indent=1)
                    failed += r["status"] != "ok"
                    print("%-6s %-22s %s %s" % ("ok" if r["status"] == "ok" else "FAIL", app["id"], r["status"],
                                                "" if r["status"] == "ok" else (r.get("detail") or "").strip().splitlines()[-1:]), flush=True)
                    report(json.load(open(os.path.join(HERE, "corpus.json")))["apps"], work)
                    if r["status"] in ("timeout", "error") and not mcp_dev.phone(m, phone):
                        break
                    # an app that took the system shell down (SpringBoard / PineBoard gone): the next apps get a
                    # restarted device instead of failing on this one
                    if "is unresponsive" in (r.get("detail") or ""):
                        print("restarting %s (unresponsive)" % phone, flush=True)
                        m.call("sim_restart")
                        print("home screen after %.0f s" % mcp_dev.wait_home(m), flush=True)
            finally:
                if not a.keep:
                    m.call("sim_stop")
        m.close()
    report(json.load(open(os.path.join(HERE, "corpus.json")))["apps"], work)
    print(os.path.join(work, "report.md"))
    return failed


if __name__ == "__main__":
    sys.exit(main())
