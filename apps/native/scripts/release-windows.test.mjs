import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";

const scripts = dirname(new URL(import.meta.url).pathname);
const FEED = "wings-latest-windows-x86_64.json";
const COMMIT = "0123456789abcdef0123456789abcdef01234567";

/** The repo with a run of the Windows workflow, whose `gh`, `git`, `cargo` and signer only log and answer. */
function fixture(t, { event = "push", repo = "josippapez/Wings", branch = "main", workflow = "windows", conclusion = "success", onMain = true, built = ["0.3.0"], check = 0 } = {}) {
  const root = realpathSync(mkdtempSync(join(tmpdir(), "wings-release-windows-")));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const native = join(root, "apps", "native");
  const bin = join(root, "bin");
  for (const folder of [join(native, "scripts"), join(native, "node_modules", ".bin"), join(root, "scripts"), bin]) mkdirSync(folder, { recursive: true });
  cpSync(join(scripts, "release-windows.sh"), join(native, "scripts", "release-windows.sh"));
  writeFileSync(join(root, "test-updater.key"), "the test's key");
  writeFileSync(join(native, "Cargo.toml"), "");
  // Like the real one, it runs the command in the repo's root.
  writeFileSync(join(root, "scripts", "build.sh"), '#!/bin/sh\ncd "$(dirname "$0")/.." && exec "$@"\n');
  const programs = {
    [join(bin, "gh")]: `#!/bin/sh
printf 'gh %s\\n' "$*" >> "$CALL_LOG"
case "$1 $2" in
  "api repos/josippapez/Wings/actions/runs/42") printf '%s\\n' '${event} ${repo} ${branch} .github/workflows/${workflow}.yml ${conclusion} ${COMMIT}' ;;
  "run download") for last do :; done; for version in ${built.join(" ")}; do printf 'installer' > "$last/Wings-$version-windows-x86_64-setup.exe"; done ;;
  *) exit 81 ;;
esac
`,
    [join(bin, "git")]: `#!/bin/sh
case "$*" in
  "fetch --quiet https://github.com/josippapez/Wings.git main") ;;
  "merge-base --is-ancestor ${COMMIT} FETCH_HEAD") exit ${onMain ? 0 : 1} ;;
  "show ${COMMIT}:apps/native/Cargo.toml") printf '[package]\\nname = "wings-native"\\nversion = "0.3.0"\\n' ;;
  *) exit 81 ;;
esac
`,
    // The app's own check, which has to find the feed, its signature and the installer in one folder.
    [join(bin, "cargo")]: `#!/bin/sh
printf 'cargo %s\\n' "$*" >> "$CALL_LOG"
manifest=Cargo.toml previous=
for last do [ "$previous" = --manifest-path ] && manifest=$last; previous=$last; done
[ -f "$manifest" ] || { echo "error: could not find Cargo.toml" >&2; exit 101; }
ls "$last" >> "$CALL_LOG"
exit ${check}
`,
    [join(native, "node_modules", ".bin", "tauri")]: "#!/bin/sh\necho sign >> \"$CALL_LOG\"\nfor last do :; done\nprintf 'test-signature' > \"$last.sig\"\n",
  };
  for (const [path, text] of Object.entries(programs)) {
    writeFileSync(path, text);
    execFileSync("chmod", ["+x", path]);
  }
  const log = join(root, "calls.log");
  writeFileSync(log, "");
  const release = (...args) =>
    spawnSync("sh", [join(native, "scripts", "release-windows.sh"), ...args], {
      encoding: "utf8",
      env: { ...process.env, PATH: `${bin}:${process.env.PATH}`, CALL_LOG: log, WINGS_UPDATER_KEY: join(root, "test-updater.key") },
    });
  return { root, out: join(native, "target/release/bundle/windows"), calls: () => readFileSync(log, "utf8"), release };
}

const files = (folder) => (existsSync(folder) ? readdirSync(folder).sort() : []);

