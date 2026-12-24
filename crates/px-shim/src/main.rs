//! `px-shim` (`packx-shim`) — Permanent thin CLI router on `$PATH` that reads
//! `[package].engine` from the active `.px` manifest, enforces `--offline` /
//! `--locked` diagnostics (exit code 13), and dispatches to `~/.packx/toolbelt/<version>/packx-core`.

use px_toolbelt::{default_host_triple, ToolbeltStore};
use std::path::PathBuf;
use std::process::{self, Command};

fn main() {
	let args: Vec<String> = std::env::args().skip(1).collect();
	let offline = args.iter().any(|a| a == "--offline" || a == "--locked");

	let manifest_path = args
		.iter()
		.find(|a| a.ends_with(".px"))
		.map(PathBuf::from)
		.unwrap_or_else(|| PathBuf::from("app.px"));

	let engine_version = if manifest_path.is_file() {
		px_spec::parse_file(&manifest_path)
			.map(|m| m.package.engine)
			.unwrap_or_else(|_| "2.4".to_string())
	} else {
		"2.4".to_string()
	};

	let store = ToolbeltStore::open_default();
	let exe_suffix = if cfg!(target_os = "windows") { ".exe" } else { "" };
	let core_bin = store
		.toolbelt_dir(&engine_version)
		.join(format!("packx-core{exe_suffix}"));

	let target_bin = if core_bin.is_file() {
		core_bin
	} else if offline {
		eprintln!("{}", store.format_offline_error(&engine_version, &default_host_triple()));
		process::exit(13);
	} else {
		// Fall back to sibling `packx` binary in the same directory during local dev.
		let sibling = std::env::current_exe()
			.ok()
			.and_then(|p| p.parent().map(|d| d.join(format!("packx{exe_suffix}"))));
		match sibling {
			Some(p) if p.is_file() => p,
			_ => {
				eprintln!("{}", store.format_offline_error(&engine_version, &default_host_triple()));
				process::exit(13);
			}
		}
	};

	match Command::new(&target_bin).args(&args).status() {
		Ok(status) => process::exit(status.code().unwrap_or(1)),
		Err(e) => {
			eprintln!("packx shim failed to execute '{}': {e}", target_bin.display());
			process::exit(1);
		}
	}
}
