//! `px-cli` (`packx`) — Complete developer CLI covering Phases 1–4:
//! `check`, `build` (all 11 targets + sealing + delta + SBOM + feed), `test`,
//! `inspect`, `verify`, `init`, `init-ci`, `preview`, `sign init-ca`, `config`,
//! `clean`, and `toolbelt` (plus `belt` compatibility alias).

use clap::{Parser, Subcommand};
use px_assembler::{
	assemble_target, assemble_target_via_sdk_daemon, ping_sdk_daemon, stop_sdk_daemon,
	wake_sdk_daemon, BuildOptions,
};
use px_runtime::{read_overlay_raw, ExitCode};
use px_spec::TargetOs;
use px_toolbelt::{default_host_triple, ToolbeltStore};
use px_ui_bridge::{run_pxs_preview, UiContext};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{self, Command};

#[derive(Parser)]
#[command(name = "packx", version, about = "PackageX cross-OS installer engine CLI")]
struct Cli {
	#[command(subcommand)]
	command: Commands,
}

#[derive(Subcommand)]
enum Commands {
	/// Lint and validate a `.px` manifest, `.s.px` scripts, and `.pxs` UI schema
	Check {
		#[arg(default_value = "app.px")]
		manifest: PathBuf,
	},
	/// Build native or overlay installers from a `.px` manifest
	Build {
		#[arg(default_value = "app.px")]
		manifest: PathBuf,
		#[arg(long)]
		target: Option<String>,
		#[arg(short, long)]
		out_dir: Option<PathBuf>,
		#[arg(long)]
		stub: Option<PathBuf>,
		#[arg(long)]
		offline: bool,
		#[arg(long)]
		locked: bool,
		#[arg(long, default_value_t = 300)]
		lock_timeout: u64,
		#[arg(long)]
		password_stdin: bool,
		#[arg(long)]
		delta_from: Option<PathBuf>,
		#[arg(long)]
		sdk_daemon: bool,
	},
	/// Build and run a dev-only sandboxed test install into Desktop/<package_name>/
	Test {
		#[arg(default_value = "app.px")]
		manifest: PathBuf,
		#[arg(long)]
		stub: Option<PathBuf>,
	},
	/// Inspect an assembled installer (`-packagex-detail`)
	Inspect {
		installer: PathBuf,
		#[arg(long)]
		json: bool,
		#[arg(long)]
		files: bool,
	},
	/// Cryptographically verify a binary/installer and optionally diff against another build
	Verify {
		path: PathBuf,
		#[arg(long)]
		diff_show: Option<PathBuf>,
	},
	/// Scaffold `.px` + `wizard.pxs` from an existing Cargo/Node/Python/Go project
	Init {
		#[arg(long, default_value = ".")]
		from: PathBuf,
	},
	/// Generate a CI release workflow (`github` or `gitlab`)
	InitCi {
		#[arg(default_value = "github")]
		provider: String,
	},
	/// Preview a `.pxs` installer UI schema in interactive ratatui TUI (or `--snapshot`)
	Preview {
		file: PathBuf,
		#[arg(long)]
		snapshot: bool,
	},
	/// Enterprise local CA & signing operations
	Sign {
		#[command(subcommand)]
		action: SignCommands,
	},
	/// Global signing key configuration across all toolbelt versions
	Config {
		#[arg(long)]
		set_signkey: Option<String>,
		#[arg(long)]
		set_signkey_stdin: bool,
		#[arg(long)]
		target: Option<String>,
		#[arg(long, default_value = "default")]
		profile: String,
	},
	/// Manage versioned toolbelt engines, CAS SDK pool, and `.pxbelt` offline bundles
	#[command(visible_alias = "belt")]
	Toolbelt {
		#[command(subcommand)]
		action: ToolbeltCommands,
	},
	/// Wake, inspect, or stop the packaged SDK worker daemon
	Sdk {
		#[command(subcommand)]
		action: SdkCommands,
	},
	/// Launch the GPUI PackageX Studio desktop UI (optional initial project path)
	Studio {
		project: Option<PathBuf>,
	},
	/// Deeply analyze a project folder (Git, languages, build caches, PE/ELF UI binaries, installers)
	Analyze {
		#[arg(default_value = ".")]
		dir: PathBuf,
		#[arg(long)]
		json: bool,
	},
	/// Clean PackageX-owned test sandboxes and built `dist/` installers
	Clean {
		#[arg(default_value = "app.px")]
		manifest: PathBuf,
	},
}

