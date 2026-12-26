#!/usr/bin/env python3
"""Make what somebody else can install: one archive, and what it should add up to (Python 3 stdlib only).

    scripts/release.py OUT              build the last commit for this computer
    scripts/release.py --twice OUT      build it twice, in two places, and compare every byte
    scripts/release.py --target T OUT   for another system; Cargo has to know how to link for it
    scripts/release.py --check ARCHIVE  install it into a home folder of its own, use it, and take it away

It builds what is committed and nothing else, in a folder of its own, and publishes nothing. The
archive holds a `bin` and a `share`, so unpacking it in ~/.local is all there is to installing it. None
of it belongs where settings, keys or threads are.
"""
import argparse, gzip, hashlib, io, json, os, re, shutil, subprocess, sys, tarfile, tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PROGRAMS = ["skein", "skein-app"]
NAMES = {"apple-darwin": "macos", "unknown-linux-musl": "linux", "unknown-freebsd": "freebsd"}


def run(*cmd, cwd=ROOT, **more):
    return subprocess.run(cmd, cwd=cwd, check=True, stdout=subprocess.PIPE, text=True, **more).stdout


def licences(tree, env, target):
    """The words that the licences of what is linked in want to go along."""
    data = json.loads(run("cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", target, cwd=tree, env=env))
    used = set(re.findall(r"^(\S+) v(\S+)", run("cargo", "tree", "--locked", "--workspace", "--target", target, "-e", "normal", "--prefix", "none", cwd=tree, env=env), re.M))
    out = ["Skein contains these packages. Each is used under one of the licences it names.\n"]
    for p in sorted(data["packages"], key=lambda p: (p["name"], p["version"])):
        if (p["name"], p["version"]) not in used or not p["source"]:
            continue
        out.append(f"\n{'=' * 78}\n{p['name']} {p['version']}: {p['license'] or 'see below'}\n{p['repository'] or ''}\n")
        folder = Path(p["manifest_path"]).parent
        texts = sorted(f for f in folder.iterdir() if f.is_file() and re.match(r"(?i)(licen[cs]e|copying|copyright|notice|unlicense)", f.name))
        if not texts:
            out.append("\n(it brings no text of its own)\n")
        out += [f"\n--- {f.name}\n{f.read_text(encoding='utf-8', errors='replace').strip()}\n" for f in texts]
    return "".join(out)


def build(target):
    """The files of the archive, by their place in it, and the version."""
    commit, when = run("git", "log", "-1", "--format=%H %ct").split()
    with tempfile.TemporaryDirectory(prefix="skein-release-") as room:
        room = Path(room).resolve()
        tree = room / "skein"
        tree.mkdir()
        subprocess.run(["tar", "-x", "-C", tree], input=subprocess.run(["git", "archive", commit], cwd=ROOT, check=True, stdout=subprocess.PIPE).stdout, check=True)
        cargo = Path(os.environ.get("CARGO_HOME") or Path.home() / ".cargo").resolve()
        # Where it was built is nobody's business, and would make each build another one.
        places = [(tree, "/skein"), (room, "/build"), (cargo, "/cargo"), (Path.home(), "/home")]
        env = {k: v for k, v in os.environ.items() if not k.startswith(("RUSTFLAGS", "CARGO_ENCODED", "CARGO_BUILD"))}
        env |= {
            "CARGO_ENCODED_RUSTFLAGS": "\x1f".join(f"--remap-path-prefix={a}={b}" for a, b in reversed(places)),
            "CFLAGS": " ".join(f"-ffile-prefix-map={a}={b}" for a, b in reversed(places)),
            "CARGO_TARGET_DIR": str(room / "target"),
            # Where the parts in C were, for a debugger.
            "CARGO_PROFILE_RELEASE_STRIP": "debuginfo",
            "SOURCE_DATE_EPOCH": when,
            "ZERO_AR_DATE": "1",
        }
        subprocess.run(["cargo", "build", "--release", "--locked", "--target", target], cwd=tree, env=env, check=True)
        version = re.search(r'(?m)^version = "(.*)"', (tree / "Cargo.toml").read_text())[1]
        files = {f"bin/{p}": ((room / "target" / target / "release" / p).read_bytes(), 0o755) for p in PROGRAMS}
        for name, (data, _) in files.items():
            if str(Path.home()).encode() in data or str(room).encode() in data:
                sys.exit(f"release: {name} says where it was built")
        put = lambda place, file, mode=0o644: files.__setitem__(place, ((tree / file).read_bytes(), mode))
        put("bin/skein-login", "login/skein-login", 0o755)
        put("share/man/man1/skein.1", "skein.1")
        put("share/zsh/site-functions/_skein", "_skein")
        put("share/bash-completion/completions/skein", "skein.bash")
        put("share/doc/skein/README.md", "README.md")
        put("share/doc/skein/LICENSE", "LICENSE")
        files["share/doc/skein/THIRD-PARTY"] = (licences(tree, env, target).encode(), 0o644)
        files["share/doc/skein/COMMIT"] = (f"{commit}\n".encode(), 0o644)
        return files, version, int(when)


def pack(files, top, when):
    """The same files give the same bytes."""
    raw = io.BytesIO()
    with tarfile.open(fileobj=raw, mode="w", format=tarfile.USTAR_FORMAT) as tar:
        # Without the folders: where he has a link by such a name, tar would put a folder in its place.
        for name in sorted(files):
            info = tarfile.TarInfo(f"{top}/{name}")
            data, info.mode = files[name]
            info.mtime, info.size = when, len(data)
            tar.addfile(info, io.BytesIO(data))
    out = io.BytesIO()
    with gzip.GzipFile(fileobj=out, mode="wb", mtime=0, filename="") as z:
        z.write(raw.getvalue())
    return out.getvalue()


