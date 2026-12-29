"""Removes the build output cargo leaves behind and never uses again: `python3 -I prune-builds.py <target>...`.

- Old builds of this repo's own crates. A version bump or a dependency change gives a crate a new hash, and cargo keeps
  the old outputs: each left the app's 380 MB rlib, its 210 MB test binary and that binary's objects, 16 times in a day.
  A crate's outputs untouched for six hours go, except the newest of each kind, which a crate that rarely changes still
  links. Every build of a crate rewrites its outputs, so one in use is never that old.
- Incremental caches untouched for six hours.
- Object files no debug info names. macOS debug builds keep each binary's objects beside it for its debug info, and
  every incremental build writes new ones without removing the old: 23 GB of them filled the disk in a day. A library's
  are in its rlib as well, where debug info finds them.
- Copies of outside libraries that no build left here was made with. Each change of a version, a feature or the compiler
  builds all of them again under new hashes, about 4 GB for the app, and cargo keeps the old ones: 20 GB in five days.
  Cargo records which copies a unit was built with, so those reached from this repo's own units stay.

The last two go with cargo's lock held, so no build is using them. While a build has it, they wait for the next one.

Cargo 1.100 builds each unit in `<profile>/build/<package>/<hash>/`, its output in `out/`, where `deps/` was: the same
rules hold there, an old unit going as a whole folder.

With `--busy`, another build runs: it may be about to link an object in `deps/` its binary's last link didn't use, so
those stay. An old build is still removed: one untouched for six hours that isn't its crate's newest is only in use when a
build of that variant starts after six hours without one, and then a rerun builds it again.
"""

import fcntl
import glob
import json
import mmap
import os
import re
import shutil
import sys
import time

STALE = 6 * 60 * 60
# An object of the binary `<name>-<hash>` made over five minutes before that binary was last linked isn't one it links: a
# build writes the objects it links within the minute or two it runs.
MARGIN = 5 * 60
OUTPUT = re.compile(r"(lib)?(\w+)-([0-9a-f]{16})(\..*)?")
KINDS = {"": "binary", ".rlib": "rlib", ".rmeta": "rmeta", ".dylib": "dylib"}
UNIT = re.compile(r"[0-9a-f]{16}")
# `chat-<hash>.<codegen unit>.<build id>.rcgu.o`, but `diffy-<hash>.diffy.<hash>-cgu.0.rcgu.o` without a cache.
BUILD_ID = re.compile(r"\.(?!\d+\.)([0-9a-z]+)\.rcgu\.o$")


def size(path):
    # The other build slot may remove what this one is counting.
    try:
        if os.path.isdir(path) and not os.path.islink(path):
            return sum(size(os.path.join(path, name)) for name in os.listdir(path))
        st = os.lstat(path)
    except FileNotFoundError:
        return 0
    return st.st_blocks * 512 if st.st_nlink == 1 else 0


def remove(path):
    freed = size(path)
    if os.path.isdir(path) and not os.path.islink(path):
        shutil.rmtree(path, ignore_errors=True)
    else:
        try:
            os.unlink(path)
        except FileNotFoundError:
            return 0
    return freed


def own(folder, group, root):
    """Whether the output `group` (`<name>-<hash>`) was built from this repo's sources, by its dep-info: cargo hands rustc
    a path inside the repo for its own crates, and one in `~/.cargo` for the rest."""
    try:
        with open(os.path.join(folder, group + ".d"), errors="replace") as info:
            line = info.readline()
    except FileNotFoundError:
        return False
    sources = line.split(": ", 1)[1].split() if ": " in line else []
    if not sources:
        return False
    first = sources[0]
    return not os.path.isabs(first) or (first.startswith(root + os.sep) and f"{os.sep}target{os.sep}" not in first)


def old_builds(folder, root, now):
    """The output groups of this repo's crates in `folder` (a `deps` or `examples`) nothing will link again."""
    groups = {}
    for name in os.listdir(folder):
        match = OUTPUT.fullmatch(name)
        if not match:
            continue
        lib, crate, hash, rest = match.groups()
        ext = rest or ""
        # `liblibc-<hash>.rlib` is the crate libc, `libc-<hash>.d` too.
        if lib and ext not in (".rlib", ".rmeta", ".dylib", ".a"):
            crate = "lib" + crate
        group = groups.setdefault(f"{crate}-{hash}", {"crate": crate, "paths": [], "newest": 0.0, "kinds": {}})
        path = os.path.join(folder, name)
        mtime = os.lstat(path).st_mtime
        group["paths"].append(path)
        group["newest"] = max(group["newest"], mtime)
        if ext in KINDS:
            group["kinds"][KINDS[ext]] = mtime
    newest = {}
    for key, group in groups.items():
        for kind, mtime in group["kinds"].items():
            mark = (group["crate"], kind)
            if mark not in newest or mtime > newest[mark][1]:
                newest[mark] = (key, mtime)
    kept = {key for key, _ in newest.values()}
    return [group for key, group in groups.items() if key not in kept and now - group["newest"] > STALE and own(folder, key, root)]


