#!/usr/bin/env python3
"""Unified PackageX build, repo-sync, SDK-staging, and test runner.

Lives inside `packagex/` so sibling repositories (`sdk`, `packx`) do not need
their own separate `build.py`. On each run it incrementally mirrors sibling
repositories into `.px-build/repos/` (keeping the original checkouts spotless
while preserving Cargo's incremental build cache), compiles `packagex` and
`sdk`, stages a coherent `.tar.zst` SDK release, assembles a runnable bundle
under `dist/<target_slug>/bin/`, and optionally runs unit tests and Windows/Unix
smoke tests against `examples/hello-app/hello-app.px`.
"""

from __future__ import annotations

import argparse
import os
import platform
import shutil
import subprocess
import sys
from pathlib import Path
from typing import Dict, List, Optional, Sequence, Tuple


REPO_ROOT = Path(__file__).resolve().parent
BUILD_ROOT = REPO_ROOT / ".px-build"
MIRROR_ROOT = BUILD_ROOT / "repos"
SDK_TARGET_DIR = BUILD_ROOT / "target-sdk"
DIST_ROOT = REPO_ROOT / "dist"

# Directories and files skipped when mirroring sibling repositories.
SYNC_IGNORE_NAMES = {
	".git",
	"target",
	"dist",
	".px-build",
	"Cargo.lock",
}

REMOTE_REPOS: Dict[str, Tuple[str, str]] = {
	"sdk": ("https://github.com/Package-X/sdk.git", "feat/sdk-implementation"),
	"packx": ("https://github.com/Package-X/packx.git", "main"),
}


def detect_host_os() -> str:
	"""Maps `platform.system()` to normalized PackageX OS names."""
	sys_name = platform.system().lower()
	if sys_name.startswith("win"):
		return "windows"
	if sys_name == "darwin":
		return "macos"
	return "linux"


def detect_host_arch() -> str:
	"""Maps `platform.machine()` to normalized PackageX architecture names."""
	machine = platform.machine().lower()
	if machine in ("x86_64", "amd64"):
		return "x86_64"
	if machine in ("aarch64", "arm64"):
		return "aarch64"
	return "x86_64"


def default_target_slug(host_os: str, host_arch: str, musl: bool = False) -> str:
	"""Resolves the canonical SDK target slug for the active host or musl override."""
	if host_os == "linux" and musl:
		return f"desktop-{host_arch}-linux-musl"
	return f"desktop-{host_arch}-{host_os}"


def rust_triple_for_slug(target_slug: str) -> Optional[str]:
	"""Maps a canonical target slug to a Rust target triple when explicit targeting is needed."""
	mapping = {
		"desktop-x86_64-windows": "x86_64-pc-windows-msvc",
		"desktop-aarch64-windows": "aarch64-pc-windows-msvc",
		"desktop-x86_64-linux": "x86_64-unknown-linux-gnu",
		"desktop-x86_64-linux-musl": "x86_64-unknown-linux-musl",
		"desktop-aarch64-linux": "aarch64-unknown-linux-gnu",
		"desktop-aarch64-linux-musl": "aarch64-unknown-linux-musl",
		"desktop-x86_64-macos": "x86_64-apple-darwin",
		"desktop-aarch64-macos": "aarch64-apple-darwin",
	}
	return mapping.get(target_slug)


def exe_name(base: str, target_os: str) -> str:
	"""Appends `.exe` when targeting Windows."""
	return f"{base}.exe" if target_os == "windows" else base


def log_step(msg: str) -> None:
	"""Prints a clearly visible phase banner."""
	print(f"\n==> {msg}", flush=True)


def run_cmd(
	cmd: Sequence[str],
	cwd: Optional[Path] = None,
	env: Optional[Dict[str, str]] = None,
	dry_run: bool = False,
) -> None:
	"""Executes a subprocess command, streaming output directly to the console."""
	display_cwd = str(cwd) if cwd else str(REPO_ROOT)
	print(f"  [{display_cwd}] $ {' '.join(cmd)}", flush=True)
	if dry_run:
		return
	merged_env = os.environ.copy()
	if env:
		merged_env.update(env)
	proc = subprocess.run(cmd, cwd=str(cwd) if cwd else None, env=merged_env)
	if proc.returncode != 0:
		raise SystemExit(proc.returncode)


