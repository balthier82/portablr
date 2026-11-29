#!/usr/bin/env python3
"""Portablr versioning and release helper.

    ./portablr-cmd.py                      interactive menu
    ./portablr-cmd.py version              print the current version
    ./portablr-cmd.py bump patch --push    bump, commit, tag and push (starts the CI release build)
    ./portablr-cmd.py release --draft      make sure the draft GitHub release for the current version exists
    ./portablr-cmd.py status               show the latest release workflow runs
    ./portablr-cmd.py publish              turn the draft release of the current version into a public one
    ./portablr-cmd.py appimage             build the AppImage for this machine locally (into dist/)
    ./portablr-cmd.py run                  build and start the app in debug mode
    ./portablr-cmd.py run --inspector --lang it --sandbox

The AppImages (x86_64 and aarch64) are built by GitHub Actions
(.github/workflows/release.yml) whenever a v* tag is pushed; the workflow
attaches them to a draft release.
"""
import argparse
import datetime
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent
CARGO_TOML = ROOT / "Cargo.toml"
CARGO_LOCK = ROOT / "Cargo.lock"
METAINFO = ROOT / "data" / "io.github.balthier82.Portablr.metainfo.xml"
DIST = ROOT / "dist"
APP_NAME = "Portablr"
PACKAGE = "portablr"
RELEASE_BRANCH = "main"
RELEASE_WORKFLOW = "release.yml"
VERSION_PATTERN = r"\d+\.\d+\.\d+(-[0-9A-Za-z.]+)?"


class Console:
    automatic = False

    def step(self, message):
        print(f"\n\033[1;34m==>\033[0m {message}", flush=True)

    def info(self, message):
        print(f"    {message}", flush=True)

    def fail(self, message):
        print(f"\n\033[1;31mError:\033[0m {message}", file=sys.stderr)
        sys.exit(1)

    def ask(self, prompt, default=None):
        if self.automatic and default:
            self.info(f"{prompt}: {default}")
            return default
        suffix = f" [{default}]" if default else ""
        return input(f"{prompt}{suffix}: ").strip() or (default or "")

    def confirm(self, prompt, default=True):
        if self.automatic:
            self.info(f"{prompt} yes")
            return True
        hint = "Y/n" if default else "y/N"
        answer = input(f"{prompt} [{hint}]: ").strip().lower()
        return default if not answer else answer in ("y", "yes")

    def choose(self, prompt, options):
        for index, option in enumerate(options, start=1):
            print(f"  {index}) {option}")
        while True:
            answer = input(f"{prompt} [1-{len(options)}]: ").strip()
            if answer.isdigit() and 1 <= int(answer) <= len(options):
                return int(answer) - 1


class Shell:
    def __init__(self, console):
        self.console = console

    def run(self, command, capture=False):
        self.console.info("$ " + " ".join(str(part) for part in command))
        result = subprocess.run([str(part) for part in command], cwd=ROOT, text=True, capture_output=capture)
        if result.returncode != 0:
            if capture:
                sys.stderr.write(result.stdout or "")
                sys.stderr.write(result.stderr or "")
            self.console.fail(f"command exited with code {result.returncode}")
        return result.stdout if capture else ""

    def output(self, command):
        result = subprocess.run([str(part) for part in command], cwd=ROOT, text=True, capture_output=True)
        return result.stdout.strip() if result.returncode == 0 else None

    def succeeds(self, command):
        return subprocess.run([str(part) for part in command], cwd=ROOT, capture_output=True).returncode == 0

    def require(self, tool):
        if shutil.which(tool) is None:
            self.console.fail(f"'{tool}' is not installed or not on PATH")