def old_caches(folder, now):
    """The incremental caches in `folder` untouched for six hours, but each crate's newest."""
    caches = [(name, os.path.join(folder, name)) for name in os.listdir(folder)]
    mtimes = {path: os.lstat(path).st_mtime for _, path in caches}
    newest = {}
    for name, path in caches:
        crate = name.rsplit("-", 1)[0]
        if crate not in newest or mtimes[path] > mtimes[newest[crate]]:
            newest[crate] = path
    return [path for _, path in caches if path not in newest.values() and now - mtimes[path] > STALE]


def unlinked_objects(folder):
    """The object files in `folder` no binary there links."""
    files = os.listdir(folder)
    linked = {f: os.stat(os.path.join(folder, f)).st_mtime for f in files if re.fullmatch(r"\w+-[0-9a-f]{16}", f)}
    for f in files:
        binary = f.split(".", 1)[0]
        if not f.endswith(".o") or binary not in linked:
            continue
        path = os.path.join(folder, f)
        try:
            # The inode's change time: an object an incremental build reuses is linked in again, which sets it.
            if os.lstat(path).st_ctime < linked[binary] - MARGIN:
                yield path
        # The other build slot pruned it first.
        except FileNotFoundError:
            pass


def units(build):
    """The units of cargo 1.100's layout in `build`, as (package, unit folder, its `out`)."""
    for package in os.listdir(build):
        folder = os.path.join(build, package)
        if not os.path.isdir(folder):
            continue
        for unit in os.listdir(folder):
            out = os.path.join(folder, unit, "out")
            if UNIT.fullmatch(unit) and os.path.isdir(out):
                yield package, os.path.join(folder, unit), out


def outputs(out):
    """What a unit's `out` holds that a later build uses, as (name, kind): `wings_native-<hash>` and `shot` are binaries,
    `libwings_native-<hash>.rlib` an rlib of wings_native."""
    found = set()
    for name in os.listdir(out):
        stem, ext = os.path.splitext(name)
        if ext in (".rlib", ".rmeta", ".dylib"):
            found.add((re.sub(r"^lib|-[0-9a-f]{16}$", "", stem), KINDS[ext]))
        elif not ext and os.path.isfile(os.path.join(out, name)):
            found.add((re.sub(r"-[0-9a-f]{16}$", "", name), "binary"))
    return found


def old_units(build, root, now):
    """The unit folders of this repo's packages in `build` nothing will use again: those untouched for six hours that
    aren't the newest of any output of theirs."""
    seen = []
    newest = {}
    for package, unit, out in units(build):
        dep_info = next((name[:-2] for name in os.listdir(out) if name.endswith(".d")), None)
        mtimes = [os.lstat(os.path.join(out, name)).st_mtime for name in os.listdir(out)]
        if dep_info is None or not mtimes:
            continue
        made = max(mtimes)
        kinds = outputs(out)
        seen.append((unit, made, own(out, dep_info, root)))
        for kind in kinds:
            mark = (package, kind)
            if mark not in newest or made > newest[mark][1]:
                newest[mark] = (unit, made)
    kept = {unit for unit, _ in newest.values()}
    return [unit for unit, made, ours in seen if ours and unit not in kept and now - made > STALE]


def folders(target, name):
    """Every profile's folder `name` in `target`, a target triple's too: plugins build in `wasm32-unknown-unknown/`."""
    return [path for pattern in ("*", "*-*/*") for path in glob.glob(os.path.join(glob.escape(target), pattern, name)) if os.path.isdir(path)]


def recorded(unit):
    """Cargo's record of `unit`: its own hash, and the name and hash of each unit it was built with. None without one."""
    folder = os.path.join(unit, "fingerprint")
    try:
        name = next(name for name in os.listdir(folder) if name.endswith(".json"))
        with open(os.path.join(folder, name)) as record, open(os.path.join(folder, name[: -len(".json")])) as own_hash:
            deps = [(dep[1], dep[3]) for dep in json.load(record)["deps"]]
            return int.from_bytes(bytes.fromhex(own_hash.read()), "little"), deps
    except (OSError, StopIteration, ValueError, KeyError, IndexError):
        return None