#[derive(Subcommand)]
enum SdkCommands {
	/// Wake the active packaged SDK daemon in the background
	Wake,
	/// Check whether the local SDK daemon is awake
	Status,
	/// Gracefully stop the running SDK daemon
	Stop,
}

#[derive(Subcommand)]
enum SignCommands {
	/// Generate an offline company-private Root CA + Code Signing certificate via rcgen
	InitCa {
		#[arg(long)]
		org: String,
		#[arg(long, default_value = "./internal-ca")]
		out: PathBuf,
	},
}

#[derive(Subcommand)]
enum ToolbeltCommands {
	/// List installed toolbelt versions and attached sub-belts
	List,
	/// Install a toolbelt package/identity or resolve project requirements (`--required`)
	Install {
		package: Option<String>,
		#[arg(long)]
		required: bool,
		#[arg(long, default_value = "app.px")]
		project: PathBuf,
		#[arg(long)]
		nightly: Option<Option<String>>,
		#[arg(long, default_value_t = 300)]
		lock_timeout: u64,
	},
	/// Install a packaged `.tar.zst` SDK release into the CAS SDK pool
	InstallSdk {
		archive: PathBuf,
		#[arg(long, default_value = "2.4")]
		engine: String,
		#[arg(long, default_value_t = 300)]
		lock_timeout: u64,
	},
	/// Remove an installed toolbelt version (reference-counted CAS cleanup)
	Remove {
		version: String,
		#[arg(long, default_value_t = 300)]
		lock_timeout: u64,
	},
	/// Garbage-collect unreferenced CAS modules and stale `.tmp.<pid>` folders
	Prune {
		#[arg(long, default_value_t = 300)]
		lock_timeout: u64,
	},
	/// Export a portable `.pxbelt` offline bundle
	Export {
		version: String,
		#[arg(short, long)]
		output: PathBuf,
	},
	/// Import an air-gapped `.pxbelt` bundle into the local CAS pool
	Import {
		bundle: PathBuf,
		#[arg(long, default_value_t = 300)]
		lock_timeout: u64,
	},
}

fn main() {
	let cli = Cli::parse();

	match cli.command {
		Commands::Check { manifest } => cmd_check(&manifest),
		Commands::Build {
			manifest,
			target,
			out_dir,
			stub,
			offline,
			locked,
			lock_timeout,
			password_stdin,
			delta_from,
			sdk_daemon,
		} => cmd_build(
			&manifest,
			target,
			out_dir,
			stub,
			offline || locked,
			lock_timeout,
			password_stdin,
			delta_from,
			sdk_daemon,
		),
		Commands::Test { manifest, stub } => cmd_test(&manifest, stub),
		Commands::Inspect {
			installer,
			json,
			files,
		} => cmd_inspect(&installer, json, files),
		Commands::Verify { path, diff_show } => cmd_verify(&path, diff_show.as_deref()),
		Commands::Init { from } => cmd_init(&from),
		Commands::InitCi { provider } => cmd_init_ci(&provider),
		Commands::Preview { file, snapshot } => cmd_preview(&file, snapshot),
		Commands::Sign { action } => match action {
			SignCommands::InitCa { org, out } => cmd_init_ca(&org, &out),
		},
		Commands::Config {
			set_signkey,
			set_signkey_stdin,
			target,
			profile,
		} => cmd_config(set_signkey, set_signkey_stdin, target, &profile),
		Commands::Toolbelt { action } => cmd_toolbelt(action),
		Commands::Sdk { action } => cmd_sdk(action),
		Commands::Studio { project } => cmd_studio(project),
		Commands::Analyze { dir, json } => cmd_analyze(&dir, json),
		Commands::Clean { manifest } => cmd_clean(&manifest),
	}
}