class ProjectVersion:
    """The version lives in Cargo.toml; Cargo.lock and the AppStream metainfo follow it."""

    PACKAGE_VERSION = re.compile(r'(\[package\][^\[]*?\nversion\s*=\s*")([^"]+)(")', re.S)
    LOCK_VERSION = re.compile(r'(\[\[package\]\]\nname = "' + PACKAGE + r'"\nversion = ")([^"]+)(")')

    def __init__(self, console):
        self.console = console

    def current(self):
        match = self.PACKAGE_VERSION.search(CARGO_TOML.read_text(encoding="utf-8"))
        if not match:
            self.console.fail(f"no version found in {CARGO_TOML.name}")
        return match.group(2)

    def bumped(self, part):
        major, minor, patch = (int(piece) for piece in self.current().split("-")[0].split(".")[:3])
        if part == "major":
            return f"{major + 1}.0.0"
        if part == "minor":
            return f"{major}.{minor + 1}.0"
        return f"{major}.{minor}.{patch + 1}"

    def files(self):
        return [path for path in (CARGO_TOML, CARGO_LOCK, METAINFO) if path.exists()]

    def write(self, version):
        if not re.fullmatch(VERSION_PATTERN, version):
            self.console.fail(f"invalid version: {version}")
        text = CARGO_TOML.read_text(encoding="utf-8")
        CARGO_TOML.write_text(self.PACKAGE_VERSION.sub(rf"\g<1>{version}\g<3>", text, count=1), encoding="utf-8")
        if CARGO_LOCK.exists():
            text = CARGO_LOCK.read_text(encoding="utf-8")
            CARGO_LOCK.write_text(self.LOCK_VERSION.sub(rf"\g<1>{version}\g<3>", text, count=1), encoding="utf-8")
        if METAINFO.exists():
            text = METAINFO.read_text(encoding="utf-8")
            if f'<release version="{version}"' not in text:
                today = datetime.date.today().isoformat()
                text = text.replace("<releases>", f'<releases>\n    <release version="{version}" date="{today}"/>', 1)
                METAINFO.write_text(text, encoding="utf-8")


class Git:
    def __init__(self, shell, console):
        self.shell = shell
        self.console = console

    def require_release_branch(self):
        branch = self.shell.output(["git", "rev-parse", "--abbrev-ref", "HEAD"])
        if branch != RELEASE_BRANCH:
            self.console.fail(
                f"releases are made from '{RELEASE_BRANCH}', but the current branch is '{branch}': "
                f"run 'git switch {RELEASE_BRANCH} && git pull' first")

    def tag_on_remote(self, tag):
        return bool(self.shell.output(["git", "ls-remote", "--tags", "origin", f"refs/tags/{tag}"]))

    def commit_and_tag(self, version, files, push=None, everything=False):
        self.require_release_branch()
        self.shell.run(["git", "add", "--all"] if everything else ["git", "add", *files])
        if not self.shell.succeeds(["git", "diff", "--cached", "--quiet"]):
            self.shell.run(["git", "commit", "-m", f"Release version {version}"])
        tag = f"v{version}"
        if not self.shell.succeeds(["git", "rev-parse", "-q", "--verify", f"refs/tags/{tag}"]):
            self.shell.run(["git", "tag", "-a", tag, "-m", f"{APP_NAME} {version}"])
        if push if push is not None else self.console.confirm("Push the commit and the tag?", False):
            self.shell.run(["git", "push", "origin", RELEASE_BRANCH])
            self.shell.run(["git", "push", "origin", tag])
            self.console.step(f"Tag {tag} pushed: GitHub Actions is building the AppImages into a draft release")