def capture_git_sha(repo_dir: Path) -> str:
	"""Returns the current HEAD commit SHA for provenance metadata, or zeroes if unavailable."""
	try:
		res = subprocess.run(
			["git", "-C", str(repo_dir), "rev-parse", "HEAD"],
			capture_output=True,
			text=True,
			check=True,
		)
		sha = res.stdout.strip()
		if len(sha) == 40:
			return sha
	except Exception:
		pass
	return "0" * 40


def should_copy_file(src: Path, dst: Path) -> bool:
	"""Checks size and mtime so unchanged files keep their timestamps for Cargo caching."""
	if not dst.exists():
		return True
	s_stat = src.stat()
	d_stat = dst.stat()
	if s_stat.st_size != d_stat.st_size:
		return True
	return abs(s_stat.st_mtime - d_stat.st_mtime) > 0.002


def sync_tree(src: Path, dst: Path, dry_run: bool = False) -> Tuple[int, int]:
	"""Incrementally mirrors `src` into `dst`, skipping `.git` and build outputs."""
	copied = 0
	removed = 0
	if not src.is_dir():
		raise FileNotFoundError(f"Source repository directory does not exist: {src}")

	if not dry_run:
		dst.mkdir(parents=True, exist_ok=True)

	# Copy new or modified files from `src` to `dst`.
	expected_rel_paths = set()
	for root, dirs, files in os.walk(src):
		dirs[:] = [d for d in dirs if d not in SYNC_IGNORE_NAMES]
		rel_root = Path(root).relative_to(src)
		dst_root = dst / rel_root
		if not dry_run:
			dst_root.mkdir(parents=True, exist_ok=True)
		for fname in files:
			if fname in SYNC_IGNORE_NAMES:
				continue
			rel_file = rel_root / fname
			expected_rel_paths.add(rel_file)
			s_file = Path(root) / fname
			d_file = dst / rel_file
			if should_copy_file(s_file, d_file):
				copied += 1
				if not dry_run:
					shutil.copy2(s_file, d_file)

	# Remove files and empty directories in `dst` that were deleted from `src`.
	if dst.exists() and not dry_run:
		for root, dirs, files in os.walk(dst, topdown=False):
			dirs[:] = [d for d in dirs if d not in SYNC_IGNORE_NAMES]
			rel_root = Path(root).relative_to(dst)
			for fname in files:
				if fname in SYNC_IGNORE_NAMES:
					continue
				rel_file = rel_root / fname
				if rel_file not in expected_rel_paths:
					(Path(root) / fname).unlink()
					removed += 1
			for dname in dirs:
				d_path = Path(root) / dname
				try:
					if not any(d_path.iterdir()):
						d_path.rmdir()
				except OSError:
					pass

	return copied, removed


def resolve_sibling_repo(
	name: str,
	explicit_path: Optional[Path],
	fetch_if_missing: bool,
	no_copy: bool,
	dry_run: bool,
) -> Optional[Path]:
	"""Finds a sibling repo (`../sdk` or `../packx`) and mirrors it into `.px-build/repos/`."""
	candidate = explicit_path.resolve() if explicit_path else (REPO_ROOT.parent / name)
	mirror_dst = MIRROR_ROOT / name

	if candidate.is_dir():
		if no_copy:
			print(f"  Using sibling '{name}' in-place: {candidate}")
			return candidate
		copied, removed = sync_tree(candidate, mirror_dst, dry_run=dry_run)
		print(f"  Synced '{name}' -> {mirror_dst} ({copied} updated, {removed} removed)")
		return mirror_dst

	if mirror_dst.is_dir():
		print(f"  Using previously mirrored '{name}': {mirror_dst}")
		return mirror_dst

	if fetch_if_missing and name in REMOTE_REPOS:
		url, branch = REMOTE_REPOS[name]
		log_step(f"Cloning missing '{name}' repository from {url} ({branch})")
		if not dry_run:
			MIRROR_ROOT.mkdir(parents=True, exist_ok=True)
		run_cmd(["git", "clone", "--branch", branch, url, str(mirror_dst)], dry_run=dry_run)
		return mirror_dst

	return None