fn cmd_sdk(action: SdkCommands) {
	let store = ToolbeltStore::open_default();
	match action {
		SdkCommands::Wake => match wake_sdk_daemon(&store) {
			Ok(st) => println!(
				"SDK daemon awake: {}@{} ({}, pid {}) at {}",
				st.package_id,
				st.release_id,
				st.channel,
				st.pid,
				store.sdk_socket_path().display()
			),
			Err(e) => {
				eprintln!("Failed waking SDK daemon: {e}");
				process::exit(ExitCode::GenericError.code());
			}
		},
		SdkCommands::Status => match ping_sdk_daemon(&store) {
			Ok(st) => println!(
				"SDK daemon status: AWAKE ({}@{} | {} | pid {})",
				st.package_id, st.release_id, st.channel, st.pid
			),
			Err(_) => {
				if let Some(sdk) = store.active_sdk() {
					println!(
						"SDK daemon status: ASLEEP (installed {}@{} [{}])",
						sdk.package_id, sdk.version, sdk.channel
					);
				} else {
					println!("SDK daemon status: NOT INSTALLED");
				}
			}
		},
		SdkCommands::Stop => match stop_sdk_daemon(&store) {
			Ok(()) => println!("SDK daemon stopped."),
			Err(e) => {
				eprintln!("Failed stopping SDK daemon: {e}");
				process::exit(ExitCode::GenericError.code());
			}
		},
	}
}

fn cmd_check(manifest_path: &Path) {
	let manifest = match px_spec::parse_file(manifest_path) {
		Ok(m) => m,
		Err(e) => {
			eprintln!("Error: {e}");
			process::exit(ExitCode::GenericError.code());
		}
	};

	let mut report = px_spec::lint(&manifest);
	let project_root = manifest_path.parent().unwrap_or_else(|| Path::new("."));

	// Validate `.s.px` scripts + `.pxs` UI schema across target OS steps.
	for os in [TargetOs::Windows, TargetOs::MacOs, TargetOs::Linux] {
		if let Ok(steps) = px_spec::resolve_steps(&manifest, os) {
			for step in &steps {
				if step.step_type == "script" {
					if let Some(ref entry) = step.entry {
						let sp = project_root.join(entry);
						if let Err(e) = px_script::compile_spx_file(&sp) {
							report.errors.push(format!("[{os}] {e}"));
						}
					}
				}
			}
			if !manifest.ui.entry.is_empty() && manifest.ui.mode == "schema" {
				let ui_path = project_root.join(&manifest.ui.entry);
				match px_ui_compiler::parse_pxs_file(&ui_path) {
					Ok(schema) => {
						let ui_rep = px_ui_compiler::validate_pxs_for_manifest(&schema, &manifest, &steps);
						report.errors.extend(ui_rep.errors);
						report.warnings.extend(ui_rep.warnings);
					}
					Err(e) => report.errors.push(e),
				}
			}
		}
	}

	for w in &report.warnings {
		eprintln!("Warning: {w}");
	}
	for err in &report.errors {
		eprintln!("Error: {err}");
	}

	if report.is_ok() {
		println!(
			"packx check passed: {} v{} ({} warning(s))",
			manifest.package.name,
			manifest.package.version,
			report.warnings.len()
		);
	} else {
		process::exit(ExitCode::GenericError.code());
	}
}