test("signs the run's installer, checks it as the app does and prints the commands without publishing", (t) => {
  const { out, calls, release } = fixture(t);
  const result = release("42", "It's \"new\"");
  assert.equal(result.status, 0, result.stderr);
  const setup = "Wings-0.3.0-windows-x86_64-setup.exe";
  assert.deepEqual(files(out), [setup, "notes.md", FEED, `${FEED}.sig`].sort());
  assert.deepEqual(JSON.parse(readFileSync(join(out, FEED), "utf8")), {
    bundle_identifier: "dev.wings.app",
    version: "0.3.0",
    platform: "windows-x86_64",
    artifact: setup,
    size: 9,
    sha256: createHash("sha256").update("installer").digest("hex"),
    notes: 'It\'s "new"',
  });
  assert.equal(readFileSync(join(out, `${FEED}.sig`), "utf8"), "test-signature");
  assert.equal(readFileSync(join(out, "notes.md"), "utf8"), 'It\'s "new"\n');
  assert.match(calls(), new RegExp(`cargo run .*--features switch --example update_check -- .*\n${setup}\n${FEED}\n${FEED}\\.sig\n`));
  assert.equal(calls().match(/^gh /gm).length, 2, "it only looks at the run and downloads from it");
  assert.match(result.stdout, new RegExp(`gh release create windows-v0\\.3\\.0 "${out}/${setup}" .*--target ${COMMIT} .*--prerelease`));
  assert.match(result.stdout, new RegExp(`gh release upload windows-beta "${out}/${FEED}" "${out}/${FEED}\\.sig"`));
  assert.doesNotMatch(result.stdout, /--latest/);
  assert.doesNotMatch(result.stdout + result.stderr, /the test's key/);
});

test("downloads and signs nothing that this repo's workflow didn't build from its main", (t) => {
  for (const wrong of [
    // A fork's pull request can bring its own windows.yml and call its branch main.
    { event: "pull_request", repo: "someone/Wings" },
    { repo: "someone/Wings" },
    { event: "pull_request" },
    { event: "workflow_dispatch" },
    { branch: "a-branch" },
    // Another workflow named "Windows".
    { workflow: "other" },
    { conclusion: "failure" },
    { conclusion: "null" },
    { onMain: false },
  ]) {
    const { out, calls, release } = fixture(t, wrong);
    const result = release("42");
    assert.equal(result.status, 1, `${JSON.stringify(wrong)} ${result.stderr}`);
    assert.doesNotMatch(calls(), /run download|sign|cargo/, JSON.stringify(wrong));
    assert.deepEqual(files(out), []);
    assert.doesNotMatch(result.stdout, /gh release/);
  }
});

test("signs nothing but the one installer of its commit's version", (t) => {
  for (const built of [["0.2.9"], ["0.3.0", "0.2.9"], []]) {
    const { out, calls, release } = fixture(t, { built });
    const result = release("42");
    assert.equal(result.status, 1, `${built} ${result.stderr}`);
    assert.doesNotMatch(calls(), /sign|cargo/);
    assert.ok(!files(out).includes(FEED));
    assert.doesNotMatch(result.stdout, /gh release/);
  }
});

test("asks for a run by its number only", (t) => {
  for (const run of ["", "42/../43", "latest"]) {
    const { calls, release } = fixture(t);
    assert.equal(release(run).status, 2);
    assert.equal(calls(), "");
  }
});

test("a release the app would refuse leaves no feed, nor an earlier one", (t) => {
  const { out, release } = fixture(t, { check: 1 });
  mkdirSync(out, { recursive: true });
  writeFileSync(join(out, FEED), "stale");
  const result = release("42");
  assert.notEqual(result.status, 0);
  assert.deepEqual(files(out), ["Wings-0.3.0-windows-x86_64-setup.exe", "notes.md"]);
  assert.doesNotMatch(result.stdout, /gh release/);
});

test("without the key it doesn't look at the run", (t) => {
  const { root, calls, release } = fixture(t);
  rmSync(join(root, "test-updater.key"));
  const result = release("42");
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /No updater key/);
  assert.equal(calls(), "");
});