def unused_libraries(target, root, now):
    """The unit folders in `target` that none of this repo's own units was built with, directly or through another. It
    looks at every profile and triple at once: a plugin's wasm units use macros built for the Mac."""
    records = {}
    by_hash = {}
    used = []
    for build in folders(target, "build"):
        for package in os.listdir(build):
            folder = os.path.join(build, package)
            for hash in os.listdir(folder) if os.path.isdir(folder) else ():
                unit = os.path.join(folder, hash)
                record = recorded(unit)
                if record is None:
                    continue
                records[unit] = record
                by_hash.setdefault(record[0], []).append(unit)
        for _, unit, out in units(build):
            dep_info = next((name[:-2] for name in os.listdir(out) if name.endswith(".d")), None)
            if dep_info and own(out, dep_info, root):
                used.append(unit)
    kept = set()
    while used:
        unit = used.pop()
        if unit in kept:
            continue
        kept.add(unit)
        for name, hash in records[unit][1] if unit in records else ():
            # A build script that ran again since has a new hash, so every run of the package's stays.
            package = os.path.dirname(unit)
            used += by_hash.get(hash) or [other for other in records if os.path.dirname(other) == package and is_run(other)]
    return [unit for unit in records if unit not in kept and now - touched(unit) > STALE]


def is_run(unit):
    """Whether `unit` is a build script's run, not something compiled."""
    return any(name.startswith("run-build-script") for name in os.listdir(os.path.join(unit, "fingerprint")))


def touched(unit):
    folder = os.path.join(unit, "fingerprint")
    return max(os.lstat(os.path.join(folder, name)).st_mtime for name in os.listdir(folder))


def locked(target):
    """Cargo's build locks in `target`, taken: open files that hold them until closed. None when a build has one."""
    held = []
    for build in folders(target, "build"):
        path = os.path.join(os.path.dirname(build), ".cargo-build-lock")
        if not os.path.exists(path):
            continue
        lock = open(path)
        held.append(lock)
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            for lock in held:
                lock.close()
            return None
    return held


def unread_unit_objects(build):
    """The object files in `build` that no debug info names. A binary's names its own objects of its last build, by the
    id each build puts in their names, and a library's copy inside the rlib, never the one beside it."""
    for _, _, out in units(build):
        files = os.listdir(out)
        objects = [name for name in files if name.endswith(".rcgu.o")]
        if any(name.endswith(".rlib") for name in files):
            yield from (os.path.join(out, name) for name in objects)
            continue
        builds = {}
        for name in objects:
            match = BUILD_ID.search(name)
            if match:
                builds.setdefault(match[1], []).append(name)
        binary = next((os.path.join(out, name) for name in files if "." not in name and os.path.isfile(os.path.join(out, name))), None)
        if len(builds) < 2 or binary is None or not os.path.getsize(binary):
            continue
        with open(binary, "rb") as f, mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as text:
            named = {id for id in builds if text.find(f".{id}.rcgu.o".encode()) >= 0}
        # None named: a binary without debug info, which says nothing about its objects.
        for id in builds.keys() - named if named else ():
            yield from (os.path.join(out, name) for name in builds[id])


def prune(target, root, now, busy=False):
    """Removes what `target` (a cargo target folder) holds that nothing uses, and says how many bytes that freed."""
    freed = 0
    for profile in ("debug", "release"):
        for kind in ("deps", "examples"):
            folder = os.path.join(target, profile, kind)
            if not os.path.isdir(folder):
                continue
            # A file the other build slot removed while this one read the folder: the next build prunes the rest.
            try:
                for group in old_builds(folder, root, now):
                    freed += sum(remove(path) for path in group["paths"])
                if profile == "debug" and not busy:
                    freed += sum(remove(path) for path in list(unlinked_objects(folder)))
            except FileNotFoundError:
                continue
        build = os.path.join(target, profile, "build")
        if os.path.isdir(build):
            try:
                freed += sum(remove(unit) for unit in old_units(build, root, now))
            except FileNotFoundError:
                pass
    for caches in folders(target, "incremental"):
        try:
            freed += sum(remove(path) for path in old_caches(caches, now))
        except FileNotFoundError:
            pass
    # After the old units above, whose library copies go with them.
    locks = locked(target)
    if locks is not None:
        # The other build slot can be removing old units itself: the next build prunes the rest.
        try:
            freed += sum(remove(unit) for unit in unused_libraries(target, root, now))
            freed += sum(remove(path) for build in folders(target, "build") for path in list(unread_unit_objects(build)))
        except FileNotFoundError:
            pass
        for lock in locks:
            lock.close()
    return freed


if __name__ == "__main__":
    busy = "--busy" in sys.argv[1:]
    root = os.getcwd()
    freed = sum(prune(os.path.abspath(target), root, time.time(), busy) for target in sys.argv[1:] if target != "--busy")
    if freed > 100_000_000:
        print(f"build.sh: removed {freed / 1e9:.1f} GB of old build output", file=sys.stderr)