#[allow(clippy::too_many_arguments)]
fn cmd_build(
	manifest_path: &Path,
	target_override: Option<String>,
	out_dir: Option<PathBuf>,
	stub: Option<PathBuf>,
	offline: bool,
	lock_timeout: u64,
	password_stdin: bool,
	delta_from: Option<PathBuf>,
	sdk_daemon: bool,
) {
	let manifest = match px_spec::parse_file(manifest_path) {
		Ok(m) => m,
		Err(e) => {
			eprintln!("Error: {e}");
			process::exit(ExitCode::GenericError.code());
		}
	};

	let report = px_spec::lint(&manifest);
	for w in &report.warnings {
		eprintln!("Warning: {w}");
	}
	if !report.is_ok() {
		for err in &report.errors {
			eprintln!("Error: {err}");
		}
		process::exit(ExitCode::GenericError.code());
	}

	// Enforce offline/locked toolbelt checks if `--offline` / `--locked` is requested.
	let store = ToolbeltStore::open_default();
	if offline && !store.toolbelt_dir(&manifest.package.engine).exists() {
		eprintln!(
			"{}",
			store.format_offline_error(&manifest.package.engine, &default_host_triple())
		);
		process::exit(ExitCode::OfflineBeltMissing.code());
	}
	if !offline && !store.toolbelt_dir(&manifest.package.engine).exists() {
		let triples = ToolbeltStore::required_triples_for_manifest(&manifest);
		if let Err(e) = store.provision_engine(
			&manifest.package.engine,
			"stable",
			None,
			&triples,
			std::env::current_exe().ok().as_deref(),
			lock_timeout,
		) {
			eprintln!("Toolbelt provision failed: {e}");
			process::exit(ExitCode::LockTimeout.code());
		}
	}

	let seal_password = if password_stdin {
		let mut s = String::new();
		let _ = std::io::stdin().read_to_string(&mut s);
		Some(s.trim_end_matches(&['\r', '\n'][..]).to_string())
	} else {
		std::env::var("PACKX_SEAL_PASSWORD").ok()
	};

	let stub_path = resolve_stub_path(stub);
	let dest_dir = out_dir.unwrap_or_else(|| PathBuf::from("dist"));
	let targets: Vec<String> = match target_override {
		Some(t) => vec![t],
		None if !manifest.package.targets.is_empty() => manifest.package.targets.clone(),
		None => vec!["exe".to_string()],
	};

	let opts = BuildOptions {
		seal_password,
		delta_from,
		..Default::default()
	};

	let use_daemon = sdk_daemon || store.active_sdk().is_some();

	for t in targets {
		let res = if use_daemon {
			assemble_target_via_sdk_daemon(&store, &t, manifest_path, &manifest, &stub_path, &dest_dir, &opts)
		} else {
			assemble_target(&t, manifest_path, &manifest, &stub_path, &dest_dir, &opts)
		};
		match res {
			Ok(art) => {
				println!(
					"Built [{}]: {}\n  SHA-256 : {}\n  Files   : {} ({} B -> {} B)",
					art.target_name,
					art.output_path.display(),
					art.installer_sha256,
					art.file_count,
					art.estimated_bytes,
					art.compressed_bytes
				);
				if let Some(ref sdk_via) = art.via_sdk_daemon {
					println!("  SDK     : {sdk_via}");
				}
				if let Some(ref code) = art.generated_recovery_code {
					println!("  Recovery Key (SAVE OFFLINE): {code}");
				}
				if let Some(ref sbom) = art.sbom_path {
					println!("  SBOM    : {}", sbom.display());
				}
				if let Some(ref feed) = art.feed_path {
					println!("  Feed    : {}", feed.display());
				}
				if let Some(ref delta) = art.delta_patch_path {
					println!("  Delta   : {}", delta.display());
				}
			}
			Err(e) => {
				eprintln!("Build failed for target '{t}': {e}");
				process::exit(ExitCode::GenericError.code());
			}
		}
	}
}

