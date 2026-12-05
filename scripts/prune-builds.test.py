"""Tests for prune-builds.py: `python3 -I scripts/prune-builds.test.py`."""

import importlib.util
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

    def test_an_object_made_before_its_binarys_or_rlibs_last_build_goes_in_the_new_layout(self):
        # Each binary or rlib was made an hour after its object.
        _, (binary, unlinked, _) = self.unit("wings-native", "4" * 16, 0, ["{}", "{}.a.rcgu.o"])
        os.utime(binary, (self.now + HOUR,) * 2)
        _, (rlib, stale, _) = self.unit("wings-native", "5" * 16, 0, ["lib{}.rlib", "{}.c.rcgu.o"])
        os.utime(rlib, (self.now + HOUR,) * 2)
        _, (shot, shot_stale, _) = self.unit("wings-native", "6" * 16, 0, ["shot", "shot.d1.rcgu.o"], dep_info="shot")
        os.utime(shot, (self.now + HOUR,) * 2)
        prune_builds.prune(self.target, self.root, self.now, busy=True)
        self.assertTrue(all(map(os.path.exists, [unlinked, stale, shot_stale])), "another build may still link them")
        self.run_prune()
        self.assertFalse(any(map(os.path.exists, [unlinked, stale, shot_stale])))
        self.assertTrue(all(map(os.path.exists, [binary, rlib, shot])))

    def test_a_recent_object_of_its_unit_stays_in_the_new_layout(self):
        _, (_, linked, _) = self.unit("wings-native", "7" * 16, 0, ["{}", "{}.a.rcgu.o"])
        self.run_prune()
        self.assertTrue(os.path.exists(linked))


if __name__ == "__main__":
    unittest.main()