class GitHubRelease:
    def __init__(self, shell, console, git, version):
        self.shell = shell
        self.console = console
        self.git = git
        self.version = version

    def require_gh(self):
        self.shell.require("gh")
        if not self.shell.succeeds(["gh", "auth", "status"]):
            self.console.fail("the GitHub CLI is not logged in: run 'gh auth login' first")

    def local_packages(self, version):
        return sorted(DIST.glob(f"{APP_NAME}-{version}-*.AppImage*")) if DIST.exists() else []

    def state(self, tag):
        """None when missing, otherwise 'draft' or 'published'."""
        draft = self.shell.output(["gh", "release", "view", tag, "--json", "isDraft", "--jq", ".isDraft"])
        if draft is None:
            return None
        return "draft" if draft == "true" else "published"

    def draft(self, notes_file=None, prerelease=False):
        self.git.require_release_branch()
        self.require_gh()
        version = self.version.current()
        tag = f"v{version}"
        if not self.git.tag_on_remote(tag):
            self.console.step(f"Tag {tag} is not on GitHub yet")
            if not self.console.confirm("Commit the version, create and push the tag now?", False):
                self.console.fail("a release needs its tag on GitHub")
            self.git.commit_and_tag(version, self.version.files(), push=True)
        state = self.state(tag)
        if state == "published":
            self.console.fail(f"release {tag} is already published")
        if state is None:
            self.console.step(f"Draft release {APP_NAME} {version}")
            command = ["gh", "release", "create", tag, "--draft", "--verify-tag", "--title", f"{APP_NAME} {version}"]
            command += ["--notes-file", notes_file] if notes_file else ["--generate-notes"]
            if prerelease:
                command.append("--prerelease")
            self.shell.run(command)
        else:
            self.console.step(f"Draft release {tag} already exists (created by the release workflow)")
            edits = (["--notes-file", notes_file] if notes_file else []) + (["--prerelease"] if prerelease else [])
            if edits:
                self.shell.run(["gh", "release", "edit", tag, *edits])
        packages = self.local_packages(version)
        if packages:
            for package in packages:
                self.console.info(f"{package.name}  {package.stat().st_size / 1_048_576:.1f} MB")
            if self.console.confirm("Upload these local packages too?", False):
                self.shell.run(["gh", "release", "upload", tag, *packages, "--clobber"])
        self.console.info("The AppImages are attached by GitHub Actions; follow them with './portablr-cmd.py status'")
        url = self.shell.output(["gh", "release", "view", tag, "--json", "url", "--jq", ".url"])
        if url:
            self.console.step(f"Draft ready: {url}")

    def status(self):
        self.require_gh()
        self.shell.run(["gh", "run", "list", "--workflow", RELEASE_WORKFLOW, "--limit", "5"])
        tag = f"v{self.version.current()}"
        assets = self.shell.output(["gh", "release", "view", tag, "--json", "assets", "--jq", ".assets[].name"])
        if assets is None:
            self.console.info(f"no GitHub release for {tag} yet")
        else:
            self.console.step(f"Release {tag} ({self.state(tag)})")
            for name in assets.splitlines():
                self.console.info(name)

    def publish(self):
        self.require_gh()
        tag = f"v{self.version.current()}"
        if self.state(tag) != "draft":
            self.console.fail(f"there is no draft release {tag}")
        assets = self.shell.output(["gh", "release", "view", tag, "--json", "assets", "--jq", ".assets[].name"]) or ""
        missing = [arch for arch in ("x86_64", "aarch64") if f"-{arch}.AppImage" not in assets]
        if missing:
            self.console.info(f"missing AppImages: {', '.join(missing)} (the workflow may still be running)")
            if not self.console.confirm("Publish anyway?", False):
                self.console.fail("release not published")
        if not self.console.confirm(f"Publish {tag}? It will be public", False):
            self.console.fail("release not published")
        self.shell.run(["gh", "release", "edit", tag, "--draft=false"])
        self.console.step(f"Published {tag}")


class DebugRunner:
    """Builds and starts Portablr with debugging aids switched on."""

    SANDBOX = ROOT / "target" / "debug-home"

    def __init__(self, shell, console):
        self.shell = shell
        self.console = console

    def run(self, release=False, inspector=False, verbose=False, lang=None, sandbox=False, args=()):
        self.shell.require("cargo")
        env = dict(os.environ, RUST_BACKTRACE="1")
        if inspector:
            env["GTK_DEBUG"] = "interactive"
        if verbose:
            env["G_MESSAGES_DEBUG"] = "all"
        if lang:
            # LANGUAGE wins over LANG/LC_* in the language lookup.
            env["LANGUAGE"] = lang
        if sandbox:
            # Throw-away XDG folders: the real settings, cache, app menu and
            # ~/Applications stay untouched.
            for variable, folder in (("XDG_CONFIG_HOME", "config"), ("XDG_CACHE_HOME", "cache"),
                                     ("XDG_DATA_HOME", "data")):
                path = self.SANDBOX / folder
                path.mkdir(parents=True, exist_ok=True)
                env[variable] = str(path)
            settings = self.SANDBOX / "config" / "portablr" / "settings.json"
            if not settings.exists():
                settings.parent.mkdir(parents=True, exist_ok=True)
                settings.write_text('{"download_dir": "%s"}\n' % (self.SANDBOX / "Applications"), encoding="utf-8")
            self.console.info(f"sandbox: {self.SANDBOX}")
        command = ["cargo", "run"] + (["--release"] if release else []) + (["--", *args] if args else [])
        self.console.step("Starting Portablr" + (" (release build)" if release else " (debug build)"))
        self.console.info("$ " + " ".join(command))
        try:
            return subprocess.call(command, cwd=ROOT, env=env)
        except KeyboardInterrupt:
            return 130