fn cmd_test(manifest_path: &Path, stub: Option<PathBuf>) {
	let manifest = match px_spec::parse_file(manifest_path) {
		Ok(m) => m,
		Err(e) => {
			eprintln!("Error: {e}");
			process::exit(ExitCode::GenericError.code());
		}
	};

	let report = px_spec::lint(&manifest);
	if !report.is_ok() {
		for err in &report.errors {
			eprintln!("Error: {err}");
		}
		process::exit(ExitCode::GenericError.code());
	}

	let stub_path = resolve_stub_path(stub);
	let exe_suffix = if cfg!(target_os = "windows") { ".exe" } else { "" };
	let slug = manifest.package.name.to_lowercase().replace(' ', "-");
	let sandbox_installer = std::env::temp_dir().join(format!("packx-test-{slug}{exe_suffix}"));

	let opts = BuildOptions {
		seal_password: std::env::var("PACKX_SEAL_PASSWORD").ok(),
		..Default::default()
	};
	let art = match px_assembler::assemble_overlay_installer(
		manifest_path,
		&manifest,
		&stub_path,
		&sandbox_installer,
		TargetOs::current(),
		&opts,
	) {
		Ok(a) => a,
		Err(e) => {
			eprintln!("Sandbox build failed: {e}");
			process::exit(ExitCode::GenericError.code());
		}
	};

	println!("Running sandboxed test install for {}...", manifest.package.name);
	let status = Command::new(&art.output_path)
		.arg("--sandbox-desktop")
		.status();
	let _ = fs::remove_file(&art.output_path);

	match status {
		Ok(s) if s.success() => {
			let desktop = px_spec::expand_tokens("$desktop$", TargetOs::current(), None);
			let sim_path = PathBuf::from(desktop)
				.join(&manifest.package.name)
				.join("simulated-mutations.json");
			println!("Sandbox test succeeded! Simulated mutations: {}", sim_path.display());
		}
		Ok(s) => process::exit(s.code().unwrap_or(1)),
		Err(e) => {
			eprintln!("Failed to run sandbox installer: {e}");
			process::exit(ExitCode::GenericError.code());
		}
	}
}

fn cmd_inspect(installer: &Path, json: bool, files: bool) {
	match read_overlay_raw(installer) {
		Ok(res) => {
			print!("{}", px_assembler::format_detail_raw(&res, json, files));
		}
		Err(e) => {
			eprintln!("Inspect failed: {e}");
			process::exit(ExitCode::IntegrityMismatch.code());
		}
	}
}

fn cmd_verify(path: &Path, diff_show: Option<&Path>) {
	match px_assembler::verify_and_diff(path, diff_show) {
		Ok(out) => print!("{out}"),
		Err(e) => {
			eprintln!("Verify failed: {e}");
			process::exit(ExitCode::IntegrityMismatch.code());
		}
	}
}

fn cmd_init(from: &Path) {
	match px_assembler::scaffold_from_project(from) {
		Ok((px, pxs)) => println!("Scaffolded {} and {}", px.display(), pxs.display()),
		Err(e) => {
			eprintln!("Init failed: {e}");
			process::exit(ExitCode::GenericError.code());
		}
	}
}

fn cmd_init_ci(provider: &str) {
	match px_assembler::emit_ci_workflow(provider, Path::new(".")) {
		Ok(p) => println!("Generated CI workflow: {}", p.display()),
		Err(e) => {
			eprintln!("init-ci failed: {e}");
			process::exit(ExitCode::GenericError.code());
		}
	}
}

fn cmd_preview(file: &Path, snapshot: bool) {
	let schema = match px_ui_compiler::parse_pxs_file(file) {
		Ok(s) => s,
		Err(e) => {
			eprintln!("Preview error: {e}");
			process::exit(ExitCode::GenericError.code());
		}
	};
	let mut ctx = UiContext::default();
	ctx.vars.insert("package.name".to_string(), "PreviewApp".to_string());
	ctx.vars.insert("package.version".to_string(), "1.0.0".to_string());
	ctx.vars.insert("package.publisher".to_string(), "PackageX".to_string());
	ctx.vars.insert("assembly.estimated_size_human".to_string(), "12.4 MB".to_string());
	ctx.vars.insert("assembly.install_dir".to_string(), "~/.local/share/preview".to_string());
	ctx.progress_percent = 65;

	if let Err(e) = run_pxs_preview(&schema, &ctx, snapshot) {
		eprintln!("Preview failed: {e}");
		process::exit(ExitCode::GenericError.code());
	}
}

fn cmd_init_ca(org: &str, out: &Path) {
	match px_crypto::init_local_ca(org, out) {
		Ok(ca) => {
			println!(
				"Generated offline Company CA in {}\n  Leaf Thumbprint (SHA-256): {}",
				out.display(),
				ca.thumbprint_sha256
			);
		}
		Err(e) => {
			eprintln!("init-ca failed: {e}");
			process::exit(ExitCode::GenericError.code());
		}
	}
}

