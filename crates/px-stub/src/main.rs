//! `px-stub` — Size-optimized `std` Rust installer entrypoint embedded into
//! self-contained overlay executables. Supports `-packagex-detail` (sealed
//! base64 noise when encrypted), `--dry-run`, `--password-stdin`, `--recovery-key-stdin`,
//! `wasmi` `.s.px` hooks, `.pxs` TUI/CLI UI, and atomic rollback.

use px_runtime::{
	execute_install, execute_uninstall, read_overlay_raw, run_dry_run, unlock_sealed_overlay,
	ExitCode, InstallOptions, OverlayReadResult,
};
use px_ui_bridge::prompt_secret_tui_or_cli;
use std::io::Read;
use std::path::PathBuf;
use std::process;

fn main() {
	let args: Vec<String> = std::env::args().skip(1).collect();

	let exe_path = match std::env::current_exe() {
		Ok(p) => p,
		Err(e) => {
			eprintln!("Error: Failed to locate current executable: {e}");
			process::exit(ExitCode::GenericError.code());
		}
	};

	let read_res = match read_overlay_raw(&exe_path) {
		Ok(r) => r,
		Err(e) => {
			eprintln!("Error: {e}");
			process::exit(ExitCode::IntegrityMismatch.code());
		}
	};

	let has_flag = |flag: &str| args.iter().any(|a| a == flag);

	// 1. Zero-UAC / Zero-Disk-Write Inspection (`-packagex-detail`)
	//    Never prompts or leaks metadata when `PKX_SEAL_V1` sealed.
	if has_flag("-packagex-detail") {
		let json_mode = has_flag("--json");
		let include_files = has_flag("--files");
		print!(
			"{}",
			px_assembler::format_detail_raw(&read_res, json_mode, include_files)
		);
		process::exit(ExitCode::Ok.code());
	}

	// 2. Unlock sealed package if `PKX_SEAL_V1` flag is set.
	let overlay = match read_res {
		OverlayReadResult::Unsealed(o) => o,
		OverlayReadResult::Sealed {
			footer,
			envelope_bytes,
		} => {
			let (secret, use_recovery) = if has_flag("--password-stdin") {
				(read_secret_stdin(), false)
			} else if has_flag("--recovery-key-stdin") {
				(read_secret_stdin(), true)
			} else {
				match prompt_secret_tui_or_cli(None, "") {
					Ok(pair) => pair,
					Err(e) => {
						eprintln!("Error reading unlock secret: {e}");
						process::exit(ExitCode::SealedAuthFailed.code());
					}
				}
			};
			match unlock_sealed_overlay(footer, &envelope_bytes, &secret, use_recovery) {
				Ok(unlocked) => unlocked,
				Err(e) => {
					eprintln!("Error: {e}");
					process::exit(ExitCode::SealedAuthFailed.code());
				}
			}
		}
	};

	let dir_override = args
		.iter()
		.find_map(|a| a.strip_prefix("--dir="))
		.map(PathBuf::from);
	let log_json = args
		.iter()
		.find_map(|a| a.strip_prefix("--log-json="))
		.map(PathBuf::from);

	// 3. Target Machine Probe (`--dry-run`)
	if has_flag("--dry-run") {
		let (code, lines) = run_dry_run(&overlay, dir_override.as_deref());
		for line in lines {
			println!("{line}");
		}
		process::exit(code.code());
	}

	// 4. White-Label Uninstall (`--uninstall` / `--purge`)
	if has_flag("--uninstall") {
		let purge = has_flag("--purge");
		let (code, msg) = execute_uninstall(&overlay, purge, dir_override.as_deref());
		println!("{msg}");
		process::exit(code.code());
	}

	// 5. Transactional Installation (`--silent`, `/S`, or dev `--sandbox-desktop`)
	let opts = InstallOptions {
		sandbox_desktop: has_flag("--sandbox-desktop"),
		silent: has_flag("--silent") || has_flag("/S"),
		dir_override,
		log_json,
	};

	let (code, msg) = execute_install(&exe_path, &overlay, &opts);
	if code == ExitCode::Ok {
		println!("{msg}");
	} else {
		eprintln!("Error: {msg}");
	}
	process::exit(code.code());
}

fn read_secret_stdin() -> String {
	let mut buf = String::new();
	let _ = std::io::stdin().read_to_string(&mut buf);
	buf.trim_end_matches(&['\r', '\n'][..]).to_string()
}
