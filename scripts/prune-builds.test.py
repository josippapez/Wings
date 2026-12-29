"""Tests for prune-builds.py: `python3 -I scripts/prune-builds.test.py`."""

import fcntl
import importlib.util
import json
import os
import sys
import tempfile
import time
import unittest

# No __pycache__ beside the scripts.
sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("prune_builds", os.path.join(os.path.dirname(os.path.abspath(__file__)), "prune-builds.py"))
prune_builds = importlib.util.module_from_spec(spec)
spec.loader.exec_module(prune_builds)

HOUR = 60 * 60
OUTSIDE = os.path.expanduser("~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/some-0.3.15/src/lib.rs")


class PruneBuilds(unittest.TestCase):
    def setUp(self):
        self.root = os.path.realpath(tempfile.mkdtemp())
        self.target = os.path.join(self.root, "target")
        self.deps = os.path.join(self.target, "debug", "deps")
        self.caches = os.path.join(self.target, "debug", "incremental")
        os.makedirs(self.deps)
        os.makedirs(self.caches)
        self.now = time.time()

    def put(self, folder, name, hours_ago, text="x"):
        path = os.path.join(folder, name)
        with open(path, "w") as f:
            f.write(text)
        at = self.now - hours_ago * HOUR
        os.utime(path, (at, at))
        return path

    def build(self, crate, hash, hours_ago, files, source="src/lib.rs"):
        """An output group: `files` named from `{crate}-{hash}`, and its dep-info naming `source`."""
        paths = [self.put(self.deps, name.format(f"{crate}-{hash}"), hours_ago) for name in files]
        paths.append(self.put(self.deps, f"{crate}-{hash}.d", hours_ago, f"{self.deps}/{crate}-{hash}.d: {source}\n"))
        return paths

    def unit(self, package, hash, hours_ago, files, dep_info="{}", source="src/lib.rs"):
        """A unit of cargo 1.100's layout, `build/<package>/<hash>/`: `files` in its `out`, named from
        `{crate}-{hash}` where the crate is the package's, and its dep-info `dep_info` naming `source`."""
        crate = package.replace("-", "_")
        out = os.path.join(self.target, "debug", "build", package, hash, "out")
        os.makedirs(out)
        os.makedirs(os.path.join(self.target, "debug", "build", package, hash, "fingerprint"))
        paths = [self.put(out, name.format(f"{crate}-{hash}"), hours_ago) for name in files]
        if dep_info is not None:
            name = dep_info.format(f"{crate}-{hash}")
            paths.append(self.put(out, f"{name}.d", hours_ago, f"{out}/{name}.d: {source}\n"))
        return os.path.dirname(out), paths

    def record(self, unit, hash, built_with, hours_ago, kind="lib"):
        """Cargo's record of `unit`, whose own hash is the number `hash`: `built_with` is (name, hash) of each unit it used."""
        folder = os.path.join(unit, "fingerprint")
        name = f"{kind}-{os.path.basename(os.path.dirname(unit))}"
        self.put(folder, name, hours_ago, hash.to_bytes(8, "little").hex())
        self.put(folder, f"{name}.json", hours_ago, json.dumps({"deps": [[1, dep, False, dep_hash] for dep, dep_hash in built_with]}))

    def library(self, package, id, hash, hours_ago, built_with=()):
        """An outside library's unit, with cargo's record of it."""
        unit, _ = self.unit(package, id * 16, hours_ago, ["lib{}.rlib"], source=OUTSIDE)
        self.record(unit, hash, built_with, hours_ago)
        return unit

    def run_prune(self):
        return prune_builds.prune(self.target, self.root, self.now)

    def test_a_file_the_other_build_removed_counts_as_nothing_freed(self):
        gone = os.path.join(self.deps, "libgone-0123456789abcdef.rlib")
        self.assertEqual(prune_builds.size(gone), 0)
        self.assertEqual(prune_builds.remove(gone), 0)

    def test_an_old_build_of_our_own_crate_goes_and_its_newest_stays(self):
        old = self.build("wings_native", "a" * 16, 10, ["lib{}.rlib", "lib{}.rmeta"])
        newest = self.build("wings_native", "b" * 16, 9, ["lib{}.rlib", "lib{}.rmeta"])
        recent = self.build("wings_native", "c" * 16, 2, ["lib{}.rlib"])
        self.run_prune()
        self.assertFalse(any(map(os.path.exists, old)))
        # Older than six hours, but the newest rmeta: a crate that rarely changes still links it.
        self.assertTrue(all(map(os.path.exists, newest)))
        self.assertTrue(all(map(os.path.exists, recent)))

    def test_an_old_test_binary_goes_with_its_object_files(self):
        old = self.build("wings_native", "1" * 16, 10, ["{}", "{}.wings_native.abc-cgu.0.rcgu.o", "{}.dSYM"])
        newest = self.build("wings_native", "2" * 16, 1, ["{}"])
        self.run_prune()
        self.assertFalse(any(map(os.path.exists, old)))
        self.assertTrue(all(map(os.path.exists, newest)))

    def test_a_dependencys_builds_stay_however_old(self):
        source = os.path.expanduser("~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/gpui-pre-0.3.13/src/gpui.rs")
        old = self.build("gpui", "d" * 16, 30, ["lib{}.rlib"], source)
        self.build("gpui", "e" * 16, 1, ["lib{}.rlib"], source)
        # A dependency's generated code is inside the target folder, which isn't ours either.
        generated = self.build("ring", "f" * 16, 30, ["lib{}.rlib"], f"{self.target}/debug/build/ring-1/out/x.rs")
        self.build("ring", "0" * 16, 1, ["lib{}.rlib"])
        self.run_prune()
        self.assertTrue(all(map(os.path.exists, old + generated)))

    def test_a_crate_that_lib_starts_is_kept_apart_from_its_prefix(self):
        # `liblibc-<hash>.rlib` and `libc-<hash>.d` are one build of libc, not of c.
        old = self.build("libc", "3" * 16, 10, [])
        old.append(self.put(self.deps, f"liblibc-{'3' * 16}.rlib", 10))
        self.build("libc", "4" * 16, 1, [])
        self.put(self.deps, f"liblibc-{'4' * 16}.rlib", 1)
        self.run_prune()
        self.assertFalse(any(map(os.path.exists, old)))

    def test_an_old_incremental_cache_goes_but_each_crates_newest_stays(self):
        for name, hours in (("wings_native-0old", 10), ("wings_native-1new", 1), ("wings_agents-0only", 20)):
            os.makedirs(os.path.join(self.caches, name, "s-session"))
            os.utime(os.path.join(self.caches, name), (self.now - hours * HOUR,) * 2)
        self.run_prune()
        self.assertEqual(sorted(os.listdir(self.caches)), ["wings_agents-0only", "wings_native-1new"])

    def test_while_another_build_runs_old_builds_go_but_object_files_stay(self):
        old = self.build("wings_native", "7" * 16, 10, ["{}"])
        self.build("wings_native", "8" * 16, 1, ["{}"])
        binary = self.put(self.deps, f"wings_native-{'9' * 16}", 0)
        unlinked = self.put(self.deps, f"wings_native-{'9' * 16}.wings_native.x-cgu.0.rcgu.o", 0)
        os.utime(binary, (self.now + HOUR,) * 2)
        prune_builds.prune(self.target, self.root, self.now, busy=True)
        self.assertFalse(any(map(os.path.exists, old)))
        self.assertTrue(os.path.exists(unlinked))

    def test_an_object_made_before_its_binarys_last_link_goes(self):
        binary = self.put(self.deps, f"wings_native-{'5' * 16}", 0)
        unlinked = self.put(self.deps, f"wings_native-{'5' * 16}.wings_native.x-cgu.0.rcgu.o", 0)
        linked = self.put(self.deps, f"wings_native-{'6' * 16}.wings_native.x-cgu.0.rcgu.o", 0)
        self.put(self.deps, f"wings_native-{'6' * 16}", 0)
        # Linked an hour after the object was written.
        os.utime(binary, (self.now + HOUR,) * 2)
        self.run_prune()
        self.assertFalse(os.path.exists(unlinked))
        self.assertTrue(os.path.exists(linked))

    def test_an_old_unit_in_cargos_new_layout_goes_and_its_newest_stays(self):
        old, _ = self.unit("wings-native", "a" * 16, 10, ["lib{}.rlib", "lib{}.rmeta", "{}.x.rcgu.o"])
        newest, _ = self.unit("wings-native", "b" * 16, 9, ["lib{}.rlib", "lib{}.rmeta"])
        recent, _ = self.unit("wings-native", "c" * 16, 2, ["lib{}.rlib"])
        tests, _ = self.unit("wings-native", "d" * 16, 20, ["{}"])
        old_example, _ = self.unit("wings-native", "e" * 16, 30, ["shot"], dep_info="shot")
        example, _ = self.unit("wings-native", "f" * 16, 1, ["shot"], dep_info="shot")
        self.run_prune()
        self.assertFalse(os.path.exists(old))
        self.assertFalse(os.path.exists(old_example))
        # The newest rmeta and the only test binary, however old, and anything recent.
        self.assertTrue(all(map(os.path.exists, [newest, recent, tests, example])))

    def test_a_build_scripts_run_and_a_dependencys_units_stay_in_the_new_layout(self):
        run, _ = self.unit("ghostty-sys", "1" * 16, 30, ["bindings.rs"], dep_info=None)
        source = os.path.expanduser("~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/gpui-pre-0.3.15/src/gpui.rs")
        dependency, _ = self.unit("gpui-pre", "2" * 16, 30, ["lib{}.rlib"], source=source)
        self.unit("gpui-pre", "3" * 16, 1, ["lib{}.rlib"], source=source)
        self.run_prune()
        self.assertTrue(os.path.exists(run))
        self.assertTrue(os.path.exists(dependency))

    def test_the_objects_of_a_binarys_earlier_builds_go_however_recent(self):
        # A cache wiped on a full disk sets the change time of the objects it shared with the earlier builds.
        _, (binary, first, second, last, whole, _) = self.unit(
            "chat", "4" * 16, 0, ["{}", "{}.a.1bpy9gf.rcgu.o", "{}.a.1b43f7m.rcgu.o", "{}.a.0b9aq0r.rcgu.o", "{}.chat.84f9cc9031f94b32-cgu.0.rcgu.o"]
        )
        self.put(os.path.dirname(binary), os.path.basename(binary), 0, f"code {last} more code")
        self.run_prune()
        self.assertFalse(any(map(os.path.exists, [first, second])))
        self.assertTrue(all(map(os.path.exists, [binary, last, whole])))

    def test_the_objects_of_a_binary_that_names_none_stay(self):
        _, paths = self.unit("chat", "5" * 16, 0, ["{}", "{}.a.1bpy9gf.rcgu.o", "{}.a.1b43f7m.rcgu.o"])
        self.run_prune()
        self.assertTrue(all(map(os.path.exists, paths)))

    def test_the_objects_beside_a_library_go(self):
        _, (rlib, ours, _) = self.unit("wings-native", "6" * 16, 0, ["lib{}.rlib", "{}.a.1bpy9gf.rcgu.o"])
        _, (library, outside, _) = self.unit("diffy", "7" * 16, 90, ["lib{}.rlib", "{}.diffy.84f9cc9031f94b32-cgu.0.rcgu.o"], source=OUTSIDE)
        self.run_prune()
        self.assertFalse(any(map(os.path.exists, [ours, outside])))
        self.assertTrue(all(map(os.path.exists, [rlib, library])))

    def test_a_quick_plugin_builds_old_cache_goes_too(self):
        caches = os.path.join(self.target, "wasm32-unknown-unknown", "quick", "incremental")
        for name, hours in (("chat-0old", 30), ("chat-1new", 28)):
            os.makedirs(os.path.join(caches, name))
            os.utime(os.path.join(caches, name), (self.now - hours * HOUR,) * 2)
        self.run_prune()
        self.assertEqual(os.listdir(caches), ["chat-1new"])

    def test_a_librarys_copy_no_build_of_ours_was_made_with_goes(self):
        app, _ = self.unit("wings-native", "a" * 16, 1, ["lib{}.rlib"])
        self.record(app, 1, [("gpui", 2)], 1)
        gpui = self.library("gpui-pre", "b", 2, 90, [("syn", 3)])
        syn = self.library("syn", "c", 3, 90)
        old_gpui = self.library("gpui-pre", "d", 4, 90, [("syn", 5)])
        old_syn = self.library("syn", "e", 5, 90)
        # Just built, for a build of ours that failed or isn't done.
        recent = self.library("gpui-pre", "f", 6, 1)
        self.run_prune()
        self.assertTrue(all(map(os.path.exists, [app, gpui, syn, recent])))
        self.assertFalse(any(map(os.path.exists, [old_gpui, old_syn])))

    def test_an_old_build_of_ours_takes_the_library_copies_only_it_used_with_it(self):
        old, _ = self.unit("wings-native", "a" * 16, 10, ["lib{}.rlib"])
        self.record(old, 1, [("gpui", 3), ("syn", 5)], 10)
        newest, _ = self.unit("wings-native", "b" * 16, 9, ["lib{}.rlib"])
        self.record(newest, 2, [("gpui", 4), ("syn", 5)], 9)
        old_gpui = self.library("gpui-pre", "c", 3, 90)
        gpui = self.library("gpui-pre", "d", 4, 90)
        syn = self.library("syn", "e", 5, 90)
        self.run_prune()
        self.assertFalse(any(map(os.path.exists, [old, old_gpui])))
        self.assertTrue(all(map(os.path.exists, [newest, gpui, syn])))

    def test_a_macro_a_wasm_build_uses_stays(self):
        macro = self.library("serde-derive", "a", 1, 90)
        self.library("serde", "b", 2, 90)
        host = self.target
        self.target = os.path.join(host, "wasm32-unknown-unknown")
        plugin, _ = self.unit("chat", "c" * 16, 90, ["lib{}.rlib"])
        self.target = host
        self.record(plugin, 3, [("serde_derive", 1)], 90)
        self.run_prune()
        self.assertTrue(os.path.exists(macro))
        self.assertEqual(sorted(os.listdir(os.path.join(host, "debug", "build", "serde"))), [])

    def test_a_build_script_that_ran_again_keeps_its_runs_and_what_they_used(self):
        app, _ = self.unit("wings-native", "a" * 16, 1, ["lib{}.rlib"])
        self.record(app, 1, [("build_script_build", 99)], 1)
        run, _ = self.unit("wings-native", "b" * 16, 90, ["bindings.rs"], dep_info=None)
        self.record(run, 2, [("cc", 3)], 90, kind="run-build-script-build-script-build")
        cc = self.library("cc", "c", 3, 90)
        self.run_prune()
        self.assertTrue(all(map(os.path.exists, [app, run, cc])))

    def test_while_cargo_builds_the_library_copies_and_objects_stay(self):
        unused = self.library("gpui-pre", "a", 1, 90)
        _, (_, object, _) = self.unit("chat", "b" * 16, 0, ["lib{}.rlib", "{}.a.1bpy9gf.rcgu.o"])
        with open(self.put(os.path.join(self.target, "debug"), ".cargo-build-lock", 0)) as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            self.run_prune()
            self.assertTrue(all(map(os.path.exists, [unused, object])))
        self.run_prune()
        self.assertFalse(any(map(os.path.exists, [unused, object])))


if __name__ == "__main__":
    unittest.main()