fn cmd_config(
	set_signkey: Option<String>,
	set_signkey_stdin: bool,
	target: Option<String>,
	profile: &str,
) {
	let secret = if set_signkey_stdin {
		let mut buf = String::new();
		let _ = std::io::stdin().read_to_string(&mut buf);
		buf.trim().to_string()
	} else if let Some(val) = set_signkey {
		val
	} else {
		eprintln!("Pass --set-signkey=<path-or-key> or --set-signkey-stdin");
		process::exit(ExitCode::GenericError.code());
	};

	let store = ToolbeltStore::open_default();
	match store.set_signkey(&secret, target.as_deref(), profile) {
		Ok(slot) => {
			println!(
				"Bound signing key slot {}:{} ({}) -> {}",
				slot.target_os, slot.profile, slot.kind, slot.keyring_ref
			);
		}
		Err(e) => {
			eprintln!("Config failed: {e}");
			process::exit(ExitCode::GenericError.code());
		}
	}
}

fn cmd_toolbelt(action: ToolbeltCommands) {
	let store = ToolbeltStore::open_default();
	match action {
		ToolbeltCommands::List => match store.list_installed() {
			Ok(list) if list.is_empty() => println!("No toolbelt engines installed under {}", store.root.display()),
			Ok(list) => {
				for m in list {
					let triples: Vec<&str> = m.components.iter().map(|c| c.target_triple.as_str()).collect();
					println!("{} ({}) -> [{}]", m.engine_version, m.channel, triples.join(", "));
				}
			}
			Err(e) => {
				eprintln!("List failed: {e}");
				process::exit(ExitCode::GenericError.code());
			}
		},
		ToolbeltCommands::Install {
			package,
			required,
			project,
			nightly,
			lock_timeout,
		} => {
			let (channel, commit) = match nightly {
				Some(Some(c)) => {
					if c.len() != 8 || !c.chars().all(|ch| ch.is_ascii_hexdigit()) {
						eprintln!("Error: --nightly=<8hex> requires exactly 8 hex characters");
						process::exit(ExitCode::GenericError.code());
					}
					("nightly", Some(c))
				}
				Some(None) => ("nightly", Some("latest".to_string())),
				None => ("stable", None),
			};

			let (version, triples) = if required {
				let manifest = px_spec::parse_file(&project).unwrap_or_else(|e| {
					eprintln!("Error: {e}");
					process::exit(ExitCode::GenericError.code());
				});
				(
					manifest.package.engine.clone(),
					ToolbeltStore::required_triples_for_manifest(&manifest),
				)
			} else {
				let v = package.unwrap_or_else(|| "2.4".to_string());
				(v, vec![default_host_triple()])
			};

			match store.provision_engine(
				&version,
				channel,
				commit.as_deref(),
				&triples,
				std::env::current_exe().ok().as_deref(),
				lock_timeout,
			) {
				Ok(m) => println!("Installed toolbelt {} ({})", m.engine_version, m.channel),
				Err(e) => {
					eprintln!("Toolbelt install failed: {e}");
					process::exit(ExitCode::LockTimeout.code());
				}
			}
		}
		ToolbeltCommands::InstallSdk {
			archive,
			engine,
			lock_timeout,
		} => match store.install_sdk_archive(&archive, &engine, lock_timeout) {
			Ok(info) => println!(
				"Installed packaged SDK {}@{} ({}) into CAS: {}",
				info.package_id, info.version, info.channel, info.cas_key
			),
			Err(e) => {
				eprintln!("SDK install failed: {e}");
				process::exit(ExitCode::IntegrityMismatch.code());
			}
		},
		ToolbeltCommands::Remove { version, lock_timeout } => match store.remove_version(&version, lock_timeout) {
			Ok((del, kept)) => println!("Removed toolbelt {version} (deleted {del} CAS modules, retained {kept} shared)"),
			Err(e) => {
				eprintln!("Remove failed: {e}");
				process::exit(ExitCode::GenericError.code());
			}
		},
		ToolbeltCommands::Prune { lock_timeout } => match store.prune(lock_timeout) {
			Ok(n) => println!("Pruned {n} unreferenced/stale CAS directory(s)"),
			Err(e) => {
				eprintln!("Prune failed: {e}");
				process::exit(ExitCode::GenericError.code());
			}
		},
		ToolbeltCommands::Export { version, output } => match store.export_pxbelt(&version, &output) {
			Ok(()) => println!("Exported .pxbelt bundle: {}", output.display()),
			Err(e) => {
				eprintln!("Export failed: {e}");
				process::exit(ExitCode::GenericError.code());
			}
		},
		ToolbeltCommands::Import { bundle, lock_timeout } => match store.import_pxbelt(&bundle, lock_timeout) {
			Ok(vers) => println!("Imported .pxbelt versions: [{}]", vers.join(", ")),
			Err(e) => {
				eprintln!("Import failed: {e}");
				process::exit(ExitCode::GenericError.code());
			}
		},
	}
}