class PortablrCommand:
    def __init__(self):
        self.console = Console()
        self.shell = Shell(self.console)
        self.version = ProjectVersion(self.console)
        self.git = Git(self.shell, self.console)
        self.release = GitHubRelease(self.shell, self.console, self.git, self.version)
        self.debug = DebugRunner(self.shell, self.console)

    def parser(self):
        parser = argparse.ArgumentParser(prog="portablr-cmd.py", description=f"{APP_NAME} versioning and releases")
        commands = parser.add_subparsers(dest="command")
        commands.add_parser("version", help="show the current version")
        bump = commands.add_parser("bump", help="bump the version")
        bump.add_argument("part", choices=["major", "minor", "patch"], nargs="?")
        bump.add_argument("--set", dest="explicit", help="set an explicit version, e.g. 1.2.0")
        bump.add_argument("--git", action="store_true", help="commit and tag the new version")
        bump.add_argument("--push", action="store_true",
                          help="commit every pending change with the new version, tag it and push both "
                               "(starts the CI build of the draft release)")
        release = commands.add_parser("release", help="create the GitHub release of the current version")
        release.add_argument("--draft", action="store_true",
                             help="create it as a draft (the default: CI attaches the AppImages to the draft)")
        release.add_argument("--notes", dest="notes_file", help="release notes file (default: generated from commits)")
        release.add_argument("--prerelease", action="store_true")
        release.add_argument("--force", action="store_true", help="answer yes to every confirmation")
        commands.add_parser("status", help="show the release workflow runs and the assets of the current release")
        publish = commands.add_parser("publish", help="publish the draft release of the current version")
        publish.add_argument("--force", action="store_true", help="answer yes to every confirmation")
        commands.add_parser("appimage", help="build the AppImage for this machine into dist/")
        run = commands.add_parser("run", help="build and start the app in debug mode")
        run.add_argument("--release", action="store_true", help="optimised build instead of the debug one")
        run.add_argument("--inspector", action="store_true", help="open the GTK Inspector")
        run.add_argument("--verbose", action="store_true", help="print GLib/GTK debug messages")
        run.add_argument("--lang", help="interface language, e.g. it, ja, ar, zh_TW")
        run.add_argument("--sandbox", action="store_true",
                         help="use throw-away settings, cache and folders under target/debug-home")
        return parser

    def run(self, argv):
        arguments = self.parser().parse_args(argv)
        if arguments.command is None:
            return self.menu()
        self.console.automatic = getattr(arguments, "force", False)
        return getattr(self, f"command_{arguments.command}")(arguments)

    def menu(self):
        print(f"{APP_NAME} — version {self.version.current()}")
        actions = [
            ("Bump the version", self.interactive_bump),
            ("Draft GitHub release (AppImages built by GitHub Actions)", lambda: self.release.draft()),
            ("Release workflow status", self.release.status),
            ("Publish the draft release", self.release.publish),
            ("Run the app in debug mode", lambda: self.debug.run(
                inspector=self.console.confirm("Open the GTK Inspector?", False),
                sandbox=self.console.confirm("Use a throw-away sandbox home?", False))),
            ("Build the AppImage locally", self.build_appimage),
            ("Quit", lambda: None),
        ]
        index = self.console.choose("Choice", [label for label, _ in actions])
        actions[index][1]()

    def interactive_bump(self):
        current = self.version.current()
        options = [f"patch → {self.version.bumped('patch')}", f"minor → {self.version.bumped('minor')}",
                   f"major → {self.version.bumped('major')}", "explicit version"]
        index = self.console.choose(f"Current version {current}", options)
        target = self.console.ask("New version") if index == 3 else self.version.bumped(["patch", "minor", "major"][index])
        push = self.console.confirm("Commit, tag and push (starts the release build)?", False)
        self.apply_version(target, tag=push or self.console.confirm("Git commit and tag?", False), push=push)

    def apply_version(self, target, tag, push=False):
        if push or tag:
            self.git.require_release_branch()
        self.version.write(target)
        self.console.step(f"Version {target}")
        if push:
            self.git.commit_and_tag(target, self.version.files(), push=True, everything=True)
        elif tag:
            self.git.commit_and_tag(target, self.version.files())

    def build_appimage(self):
        self.shell.run(["bash", ROOT / "packaging" / "build-appimage.sh"])

    def command_version(self, arguments):
        print(self.version.current())

    def command_bump(self, arguments):
        if not arguments.explicit and not arguments.part:
            return self.interactive_bump()
        self.apply_version(arguments.explicit or self.version.bumped(arguments.part), arguments.git, arguments.push)

    def command_release(self, arguments):
        self.release.draft(arguments.notes_file, arguments.prerelease)

    def command_status(self, arguments):
        self.release.status()

    def command_publish(self, arguments):
        self.release.publish()

    def command_appimage(self, arguments):
        self.build_appimage()

    def command_run(self, arguments):
        return self.debug.run(arguments.release, arguments.inspector, arguments.verbose,
                              arguments.lang, arguments.sandbox)


if __name__ == "__main__":
    try:
        sys.exit(PortablrCommand().run(sys.argv[1:]) or 0)
    except KeyboardInterrupt:
        print("\nInterrupted.")
        sys.exit(130)