def make(out, target, twice):
    files, version, when = build(target)
    if twice:
        other = build(target)[0]
        if differ := [f for f in files if files[f] != other[f]]:
            sys.exit(f"release: built twice, these are not the same: {', '.join(differ)}")
        print("built twice: the same bytes")
    arch, system = target.split("-", 1)
    top = f"skein-{version}-{NAMES.get(system, system)}-{'arm64' if arch == 'aarch64' else arch}"
    data = pack(files, top, when)
    out.mkdir(parents=True, exist_ok=True)
    archive = out / f"{top}.tar.gz"
    archive.write_bytes(data)
    # As shasum -c and sha256sum -c read it, for all archives that lie there.
    sums = "".join(f"{hashlib.sha256(f.read_bytes()).hexdigest()}  {f.name}\n" for f in sorted(out.glob("skein-*.tar.gz")))
    (out / "SHA256SUMS").write_text(sums)
    print(f"{archive}: {len(data):,} bytes\n{hashlib.sha256(data).hexdigest()}")
    return archive


def check(archive):
    """As somebody would who never saw the repository."""
    failed = []

    def ok(what, is_so, why=""):
        print(f"{'ok   ' if is_so else 'FAIL '} {what}")
        if not is_so:
            failed.append(what)
            print(f"      {why}")

    sums = archive.parent / "SHA256SUMS"
    if sums.exists():
        ok("its sum is the one that is written down", f"{hashlib.sha256(archive.read_bytes()).hexdigest()}  {archive.name}\n" in sums.read_text())
    with tempfile.TemporaryDirectory(prefix="skein-installed-") as home:
        home = Path(home).resolve()
        local = home / ".local"
        local.mkdir()
        env = {"HOME": str(home), "PATH": "/usr/bin:/bin:/usr/sbin:/sbin", "TERM": "xterm"}

        def skein(*args):
            r = subprocess.run([local / "bin/skein", *args], cwd=home, env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True)
            return r.returncode, r.stdout, r.stderr

        def install():
            subprocess.run(["tar", "-xzf", archive, "--strip-components", "1", "-C", local], check=True)

        install()
        brought = sorted(str(p.relative_to(local)) for p in local.rglob("*") if p.is_file())
        ok("unpacking it is all there is to installing it", (local / "bin/skein").exists() and "share/man/man1/skein.1" in brought, brought)
        version = re.match(r"skein-([\d.]+)-", archive.name)[1]
        ok("it starts and says its version", skein("-V") == (0, f"skein {version}\n", ""), skein("-V"))
        ok("nothing is written before it is asked to", not (home / ".config").exists() and not (home / ".local/state").exists())
        code, out, err = skein("ask", "Hello?")
        ok("without settings it says what to do", code != 0 and "skein config" in err, err)
        code, out, err = skein("config")
        ok("its first settings are written", (home / ".config/skein/roles").is_dir(), out + err)
        ok("the manual is found", "skein" in subprocess.run(["man", "-M", str(local / "share/man"), "-w", "skein"], env=env, capture_output=True, text=True).stdout or not shutil.which("man"))
        ok("it says who else's work is in it", "ring" in (local / "share/doc/skein/THIRD-PARTY").read_text())
        ok("it does not say where it was built", not any(w in p.read_bytes() for w in (b"/Users/", b"/home/runner", b"skein-release-") for p in (local / "bin").iterdir()))

        # His things, from before.
        (home / ".config/skein/routes").mkdir(parents=True, exist_ok=True)
        (home / ".config/skein/routes/here.json").write_text('{"base_url": "http://127.0.0.1:9/v1", "model": "m", "billing": "local"}')
        (home / ".config/skein/roles/mine.json").write_text('{"routes": ["here"]}')
        skein("ask", "-r", "mine", "-n", "old", "Is anybody there?")
        his = lambda: {str(p.relative_to(home)): p.read_bytes() for d in (".config/skein", ".local/state/skein") for p in (home / d).rglob("*") if p.is_file()}
        before = his()
        ok("a question is on record even if nobody answers", any("threads/mine/old" in f for f in before), list(before))
        install()
        ok("installing it again touches nothing of his", his() == before)
        ok("and the thread is still there", "old" in skein("list")[1], skein("list"))
        for f in brought:
            (local / f).unlink()
        ok("taking its files away leaves his", his() == before)
        # Many keep their programs somewhere else, behind a link.
        real = home / "programs"
        (local / "bin").rmdir()
        real.mkdir()
        (real / "other").touch()
        (local / "bin").symlink_to(real)
        subprocess.run(["tar", "-xzf", archive, "--strip-components", "1", "-C", local], stderr=subprocess.DEVNULL)
        ok("a folder that is a link stays one", (local / "bin").is_symlink() and (local / "bin/other").exists())
    print(f"\n{len(failed)} failed" if failed else "\nall passed")
    return bool(failed)


if __name__ == "__main__":
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--target", default=None)
    ap.add_argument("--twice", action="store_true")
    ap.add_argument("--check", action="store_true")
    ap.add_argument("place", type=Path)
    a = ap.parse_args()
    if a.check:
        sys.exit(check(a.place.resolve()))
    host = re.search(r"(?m)^host: (.*)$", run("rustc", "-vV"))[1]
    make(a.place.resolve(), a.target or host, a.twice)