fn cmd_clean(manifest_path: &Path) {
	if let Ok(manifest) = px_spec::parse_file(manifest_path) {
		let desktop = px_spec::expand_tokens("$desktop$", TargetOs::current(), None);
		let sandbox_dir = PathBuf::from(desktop).join(&manifest.package.name);
		if sandbox_dir.exists() {
			let _ = fs::remove_dir_all(&sandbox_dir);
			println!("Removed sandbox: {}", sandbox_dir.display());
		}
	}
	let dist = PathBuf::from("dist");
	if dist.exists() {
		let _ = fs::remove_dir_all(&dist);
		println!("Removed dist/");
	}
}

fn resolve_stub_path(explicit: Option<PathBuf>) -> PathBuf {
	if let Some(p) = explicit {
		return p;
	}
	let exe_suffix = if cfg!(target_os = "windows") { ".exe" } else { "" };
	if let Ok(cur) = std::env::current_exe() {
		if let Some(dir) = cur.parent() {
			let sibling = dir.join(format!("px-stub{exe_suffix}"));
			if sibling.exists() {
				return sibling;
			}
		}
	}
	PathBuf::from(format!("target/debug/px-stub{exe_suffix}"))
}

fn cmd_studio(project: Option<PathBuf>) {
	let exe_suffix = if cfg!(target_os = "windows") { ".exe" } else { "" };
	let studio_name = format!("packx-studio{exe_suffix}");
	let candidate = std::env::current_exe()
		.ok()
		.and_then(|cur| cur.parent().map(|d| d.join(&studio_name)))
		.filter(|p| p.is_file())
		.unwrap_or_else(|| PathBuf::from(&studio_name));

	let mut cmd = Command::new(&candidate);
	if let Some(p) = project {
		cmd.arg(p);
	}
	match cmd.status() {
		Ok(s) if s.success() => {}
		Ok(s) => process::exit(s.code().unwrap_or(1)),
		Err(e) => {
			eprintln!("Failed launching '{}': {e}", candidate.display());
			process::exit(ExitCode::GenericError.code());
		}
	}
}

fn cmd_analyze(dir: &Path, json: bool) {
	match px_analyzer::analyze_project(dir) {
		Ok(report) => {
			if json {
				println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
				return;
			}
			println!(
				"Project Analysis: {} ({})\n  Root      : {}\n  Stack     : {}\n  Frameworks: {}\n  Git       : {}\n  Caches    : {}\n  Binaries  : {}\n  Scripts   : {}\n  Installers: {}\n  UI Code   : {}\n  Source    : {}",
				report.project_name,
				report.version,
				report.root_dir.display(),
				report.tech_stack.label(),
				if report.detected_frameworks.is_empty() {
					"none".to_string()
				} else {
					report.detected_frameworks.join(", ")
				},
				if report.git.is_git_repo {
					format!(
						"{} ({})",
						report.git.branch.as_deref().unwrap_or("HEAD"),
						report.git.commit_short.as_deref().unwrap_or("-")
					)
				} else {
					"not a git repo".to_string()
				},
				report.cache_dirs.len(),
				report.binaries.len(),
				report.scripts.len(),
				report.existing_installers.len(),
				if report.has_ui_code { "yes" } else { "no" },
				report.recommended_source_dir,
			);
		}
		Err(e) => {
			eprintln!("Analyze failed: {e}");
			process::exit(ExitCode::GenericError.code());
		}
	}
}

