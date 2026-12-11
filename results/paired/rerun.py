"""Re-run every paired case in a scratch copy on the current build.

Per case: copy the folder (symlinks followed), `tdy fit` each target that has a recorded lock,
with that lock in place. A member the recorded lock had accepted and that waits again is
accepted again only when its reason is the recorded one but for the wording "N× below/above the
pile's" (was "N× the pile's"); anything else is left waiting and printed. Then each query is run
to <name>.out.csv. `--edit CASE/FILE=OLD=>NEW` applies one textual edit to a copied file first.
Nothing in PAIRED_DIR is written. Compare afterwards by pointing the two recheck scripts' case
directory at SCRATCH_DIR.
usage: rerun.py TDY_BINARY PAIRED_DIR SCRATCH_DIR [--edit ...]   (SCRATCH_DIR must not exist)
"""
import glob, os, shutil, subprocess, sys, tomllib
tdy, paired, scratch = sys.argv[1:4]
edits = [a[7:] if a.startswith("--edit=") else a for a in sys.argv[4:] if a != "--edit"]
env = dict(os.environ, TDY_BACKEND="none")
def run(args, cwd):
    r = subprocess.run([tdy, "--backend", "none"] + args, cwd=cwd, env=env, capture_output=True, text=True)
    return r.returncode, r.stdout + r.stderr
def members(lock):
    if not os.path.exists(lock): return {}
    d = tomllib.load(open(lock, "rb"))
    def name(m):
        n = m["path"]
        if m.get("sheet"): n += "#" + m["sheet"]
        if m.get("region"): n += "#" + str(m["region"])
        return n
    return {name(m): (m.get("review", ""), m.get("accepted", False)) for m in d.get("member", [])}
def same(old, new):
    return old == new or old == new.replace("× below the pile's", "× the pile's").replace("× above the pile's", "× the pile's")
os.makedirs(scratch)
for case in sorted(glob.glob(paired + "/*/")):
    name = os.path.basename(case.rstrip("/"))
    dst = os.path.join(scratch, name)
    shutil.copytree(case, dst, symlinks=False, ignore=shutil.ignore_patterns("*.out.csv", "out.csv"))
    for e in edits:
        path, change = e.split("=", 1)
        if path.split("/")[0] != name: continue
        old, new = change.split("=>")
        p = os.path.join(scratch, path); s = open(p).read()
        assert s.count(old) == 1, (path, old)
        open(p, "w").write(s.replace(old, new)); print(f"EDIT  {path}: {old!r} -> {new!r}")
    for t in sorted(glob.glob(dst + "/*.tdy.sql")):
        tn = os.path.basename(t); lock = t[:-4] + ".lock"
        if not os.path.exists(lock):
            print(f"SKIP  {name:26s} {tn:28s} no recorded lock (a logged attempt)"); continue
        before = members(lock)
        code, text = run(["fit", tn], dst)
        after = members(lock)
        reaccepted = waiting = 0
        for m, (review, accepted) in after.items():
            if not review or accepted: continue
            old = before.get(m)
            if old and old[1] and same(old[0], review):
                c, tx = run(["fit", tn, "--accept", m], dst); text += tx; reaccepted += 1
                if c != 0: print(f"      accept of {m} failed: {tx.strip().splitlines()[-1][:160]}")
            else:
                waiting += 1; print(f"      WAITS {m}: {review[:230]}")
        open(t[:-8] + ".refit.txt", "w").write(text)
        final = members(lock)
        flags = [w for w in ("GAP", "CONTRADICTS", "re-planned") if w in text]
        kept = sum(1 for m, (r, a) in final.items() if r and a) - reaccepted
        print(f"FIT   {name:26s} {tn:28s} exit {code} members {len(final)} reused {text.count('(existing spec)') + text.count('(hand-written spec)')} "
              f"acceptances carried {kept} re-accepted {reaccepted} waiting {waiting} {' '.join(flags)}", flush=True)
    for q in sorted(glob.glob(dst + "/*.sql")):
        if q.endswith(".tdy.sql"): continue
        base = os.path.basename(q)[:-4]
        out = os.path.join(dst, "out.csv" if base == "q" else base + ".out.csv")
        code, text = run(["query", "-o", out, "--", open(q).read()], dst)
        err = (text.strip().splitlines() or [""])[-1][:200]
        print(f"QUERY {name:26s} {base:28s} exit {code} {'' if code == 0 else err}", flush=True)