def cargo_profile_flags(profile: str) -> List[str]:
	"""Returns Cargo CLI flags for the requested build profile."""
	return ["--release"] if profile == "release" else []


def resolve_cargo_bin_dir(
	target_dir: Path,
	profile: str,
	rust_triple: Optional[str],
) -> Path:
	"""Computes the directory where Cargo places compiled binaries."""
	if rust_triple:
		return target_dir / rust_triple / profile
	return target_dir / profile


def parse_args(argv: Optional[Sequence[str]] = None) -> argparse.Namespace:
	"""Parses unified CLI arguments for building, syncing, staging, and testing."""
	parser = argparse.ArgumentParser(
		description="Unified PackageX builder: mirrors sibling sdk/packx repos, builds binaries, stages SDKs, and runs Windows/Unix smoke tests.",
	)
	parser.add_argument("--sdk-dir", type=Path, default=None, help="Path to sibling sdk repository (default: ../sdk)")
	parser.add_argument("--packx-dir", type=Path, default=None, help="Path to sibling packx repository (default: ../packx)")
	parser.add_argument("--fetch", action="store_true", help="Clone missing sdk/packx repos into .px-build/repos/ if not found locally")
	parser.add_argument("--no-copy", action="store_true", help="Build directly from ../sdk instead of mirroring into .px-build/repos/")
	parser.add_argument("--sync-only", action="store_true", help="Only mirror sdk and packx into .px-build/repos/ and exit")

	parser.add_argument("--release", action="store_true", help="Build with Cargo --release (size-optimized LTO); default is fast debug profile")
	parser.add_argument("--debug", action="store_true", help="Build with Cargo debug profile (default)")
	parser.add_argument("--target", type=str, default=None, help="Explicit Rust target triple (e.g. x86_64-pc-windows-msvc)")
	parser.add_argument("--target-slug", type=str, default=None, help="Override SDK release target slug (e.g. desktop-x86_64-windows)")
	parser.add_argument("--musl", action="store_true", help="Use Linux musl target slug/triple when running on Linux")
	parser.add_argument("--channel", choices=("stable", "nightly"), default="stable", help="SDK staging channel (default: stable)")
	parser.add_argument("--sdk-version", type=str, default=None, help="Override staged SDK version/release ID")
	parser.add_argument("--skip-sdk", action="store_true", help="Build packagex only without building or staging sdk")
	parser.add_argument("--skip-studio", action="store_true", help="Skip building packx-studio GPUI desktop UI binary")

	parser.add_argument("--check", action="store_true", help="Run cargo check --workspace on packagex and sdk")
	parser.add_argument("--test", action="store_true", help="Run cargo test --workspace on packagex and sdk")
	parser.add_argument("--install-sdk", action="store_true", help="Install the staged SDK .tar.zst into Toolbelt CAS via packx toolbelt install-sdk")
	parser.add_argument("--smoke", action="store_true", help="Run packx check/build/inspect/verify smoke test on examples/hello-app/hello-app.px")
	parser.add_argument("--sandbox-test", action="store_true", help="Also run `packx test examples/hello-app/hello-app.px` (writes to Desktop/HelloApp)")
	parser.add_argument("--all", action="store_true", help="Run full verification: cargo test + build + stage SDK + install SDK + smoke test")
	parser.add_argument("--packx-home", type=Path, default=None, help="Override PACKX_HOME for --install-sdk / --smoke isolation")
	parser.add_argument("--jobs", type=int, default=None, help="Cargo parallel jobs (-j N)")
	parser.add_argument("--clean", action="store_true", help="Remove dist/ and .px-build/ and exit")
	parser.add_argument("--dry-run", action="store_true", help="Preview commands without modifying files or executing builds")
	return parser.parse_args(argv)


def main(argv: Optional[Sequence[str]] = None) -> int:
	"""Entrypoint coordinating repo sync, compilation, SDK staging, and verification."""
	args = parse_args(argv)

	if args.clean:
		log_step("Cleaning dist/ and .px-build/")
		for folder in (DIST_ROOT, BUILD_ROOT):
			if folder.exists():
				print(f"  Removing {folder}")
				if not args.dry_run:
					shutil.rmtree(folder)
		return 0

	if args.all:
		args.test = True
		args.install_sdk = True
		args.smoke = True

	profile = "release" if (args.release and not args.debug) else "debug"
	host_os = detect_host_os()
	host_arch = detect_host_arch()
	target_slug = args.target_slug or default_target_slug(host_os, host_arch, musl=args.musl)
	target_os = "windows" if "windows" in target_slug else ("macos" if "macos" in target_slug else "linux")
	explicit_triple = args.target or (rust_triple_for_slug(target_slug) if args.musl else None)

	sub_env: Dict[str, str] = {}
	if args.packx_home:
		sub_env["PACKX_HOME"] = str(args.packx_home.resolve())

	log_step("Discovering & syncing sibling Package-X repositories")
	sdk_repo = None if args.skip_sdk else resolve_sibling_repo(
		"sdk",
		args.sdk_dir,
		fetch_if_missing=args.fetch,
		no_copy=args.no_copy,
		dry_run=args.dry_run,
	)
	packx_repo = resolve_sibling_repo(
		"packx",
		args.packx_dir,
		fetch_if_missing=args.fetch,
		no_copy=args.no_copy,
		dry_run=args.dry_run,
	)

	if not args.skip_sdk and sdk_repo is None:
		print(
			"  Warning: sibling `sdk` repo not found at ../sdk (pass --fetch to clone, or --skip-sdk to build packagex alone)."
		)

	if args.sync_only:
		print("\nSync complete.")
		return 0

	job_flags = ["-j", str(args.jobs)] if args.jobs else []
	target_flags = ["--target", explicit_triple] if explicit_triple else []
	prof_flags = cargo_profile_flags(profile)

	if args.check:
		log_step("Running cargo check --workspace on packagex")
		run_cmd(["cargo", "check", "--workspace", *job_flags], cwd=REPO_ROOT, dry_run=args.dry_run)
		if sdk_repo is not None:
			log_step("Running cargo check --workspace on mirrored sdk")
			run_cmd(
				["cargo", "check", "--workspace", "--target-dir", str(SDK_TARGET_DIR), *job_flags],
				cwd=sdk_repo,
				dry_run=args.dry_run,
			)
		return 0

	if args.test:
		log_step("Running cargo test --workspace on packagex")
		run_cmd(["cargo", "test", "--workspace", *job_flags], cwd=REPO_ROOT, env=sub_env, dry_run=args.dry_run)
		if sdk_repo is not None:
			log_step("Running cargo test --workspace on mirrored sdk")
			run_cmd(
				["cargo", "test", "--workspace", "--target-dir", str(SDK_TARGET_DIR), *job_flags],
				cwd=sdk_repo,
				env=sub_env,
				dry_run=args.dry_run,
			)

	# Build packagex binaries (`packx`, `px-stub`, `packx-shim`, and optional `packx-studio`).
	px_pkgs = ["px-cli", "px-stub", "px-shim"]
	px_bins = ["packx", "px-stub", "packx-shim"]
	if not args.skip_studio:
		px_pkgs.append("px-studio")
		px_bins.append("packx-studio")

	log_step(f"Building packagex ({profile}) for {target_slug}")
	pkg_flags: List[str] = []
	for p in px_pkgs:
		pkg_flags.extend(["-p", p])
	run_cmd(
		[
			"cargo",
			"build",
			*prof_flags,
			*target_flags,
			*job_flags,
			*pkg_flags,
		],
		cwd=REPO_ROOT,
		dry_run=args.dry_run,
	)

	px_bin_dir = resolve_cargo_bin_dir(REPO_ROOT / "target", profile, explicit_triple)
	bundle_dir = DIST_ROOT / target_slug
	bundle_bin_dir = bundle_dir / "bin"
	if not args.dry_run:
		bundle_bin_dir.mkdir(parents=True, exist_ok=True)

	copied_bins: List[Path] = []
	for bin_base in px_bins:
		fname = exe_name(bin_base, target_os)
		src_bin = px_bin_dir / fname
		dst_bin = bundle_bin_dir / fname
		if not args.dry_run:
			if not src_bin.is_file():
				raise FileNotFoundError(f"Expected built binary missing: {src_bin}")
			shutil.copy2(src_bin, dst_bin)
		copied_bins.append(dst_bin)

	packx_bin = bundle_bin_dir / exe_name("packx", target_os)
	stub_bin = bundle_bin_dir / exe_name("px-stub", target_os)
	studio_bin = bundle_bin_dir / exe_name("packx-studio", target_os)

	# Copy mirrored `packx` plans into `dist/<slug>/packx-plan/` for reference when present.
	if packx_repo is not None and (packx_repo / "plan").is_dir():
		sync_tree(packx_repo / "plan", bundle_dir / "packx-plan", dry_run=args.dry_run)

	staged_archive: Optional[Path] = None
	if sdk_repo is not None:
		log_step(f"Building mirrored sdk ({profile}) for {target_slug}")
		sdk_pkgs = ["-p", "px-sdk-cli"]
		if target_os == "linux":
			sdk_pkgs.extend(["-p", "px-writer-linux"])
		run_cmd(
			[
				"cargo",
				"build",
				*prof_flags,
				*target_flags,
				*job_flags,
				"--target-dir",
				str(SDK_TARGET_DIR),
				*sdk_pkgs,
			],
			cwd=sdk_repo,
			dry_run=args.dry_run,
		)

		sdk_bin_dir = resolve_cargo_bin_dir(SDK_TARGET_DIR, profile, explicit_triple)
		px_sdk_bin = sdk_bin_dir / exe_name("px-sdk", target_os)
		if not args.dry_run:
			if not px_sdk_bin.is_file():
				raise FileNotFoundError(f"Expected built SDK binary missing: {px_sdk_bin}")
			shutil.copy2(px_sdk_bin, bundle_bin_dir / exe_name("px-sdk", target_os))

		appimage_rt = sdk_bin_dir / exe_name("px-appimage-runtime", target_os)
		if not args.dry_run and appimage_rt.is_file():
			shutil.copy2(appimage_rt, bundle_bin_dir / exe_name("px-appimage-runtime", target_os))

		# Stage full coherent SDK release + `.tar.zst` archive under `dist/sdk/`.
		sdk_src_for_git = (args.sdk_dir.resolve() if args.sdk_dir else (REPO_ROOT.parent / "sdk"))
		commit_sha = capture_git_sha(sdk_src_for_git if sdk_src_for_git.is_dir() else sdk_repo)
		if args.sdk_version:
			sdk_version = args.sdk_version
		elif args.channel == "nightly":
			sdk_version = f"nightly.{commit_sha[:8]}"
		else:
			sdk_version = "2.4.0"

		sdk_out_root = DIST_ROOT / "sdk"
		stage_cmd = [
			str(px_sdk_bin),
			"stage-release",
			"--target-slug",
			target_slug,
			"--version",
			sdk_version,
			"--channel",
			args.channel,
			"--commit",
			commit_sha,
			"--stub-bin",
			str(stub_bin),
			"--out-root",
			str(sdk_out_root),
		]
		if appimage_rt.is_file():
			stage_cmd.extend(["--runtime-bin", str(appimage_rt)])

		log_step(f"Staging SDK release ({args.channel} {sdk_version}) into {sdk_out_root}")
		run_cmd(stage_cmd, cwd=REPO_ROOT, dry_run=args.dry_run)

		if not args.dry_run and sdk_out_root.is_dir():
			archives = sorted(sdk_out_root.glob("*.tar.zst"))
			if archives:
				staged_archive = archives[-1]

	def run_install_sdk() -> None:
		if staged_archive is None and not args.dry_run:
			raise FileNotFoundError("No staged SDK .tar.zst archive found to install")
		archive_arg = str(staged_archive) if staged_archive else str(DIST_ROOT / "sdk" / "sdk.tar.zst")
		log_step("Installing staged SDK into Toolbelt CAS")
		run_cmd(
			[str(packx_bin), "toolbelt", "install-sdk", archive_arg, "--engine", "2.4"],
			cwd=REPO_ROOT,
			env=sub_env,
			dry_run=args.dry_run,
		)

	def run_smoke() -> None:
		example_px = REPO_ROOT / "examples" / "hello-app" / "hello-app.px"
		smoke_out = DIST_ROOT / "smoke"
		smoke_env = dict(sub_env)
		if host_os == "windows" and "PACKX_HOME" not in smoke_env:
			# Prototype SDK daemon IPC uses Unix sockets; isolate smoke PACKX_HOME on Windows.
			smoke_env["PACKX_HOME"] = str(BUILD_ROOT / "smoke-home")

		log_step("Running HelloApp smoke check, build, inspect, and verify")
		run_cmd([str(packx_bin), "check", str(example_px)], cwd=REPO_ROOT, env=smoke_env, dry_run=args.dry_run)
		run_cmd(
			[
				str(packx_bin),
				"build",
				str(example_px),
				"--target",
				"exe",
				"--stub",
				str(stub_bin),
				"--out-dir",
				str(smoke_out),
			],
			cwd=REPO_ROOT,
			env=smoke_env,
			dry_run=args.dry_run,
		)

		expected_installer = smoke_out / ("helloapp-1.0.0-setup.exe" if target_os == "windows" else "helloapp-1.0.0-setup")
		if not args.dry_run and not expected_installer.is_file():
			# SDK daemon mode omits `.exe` on Unix hosts; fall back to any built setup artifact.
			candidates = sorted(smoke_out.glob("helloapp-1.0.0-setup*"))
			if candidates:
				expected_installer = candidates[0]
		run_cmd([str(packx_bin), "inspect", str(expected_installer)], cwd=REPO_ROOT, env=smoke_env, dry_run=args.dry_run)
		run_cmd([str(packx_bin), "verify", str(expected_installer)], cwd=REPO_ROOT, env=smoke_env, dry_run=args.dry_run)

		if args.sandbox_test:
			log_step("Running sandboxed HelloApp test install (Desktop/HelloApp)")
			run_cmd(
				[str(packx_bin), "test", str(example_px), "--stub", str(stub_bin)],
				cwd=REPO_ROOT,
				env=smoke_env,
				dry_run=args.dry_run,
			)

		if not args.dry_run and host_os != "windows":
			subprocess.run(
				[str(packx_bin), "sdk", "stop"],
				cwd=str(REPO_ROOT),
				env={**os.environ, **smoke_env},
				stdout=subprocess.DEVNULL,
				stderr=subprocess.DEVNULL,
				check=False,
			)

	if host_os == "windows":
		if args.smoke or args.sandbox_test:
			run_smoke()
		if args.install_sdk:
			run_install_sdk()
	else:
		if args.install_sdk:
			run_install_sdk()
		if args.smoke or args.sandbox_test:
			run_smoke()

	log_step("Build complete")
	print(f"  Bundle bin : {bundle_bin_dir}")
	if staged_archive:
		print(f"  SDK archive: {staged_archive}")
	print("  Quick test commands:")
	if not args.skip_studio:
		print(f"    {studio_bin}")
	print(f"    {packx_bin} check examples/hello-app/hello-app.px")
	print(f"    {packx_bin} test examples/hello-app/hello-app.px")
	print(f"    python build.py --all")
	return 0


if __name__ == "__main__":
	sys.exit(main())
