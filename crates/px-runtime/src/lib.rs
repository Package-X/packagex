//! `px-runtime` — Overlay footer reader (Authenticode-safe + `PKX_SEAL_V1`
//! password-sealed envelope support), same-volume transactional staging,
//! crash recovery + rollback journal, `wasmi` Hook SDK host, white-label
//! uninstaller, `--dry-run` probe, signed update-feed + `zstd` delta patcher,
//! and `packx test` Desktop sandbox.

use px_crypto::{unseal_blob_with_secret, unseal_blob_with_x25519, verify_ed25519_hex};
use px_script::{execute_wasm_hook, CompiledScript, HookSdkHost};
use px_spec::{AssemblyStep, ElevatePolicy, InstallScope, TargetOs};
use px_ui_compiler::CompiledUiBundle;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Cursor, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use zeroize::Zeroizing;

/// Canonical exit codes defined in `plan/specs/exit-codes-and-errors.md`.
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitCode {
	Ok = 0,
	GenericError = 1,
	RolledBack = 2,
	RollbackPartial = 3,
	ElevationRequired = 10,
	ResourceLocked = 11,
	InsufficientDisk = 12,
	OfflineBeltMissing = 13,
	SealedAuthFailed = 14,
	IntegrityMismatch = 15,
	LockTimeout = 16,
}

impl ExitCode {
	pub fn code(self) -> i32 {
		self as i32
	}
}

/// Magic bytes for the fixed 64-byte `PxFooter`.
pub const FOOTER_MAGIC: &[u8; 8] = b"PKX_FOOT";
/// Fixed size of `PxFooter` in bytes.
pub const FOOTER_SIZE: usize = 64;
/// Current binary footer format version.
pub const FOOTER_VERSION: u32 = 1;
/// Footer flag indicating the overlay is a single opaque `PKX_SEAL_V1` encrypted blob.
pub const FLAG_SEALED: u32 = 0x0000_0001;

/// Fixed 64-byte footer appended at the end of the overlay (before any
/// Authenticode PKCS#7 Certificate Table on signed Windows PE binaries).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PxFooter {
	pub format_version: u32,
	pub flags: u32,
	pub payload_offset: u64,
	pub payload_len: u64,
	pub manifest_offset: u64,
	pub manifest_len: u64,
	pub manifest_sha256_prefix: [u8; 16],
}

impl PxFooter {
	pub fn is_sealed(&self) -> bool {
		(self.flags & FLAG_SEALED) != 0
	}

	/// Serializes `PxFooter` into an exact 64-byte little-endian buffer.
	pub fn to_bytes(&self) -> [u8; FOOTER_SIZE] {
		let mut buf = [0u8; FOOTER_SIZE];
		buf[0..8].copy_from_slice(FOOTER_MAGIC);
		buf[8..12].copy_from_slice(&self.format_version.to_le_bytes());
		buf[12..16].copy_from_slice(&self.flags.to_le_bytes());
		buf[16..24].copy_from_slice(&self.payload_offset.to_le_bytes());
		buf[24..32].copy_from_slice(&self.payload_len.to_le_bytes());
		buf[32..40].copy_from_slice(&self.manifest_offset.to_le_bytes());
		buf[40..48].copy_from_slice(&self.manifest_len.to_le_bytes());
		buf[48..64].copy_from_slice(&self.manifest_sha256_prefix);
		buf
	}

	/// Parses a 64-byte buffer into `PxFooter`, validating magic and version.
	pub fn from_bytes(buf: &[u8; FOOTER_SIZE]) -> Result<Self, String> {
		if &buf[0..8] != FOOTER_MAGIC {
			return Err("Invalid PxFooter magic bytes (not a PackageX overlay binary)".to_string());
		}
		let format_version = u32::from_le_bytes(buf[8..12].try_into().unwrap());
		if format_version != FOOTER_VERSION {
			return Err(format!("Unsupported PxFooter version: {format_version}"));
		}
		let flags = u32::from_le_bytes(buf[12..16].try_into().unwrap());
		let payload_offset = u64::from_le_bytes(buf[16..24].try_into().unwrap());
		let payload_len = u64::from_le_bytes(buf[24..32].try_into().unwrap());
		let manifest_offset = u64::from_le_bytes(buf[32..40].try_into().unwrap());
		let manifest_len = u64::from_le_bytes(buf[40..48].try_into().unwrap());
		let mut manifest_sha256_prefix = [0u8; 16];
		manifest_sha256_prefix.copy_from_slice(&buf[48..64]);

		Ok(Self {
			format_version,
			flags,
			payload_offset,
			payload_len,
			manifest_offset,
			manifest_len,
			manifest_sha256_prefix,
		})
	}
}

/// Per-file integrity record embedded inside `ExecutionManifest`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileEntry {
	pub path: String,
	pub size: u64,
	pub sha256: String,
	pub mode: u32,
}

/// Compiled execution manifest embedded in the installer overlay.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecutionManifest {
	pub package_name: String,
	pub version: String,
	pub engine: String,
	pub publisher: String,
	pub app_id: String,
	pub template: String,
	pub scope: InstallScope,
	pub elevate: ElevatePolicy,
	pub target_os: TargetOs,
	pub reproducible: bool,
	pub install_dir_template: String,
	pub allow_user_dir_override: bool,
	pub add_to_path: Vec<String>,
	pub app_exe: Option<String>,
	pub bin_exports: Vec<String>,
	pub compressed_size_bytes: u64,
	pub estimated_size_bytes: u64,
	pub steps: Vec<AssemblyStep>,
	pub files: Vec<FileEntry>,
	#[serde(default)]
	pub compiled_scripts: Vec<CompiledScript>,
	#[serde(default)]
	pub ui_bundle: Option<CompiledUiBundle>,
	#[serde(default)]
	pub recovery_contact: String,
}

/// Inner plaintext bundle encrypted inside `PKX_SEAL_V1` when `[security].encryption = "password"`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SealedInnerBundle {
	pub manifest: ExecutionManifest,
	pub compressed_payload: Vec<u8>,
}

/// Result of reading an overlay binary (either unsealed or locked `PKX_SEAL_V1`).
#[derive(Debug, Clone)]
pub enum OverlayReadResult {
	Unsealed(LoadedOverlay),
	Sealed {
		footer: PxFooter,
		envelope_bytes: Vec<u8>,
	},
}

/// Decrypted / unsealed overlay ready for inspection or installation.
#[derive(Debug, Clone)]
pub struct LoadedOverlay {
	pub footer: PxFooter,
	pub manifest: ExecutionManifest,
	/// Populated when decrypted in RAM from a `PKX_SEAL_V1` envelope.
	pub decrypted_payload: Option<Vec<u8>>,
}

/// Reads `PxFooter` and either decodes an unsealed `ExecutionManifest` or returns
/// the opaque `PKX_SEAL_V1` envelope without leaking metadata or prompting.
pub fn read_overlay_raw(exe_path: &Path) -> Result<OverlayReadResult, String> {
	let mut file = File::open(exe_path)
		.map_err(|e| format!("Failed to open '{}': {e}", exe_path.display()))?;
	let file_len = file
		.metadata()
		.map_err(|e| format!("Failed to stat '{}': {e}", exe_path.display()))?
		.len();

	if file_len < FOOTER_SIZE as u64 {
		return Err("Binary is smaller than 64-byte PxFooter".to_string());
	}

	let header_probe_len = file_len.min(65536) as usize;
	let mut header_buf = vec![0u8; header_probe_len];
	file.read_exact(&mut header_buf)
		.map_err(|e| format!("Failed to read binary header: {e}"))?;

	let footer_end_offset = detect_footer_end_offset(&header_buf, file_len);
	if footer_end_offset < FOOTER_SIZE as u64 {
		return Err("Invalid footer offset".to_string());
	}

	file.seek(SeekFrom::Start(footer_end_offset - FOOTER_SIZE as u64))
		.map_err(|e| format!("Seek to PxFooter failed: {e}"))?;
	let mut footer_buf = [0u8; FOOTER_SIZE];
	file.read_exact(&mut footer_buf)
		.map_err(|e| format!("Failed to read PxFooter: {e}"))?;
	let footer = PxFooter::from_bytes(&footer_buf)?;

	if footer.is_sealed() {
		file.seek(SeekFrom::Start(footer.payload_offset))
			.map_err(|e| format!("Seek to sealed envelope failed: {e}"))?;
		let mut envelope_bytes = vec![0u8; footer.payload_len as usize];
		file.read_exact(&mut envelope_bytes)
			.map_err(|e| format!("Failed reading sealed envelope: {e}"))?;
		let digest = Sha256::digest(&envelope_bytes);
		if digest[0..16] != footer.manifest_sha256_prefix {
			return Err("Sealed envelope integrity mismatch".to_string());
		}
		return Ok(OverlayReadResult::Sealed {
			footer,
			envelope_bytes,
		});
	}

	file.seek(SeekFrom::Start(footer.manifest_offset))
		.map_err(|e| format!("Seek to ExecutionManifest failed: {e}"))?;
	let mut manifest_bytes = vec![0u8; footer.manifest_len as usize];
	file.read_exact(&mut manifest_bytes)
		.map_err(|e| format!("Failed to read ExecutionManifest: {e}"))?;

	let digest = Sha256::digest(&manifest_bytes);
	if digest[0..16] != footer.manifest_sha256_prefix {
		return Err("ExecutionManifest SHA-256 integrity check failed".to_string());
	}

	let manifest: ExecutionManifest = serde_json::from_slice(&manifest_bytes)
		.map_err(|e| format!("Failed to decode ExecutionManifest JSON: {e}"))?;

	Ok(OverlayReadResult::Unsealed(LoadedOverlay {
		footer,
		manifest,
		decrypted_payload: None,
	}))
}

/// Convenience helper for unsealed overlays.
pub fn read_overlay(exe_path: &Path) -> Result<LoadedOverlay, String> {
	match read_overlay_raw(exe_path)? {
		OverlayReadResult::Unsealed(o) => Ok(o),
		OverlayReadResult::Sealed { .. } => {
			Err("Installer is password-sealed; unlock required before reading manifest".to_string())
		}
	}
}

/// Unlocks a sealed overlay using either a primary password or recovery key (`use_recovery_slot`).
pub fn unlock_sealed_overlay(
	footer: PxFooter,
	envelope_bytes: &[u8],
	secret: &str,
	use_recovery_slot: bool,
) -> Result<LoadedOverlay, String> {
	let pt: Zeroizing<Vec<u8>> = unseal_blob_with_secret(envelope_bytes, secret, use_recovery_slot)?;
	let inner: SealedInnerBundle = serde_json::from_slice(&pt)
		.map_err(|e| format!("Corrupt decrypted inner bundle: {e}"))?;
	Ok(LoadedOverlay {
		footer,
		manifest: inner.manifest,
		decrypted_payload: Some(inner.compressed_payload),
	})
}

/// Unlocks a sealed overlay using a company X25519 private key.
pub fn unlock_sealed_overlay_x25519(
	footer: PxFooter,
	envelope_bytes: &[u8],
	company_privkey: &[u8; 32],
) -> Result<LoadedOverlay, String> {
	let pt: Zeroizing<Vec<u8>> = unseal_blob_with_x25519(envelope_bytes, company_privkey)?;
	let inner: SealedInnerBundle = serde_json::from_slice(&pt)
		.map_err(|e| format!("Corrupt decrypted inner bundle: {e}"))?;
	Ok(LoadedOverlay {
		footer,
		manifest: inner.manifest,
		decrypted_payload: Some(inner.compressed_payload),
	})
}

fn detect_footer_end_offset(header_buf: &[u8], file_len: u64) -> u64 {
	if header_buf.len() >= 2 && &header_buf[0..2] == b"MZ" {
		if let Ok(pe) = goblin::pe::PE::parse(header_buf) {
			if let Some(opt) = pe.header.optional_header {
				if let Some(cert_dir) = opt.data_directories.get_certificate_table() {
					if cert_dir.virtual_address > 0 && (cert_dir.virtual_address as u64) <= file_len {
						return cert_dir.virtual_address as u64;
					}
				}
			}
		}
	}
	file_len
}

/// Structured NDJSON logger for `--log-json=<path>`.
pub struct JsonLogger {
	app_id: String,
	file: Option<File>,
}

impl JsonLogger {
	pub fn new(app_id: &str, path: Option<&Path>) -> Result<Self, String> {
		let file = match path {
			Some(p) => {
				if let Some(parent) = p.parent() {
					if !parent.as_os_str().is_empty() {
						fs::create_dir_all(parent).map_err(|e| e.to_string())?;
					}
				}
				Some(
					OpenOptions::new()
						.create(true)
						.append(true)
						.open(p)
						.map_err(|e| format!("Failed to open log file '{}': {e}", p.display()))?,
				)
			}
			None => None,
		};
		Ok(Self {
			app_id: app_id.to_string(),
			file,
		})
	}

	pub fn log(&mut self, level: &str, phase: &str, step_id: Option<&str>, event: &str, progress: Option<u32>, message: &str) {
		if let Some(ref mut f) = self.file {
			let obj = serde_json::json!({
				"ts": "2026-12-21T00:00:00Z",
				"level": level,
				"app_id": self.app_id,
				"phase": phase,
				"step_id": step_id,
				"event": event,
				"progress": progress,
				"message": message,
			});
			let _ = writeln!(f, "{obj}");
		}
	}
}

/// Options controlling runtime installation execution.
#[derive(Debug, Clone)]
pub struct InstallOptions {
	pub sandbox_desktop: bool,
	pub silent: bool,
	pub dir_override: Option<PathBuf>,
	pub log_json: Option<PathBuf>,
}

/// Virtualized OS mutation record written to `simulated-mutations.json` in `packx test` mode.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SimulatedMutations {
	pub sandbox_root: String,
	pub install_dir: String,
	pub uninstaller_path: String,
	pub path_additions: Vec<String>,
	pub env_sets: BTreeMap<String, String>,
	pub services: Vec<String>,
	pub registry_or_plist: Vec<String>,
	pub script_logs: Vec<String>,
}

/// Journal entry for reverse-order rollback on failure.
#[derive(Debug, Clone)]
enum RollbackAction {
	RemoveDir(PathBuf),
	RemoveFile(PathBuf),
	RestoreBackup { backup_dir: PathBuf, target_dir: PathBuf },
	RemovePathSentinel { profile_path: PathBuf, app_id: String },
}

/// Executes a `--dry-run` target-machine probe without writing any bytes.
pub fn run_dry_run(overlay: &LoadedOverlay, dir_override: Option<&Path>) -> (ExitCode, Vec<String>) {
	let m = &overlay.manifest;
	let mut lines = Vec::new();
	let instdir = resolve_instdir(m, dir_override, false);

	lines.push(format!("Dry-run target machine probe for {} v{}", m.package_name, m.version));
	lines.push(format!("Resolved install_dir: {}", instdir.display()));
	lines.push(format!(
		"Estimated uncompressed size: {} bytes (staging headroom required)",
		m.estimated_size_bytes
	));

	if m.elevate.is_forbidden() && m.scope == InstallScope::Machine {
		lines.push("FAIL: scope = machine requires elevation, but elevate = false".to_string());
		return (ExitCode::ElevationRequired, lines);
	}

	for step in &m.steps {
		if step.step_type == "dependency" {
			if let Some(ref cmd_str) = step.check_cmd {
				let ok = check_dependency_version(cmd_str, step.min_version.as_deref());
				let status = if ok { "SATISFIED" } else { "MISSING" };
				lines.push(format!("Dependency '{}' ({}): {}", step.id, cmd_str, status));
				if !ok && step.on_missing.is_some() {
					lines.push(
						"  -> on_missing [External / Non-Rollbackable]: would run remote bootstrapper"
							.to_string(),
					);
				}
			}
		}
	}

	lines.push("Dry-run completed with zero disk writes.".to_string());
	(ExitCode::Ok, lines)
}

/// Runs `check_cmd` and optionally verifies extracted SemVer >= `min_version`.
pub fn check_dependency_version(cmd_str: &str, min_version: Option<&str>) -> bool {
	let parts: Vec<&str> = cmd_str.split_whitespace().collect();
	if parts.is_empty() {
		return false;
	}
	let Ok(out) = Command::new(parts[0]).args(&parts[1..]).output() else {
		return false;
	};
	if !out.status.success() {
		return false;
	}
	let Some(min_v_str) = min_version else {
		return true;
	};
	let Ok(min_v) = semver::Version::parse(min_v_str.trim_start_matches('v')) else {
		return true;
	};
	let combined = format!(
		"{} {}",
		String::from_utf8_lossy(&out.stdout),
		String::from_utf8_lossy(&out.stderr)
	);
	for tok in combined.split_whitespace() {
		let cleaned = tok.trim_start_matches('v').trim_matches(|c: char| !c.is_ascii_digit() && c != '.');
		if let Ok(found) = semver::Version::parse(cleaned) {
			return found >= min_v;
		}
	}
	false
}

/// Resolves the physical installation directory for the package.
pub fn resolve_instdir(m: &ExecutionManifest, dir_override: Option<&Path>, sandbox_desktop: bool) -> PathBuf {
	if sandbox_desktop {
		let desktop = px_spec::expand_tokens("$desktop$", TargetOs::current(), None);
		return PathBuf::from(desktop).join(&m.package_name).join("install");
	}
	if let Some(ov) = dir_override {
		if m.allow_user_dir_override {
			return ov.to_path_buf();
		}
	}
	PathBuf::from(px_spec::expand_tokens(&m.install_dir_template, TargetOs::current(), None))
}

/// Resolves the white-label uninstaller path outside `$instdir$`.
pub fn resolve_uninstaller_path(m: &ExecutionManifest, sandbox_desktop: bool) -> PathBuf {
	let app_id = if m.app_id.is_empty() {
		m.package_name.to_lowercase().replace(' ', "-")
	} else {
		m.app_id.clone()
	};
	let exe_suffix = if cfg!(target_os = "windows") { ".exe" } else { "" };

	if sandbox_desktop {
		let desktop = px_spec::expand_tokens("$desktop$", TargetOs::current(), None);
		return PathBuf::from(desktop)
			.join(&m.package_name)
			.join("uninstaller")
			.join(format!("{app_id}{exe_suffix}"));
	}

	if cfg!(target_os = "windows") {
		let base = match m.scope {
			InstallScope::Machine => std::env::var("ProgramData").unwrap_or_else(|_| "C:\\ProgramData".to_string()),
			_ => std::env::var("LOCALAPPDATA").unwrap_or_else(|_| "C:\\Users\\Default\\AppData\\Local".to_string()),
		};
		PathBuf::from(base)
			.join(&m.package_name)
			.join("uninstaller")
			.join(format!("{app_id}{exe_suffix}"))
	} else {
		let base = px_spec::expand_tokens("$localappdata$", TargetOs::current(), None);
		PathBuf::from(base)
			.join(&m.package_name)
			.join("uninstaller")
			.join(format!("{app_id}{exe_suffix}"))
	}
}

/// Hook SDK implementation wired directly into the transactional rollback journal and sandbox.
struct RuntimeHookHost<'a> {
	app_id: String,
	instdir_str: String,
	sandbox_desktop: bool,
	sim: &'a mut SimulatedMutations,
	rollback_stack: &'a mut Vec<RollbackAction>,
	logger: &'a mut JsonLogger,
}

impl<'a> RuntimeHookHost<'a> {
	fn expand(&self, raw: &str) -> String {
		px_spec::expand_tokens(raw, TargetOs::current(), Some(&self.instdir_str))
	}
}

impl<'a> HookSdkHost for RuntimeHookHost<'a> {
	fn os_name(&self) -> &'static str {
		TargetOs::current().as_str()
	}

	fn os_arch(&self) -> &'static str {
		if cfg!(target_arch = "aarch64") { "arm64" } else { "x86_64" }
	}

	fn log_info(&mut self, msg: &str) {
		self.logger.log("info", "post", Some("script"), "script_log", None, msg);
		if self.sandbox_desktop {
			self.sim.script_logs.push(msg.to_string());
		}
	}

	fn log_warn(&mut self, msg: &str) {
		self.logger.log("warn", "post", Some("script"), "script_warn", None, msg);
		if self.sandbox_desktop {
			self.sim.script_logs.push(format!("WARN: {msg}"));
		}
	}

	fn ui_set_progress(&mut self, pct: i32, label: &str) {
		self.logger.log("info", "post", Some("script"), "progress", Some(pct.clamp(0, 100) as u32), label);
	}

	fn fs_ensure_dir(&mut self, path: &str) -> Result<(), String> {
		let expanded = self.expand(path);
		// In sandbox mode, redirect `$appdata$` writes inside sandbox_root to keep host spotless.
		let target = if self.sandbox_desktop && !expanded.starts_with(&self.instdir_str) {
			PathBuf::from(&self.sim.sandbox_root)
				.join("sandbox-appdata")
				.join(PathBuf::from(&expanded).file_name().unwrap_or_default())
		} else {
			PathBuf::from(&expanded)
		};
		if !target.exists() {
			fs::create_dir_all(&target).map_err(|e| e.to_string())?;
			self.rollback_stack.push(RollbackAction::RemoveDir(target));
		}
		Ok(())
	}

	fn fs_copy(&mut self, src: &str, dst: &str) -> Result<(), String> {
		let src_p = PathBuf::from(self.expand(src));
		let dst_p = PathBuf::from(self.expand(dst));
		if let Some(p) = dst_p.parent() {
			fs::create_dir_all(p).map_err(|e| e.to_string())?;
		}
		fs::copy(&src_p, &dst_p).map_err(|e| e.to_string())?;
		self.rollback_stack.push(RollbackAction::RemoveFile(dst_p));
		Ok(())
	}

	fn env_add_path(&mut self, dir: &str) -> Result<(), String> {
		let expanded = self.expand(dir);
		if self.sandbox_desktop {
			if !self.sim.path_additions.contains(&expanded) {
				self.sim.path_additions.push(expanded);
			}
			return Ok(());
		}
		if cfg!(unix) {
			if let Ok(home) = std::env::var("HOME") {
				let bashrc = PathBuf::from(home).join(".bashrc");
				append_sentinel_block(&bashrc, &self.app_id, &[expanded]).map_err(|e| e.to_string())?;
				self.rollback_stack.push(RollbackAction::RemovePathSentinel {
					profile_path: bashrc,
					app_id: self.app_id.clone(),
				});
			}
		}
		Ok(())
	}

	fn env_set(&mut self, key: &str, val: &str) -> Result<(), String> {
		let expanded = self.expand(val);
		if self.sandbox_desktop {
			self.sim.env_sets.insert(key.to_string(), expanded);
			return Ok(());
		}
		Ok(())
	}

	fn service_register(&mut self, name: &str, exe: &str, args: &str) -> Result<(), String> {
		if self.sandbox_desktop {
			self.sim.services.push(format!("{name}: {exe} {args}"));
		}
		Ok(())
	}
}

/// Checks for incomplete crash-recovery journals on `parent_dir` and cleans stale staging/backups.
pub fn recover_incomplete_journals(parent_dir: &Path, app_id: &str) -> usize {
	let prefix = format!(".journal-{app_id}-");
	let mut recovered = 0usize;
	if let Ok(entries) = fs::read_dir(parent_dir) {
		for entry in entries.flatten() {
			let name = entry.file_name().to_string_lossy().to_string();
			if name.starts_with(&prefix) && name.ends_with(".log") {
				let content = fs::read_to_string(entry.path()).unwrap_or_default();
				if content.contains("state=COMMITTING") {
					// Clean up any leftover staging directory referenced by an interrupted commit.
					for line in content.lines() {
						if let Some(stage_str) = line.strip_prefix("stage=") {
							let p = Path::new(stage_str);
							if p.exists() {
								let _ = fs::remove_dir_all(p);
							}
						}
					}
					recovered += 1;
				}
				let _ = fs::remove_file(entry.path());
			}
		}
	}
	recovered
}

/// Executes a full transactional installation from `installer_exe_path`.
pub fn execute_install(
	installer_exe_path: &Path,
	overlay: &LoadedOverlay,
	opts: &InstallOptions,
) -> (ExitCode, String) {
	let m = &overlay.manifest;
	let mut logger = match JsonLogger::new(&m.app_id, opts.log_json.as_deref()) {
		Ok(l) => l,
		Err(e) => return (ExitCode::GenericError, e),
	};

	let instdir = resolve_instdir(m, opts.dir_override.as_deref(), opts.sandbox_desktop);
	let uninstaller_path = resolve_uninstaller_path(m, opts.sandbox_desktop);
	let app_id = if m.app_id.is_empty() {
		m.package_name.to_lowercase().replace(' ', "-")
	} else {
		m.app_id.clone()
	};

	logger.log("info", "pre", None, "install_start", Some(0), &format!("Installing {} v{}", m.package_name, m.version));

	let Some(parent_dir) = instdir.parent() else {
		return (ExitCode::GenericError, format!("Invalid install_dir: {}", instdir.display()));
	};
	if let Err(e) = fs::create_dir_all(parent_dir) {
		return (ExitCode::GenericError, format!("Failed to create parent dir '{}': {e}", parent_dir.display()));
	}

	let recovered = recover_incomplete_journals(parent_dir, &app_id);
	if recovered > 0 {
		logger.log("warn", "pre", None, "crash_recovery", None, &format!("Cleaned {recovered} incomplete journal(s)"));
	}

	let pid = std::process::id();
	let stage_dir = parent_dir.join(format!(".stage-{app_id}-{pid}"));
	let backup_dir = parent_dir.join(format!(".backup-{app_id}-{pid}"));
	let journal_path = parent_dir.join(format!(".journal-{app_id}-{pid}.log"));

	let mut rollback_stack: Vec<RollbackAction> = Vec::new();

	let do_rollback = |stack: Vec<RollbackAction>, stage: &Path, journal: &Path, reason: String| -> (ExitCode, String) {
		let mut partial = false;
		for action in stack.into_iter().rev() {
			let res = match action {
				RollbackAction::RemoveDir(p) => {
					if p.exists() { fs::remove_dir_all(&p) } else { Ok(()) }
				}
				RollbackAction::RemoveFile(p) => {
					if p.exists() { fs::remove_file(&p) } else { Ok(()) }
				}
				RollbackAction::RestoreBackup { backup_dir, target_dir } => {
					if target_dir.exists() {
						let _ = fs::remove_dir_all(&target_dir);
					}
					if backup_dir.exists() {
						fs::rename(&backup_dir, &target_dir)
					} else {
						Ok(())
					}
				}
				RollbackAction::RemovePathSentinel { profile_path, app_id } => {
					remove_sentinel_block(&profile_path, &app_id)
				}
			};
			if res.is_err() {
				partial = true;
			}
		}
		let _ = fs::remove_dir_all(stage);
		let _ = fs::remove_file(journal);
		if partial {
			(ExitCode::RollbackPartial, format!("{reason} (rollback partially failed)"))
		} else {
			(ExitCode::RolledBack, format!("{reason} (rolled back cleanly)"))
		}
	};

	if let Err(e) = fs::create_dir_all(&stage_dir) {
		return (ExitCode::GenericError, format!("Failed to create staging dir: {e}"));
	}
	rollback_stack.push(RollbackAction::RemoveDir(stage_dir.clone()));

	if let Err(e) = extract_payload_to_stage(installer_exe_path, overlay, &stage_dir) {
		return do_rollback(rollback_stack, &stage_dir, &journal_path, e);
	}
	logger.log("info", "install", Some("extract"), "stage_extracted", Some(50), "Extracted payload to same-volume staging");

	if let Err(e) = verify_staged_files(&stage_dir, &m.files) {
		return do_rollback(rollback_stack, &stage_dir, &journal_path, e);
	}
	logger.log("info", "install", Some("verify"), "hashes_verified", Some(70), &format!("Verified {} files (SHA-256)", m.files.len()));

	if let Err(e) = write_journal(&journal_path, "COMMITTING", &instdir, &stage_dir) {
		return do_rollback(rollback_stack, &stage_dir, &journal_path, e);
	}

	if instdir.exists() {
		if let Err(e) = fs::rename(&instdir, &backup_dir) {
			return do_rollback(rollback_stack, &stage_dir, &journal_path, format!("Backup rename failed: {e}"));
		}
		rollback_stack.push(RollbackAction::RestoreBackup {
			backup_dir: backup_dir.clone(),
			target_dir: instdir.clone(),
		});
	}
	if let Err(e) = fs::rename(&stage_dir, &instdir) {
		return do_rollback(rollback_stack, &stage_dir, &journal_path, format!("Atomic commit swap failed: {e}"));
	}
	rollback_stack.push(RollbackAction::RemoveDir(instdir.clone()));

	if let Some(u_parent) = uninstaller_path.parent() {
		if let Err(e) = fs::create_dir_all(u_parent) {
			return do_rollback(rollback_stack, &stage_dir, &journal_path, format!("Uninstaller dir error: {e}"));
		}
		if let Err(e) = fs::copy(installer_exe_path, &uninstaller_path) {
			return do_rollback(rollback_stack, &stage_dir, &journal_path, format!("Uninstaller copy error: {e}"));
		}
		#[cfg(unix)]
		{
			use std::os::unix::fs::PermissionsExt;
			let _ = fs::set_permissions(&uninstaller_path, fs::Permissions::from_mode(0o755));
		}
		rollback_stack.push(RollbackAction::RemoveFile(uninstaller_path.clone()));

		let receipt_path = u_parent.join(format!("{app_id}.receipt.json"));
		let receipt_json = serde_json::json!({
			"app_id": app_id,
			"package_name": m.package_name,
			"version": m.version,
			"scope": m.scope,
			"install_dir": instdir,
			"files": m.files,
		});
		if let Err(e) = fs::write(&receipt_path, serde_json::to_vec_pretty(&receipt_json).unwrap_or_default()) {
			return do_rollback(rollback_stack, &stage_dir, &journal_path, format!("Receipt write error: {e}"));
		}
		rollback_stack.push(RollbackAction::RemoveFile(receipt_path));
	}

	let instdir_str = instdir.to_string_lossy().to_string();
	let resolved_paths: Vec<String> = m
		.add_to_path
		.iter()
		.map(|p| px_spec::expand_tokens(p, TargetOs::current(), Some(&instdir_str)))
		.collect();

	let mut sim = SimulatedMutations {
		sandbox_root: parent_dir.to_string_lossy().to_string(),
		install_dir: instdir_str.clone(),
		uninstaller_path: uninstaller_path.to_string_lossy().to_string(),
		path_additions: if opts.sandbox_desktop { resolved_paths.clone() } else { Vec::new() },
		..Default::default()
	};
	if opts.sandbox_desktop && m.template == "system-service" {
		sim.services.push(format!("service:{app_id}"));
	}

	// Execute embedded `.s.px` WASM hooks in `wasmi` against rollback-tracked `RuntimeHookHost`.
	for script in &m.compiled_scripts {
		let mut host = RuntimeHookHost {
			app_id: app_id.clone(),
			instdir_str: instdir_str.clone(),
			sandbox_desktop: opts.sandbox_desktop,
			sim: &mut sim,
			rollback_stack: &mut rollback_stack,
			logger: &mut logger,
		};
		if let Err(e) = execute_wasm_hook(&script.wasm_bytes, &mut host) {
			return do_rollback(rollback_stack, &stage_dir, &journal_path, format!("WASM hook '{}' failed: {e}", script.entry));
		}
	}

	if opts.sandbox_desktop {
		let sim_path = parent_dir.join("simulated-mutations.json");
		if let Err(e) = fs::write(&sim_path, serde_json::to_string_pretty(&sim).unwrap_or_default()) {
			return do_rollback(rollback_stack, &stage_dir, &journal_path, format!("Sandbox log error: {e}"));
		}
	} else if !resolved_paths.is_empty() && cfg!(unix) {
		if let Ok(home) = std::env::var("HOME") {
			let bashrc = PathBuf::from(home).join(".bashrc");
			if let Err(e) = append_sentinel_block(&bashrc, &app_id, &resolved_paths) {
				return do_rollback(rollback_stack, &stage_dir, &journal_path, format!("PATH update error: {e}"));
			}
			rollback_stack.push(RollbackAction::RemovePathSentinel {
				profile_path: bashrc,
				app_id: app_id.clone(),
			});
		}
	}

	if backup_dir.exists() {
		let _ = fs::remove_dir_all(&backup_dir);
	}
	let _ = write_journal(&journal_path, "COMMITTED", &instdir, &stage_dir);
	let _ = fs::remove_file(&journal_path);

	logger.log("info", "post", None, "install_complete", Some(100), &format!("Installed to {}", instdir.display()));
	(ExitCode::Ok, format!("Installed {} v{} to {}", m.package_name, m.version, instdir.display()))
}

fn extract_payload_to_stage(exe_path: &Path, overlay: &LoadedOverlay, stage_dir: &Path) -> Result<(), String> {
	if let Some(ref decrypted) = overlay.decrypted_payload {
		let decoder = zstd::stream::Decoder::new(Cursor::new(decrypted.as_slice()))
			.map_err(|e| format!("zstd decoder init failed: {e}"))?;
		let mut archive = tar::Archive::new(decoder);
		return unpack_tar_archive(&mut archive, stage_dir);
	}

	let mut file = File::open(exe_path).map_err(|e| format!("Open installer failed: {e}"))?;
	file.seek(SeekFrom::Start(overlay.footer.payload_offset))
		.map_err(|e| format!("Seek payload failed: {e}"))?;
	let limited = file.take(overlay.footer.payload_len);
	let decoder = zstd::stream::Decoder::new(limited)
		.map_err(|e| format!("zstd decoder init failed: {e}"))?;
	let mut archive = tar::Archive::new(decoder);
	unpack_tar_archive(&mut archive, stage_dir)
}

fn unpack_tar_archive<R: Read>(archive: &mut tar::Archive<R>, stage_dir: &Path) -> Result<(), String> {
	for entry_res in archive.entries().map_err(|e| format!("tar entries failed: {e}"))? {
		let mut entry = entry_res.map_err(|e| format!("tar entry read failed: {e}"))?;
		let rel_path = entry.path().map_err(|e| format!("tar path failed: {e}"))?.into_owned();

		if rel_path.is_absolute()
			|| rel_path.components().any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_)))
		{
			return Err(format!("Unsafe path in payload: '{}'", rel_path.display()));
		}
		if entry.header().entry_type().is_symlink() || entry.header().entry_type().is_hard_link() {
			return Err(format!("Unsafe link entry in payload: '{}'", rel_path.display()));
		}

		let dest = stage_dir.join(&rel_path);
		if entry.header().entry_type().is_dir() {
			fs::create_dir_all(&dest).map_err(|e| format!("mkdir failed: {e}"))?;
		} else {
			if let Some(p) = dest.parent() {
				fs::create_dir_all(p).map_err(|e| format!("mkdir parent failed: {e}"))?;
			}
			entry.unpack(&dest).map_err(|e| format!("unpack '{}' failed: {e}", dest.display()))?;
		}
	}
	Ok(())
}

/// Decompresses the raw uncompressed tar payload stream from an overlay installer
/// (used by uncompressed-stream `zstd` delta patching).
pub fn read_uncompressed_payload_stream(exe_path: &Path, overlay: &LoadedOverlay) -> Result<Vec<u8>, String> {
	let mut raw_tar = Vec::new();
	if let Some(ref dec) = overlay.decrypted_payload {
		let mut decoder = zstd::stream::Decoder::new(Cursor::new(dec.as_slice())).map_err(|e| e.to_string())?;
		decoder.read_to_end(&mut raw_tar).map_err(|e| e.to_string())?;
	} else {
		let mut f = File::open(exe_path).map_err(|e| e.to_string())?;
		f.seek(SeekFrom::Start(overlay.footer.payload_offset)).map_err(|e| e.to_string())?;
		let limited = f.take(overlay.footer.payload_len);
		let mut decoder = zstd::stream::Decoder::new(limited).map_err(|e| e.to_string())?;
		decoder.read_to_end(&mut raw_tar).map_err(|e| e.to_string())?;
	}
	Ok(raw_tar)
}

/// Computes a `zstd` dictionary/patch delta against `old_uncompressed` -> `new_uncompressed`.
pub fn compute_uncompressed_zstd_delta(old_uncompressed: &[u8], new_uncompressed: &[u8], level: i32) -> Result<Vec<u8>, String> {
	let mut encoder = zstd::stream::Encoder::with_dictionary(Vec::new(), level.clamp(1, 22), old_uncompressed)
		.map_err(|e| format!("zstd delta encoder failed: {e}"))?;
	encoder.write_all(new_uncompressed).map_err(|e| e.to_string())?;
	encoder.finish().map_err(|e| e.to_string())
}

/// Applies a `zstd` dictionary delta patch using `old_uncompressed` as the base dictionary.
pub fn apply_uncompressed_zstd_delta(old_uncompressed: &[u8], patch_bytes: &[u8]) -> Result<Vec<u8>, String> {
	let mut decoder = zstd::stream::Decoder::with_dictionary(Cursor::new(patch_bytes), old_uncompressed)
		.map_err(|e| format!("zstd delta decoder failed: {e}"))?;
	let mut out = Vec::new();
	decoder.read_to_end(&mut out).map_err(|e| e.to_string())?;
	Ok(out)
}

/// Signed `update-feed.json` descriptor emitted by `packx build` and verified by `update.exe`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateFeed {
	pub app_id: String,
	pub version: String,
	pub priority: String,
	pub url: String,
	pub sha256: String,
	#[serde(default)]
	pub delta_url: Option<String>,
	#[serde(default)]
	pub delta_sha256: Option<String>,
	pub key_id: String,
	pub expires_at: String,
	#[serde(default)]
	pub allow_downgrade: bool,
	pub signature_b64: String,
}

impl UpdateFeed {
	/// Canonical unsigned JSON payload used for Ed25519 signature verification.
	pub fn canonical_sign_bytes(&self) -> Vec<u8> {
		serde_json::json!({
			"app_id": self.app_id,
			"version": self.version,
			"priority": self.priority,
			"url": self.url,
			"sha256": self.sha256,
			"delta_url": self.delta_url,
			"delta_sha256": self.delta_sha256,
			"key_id": self.key_id,
			"expires_at": self.expires_at,
			"allow_downgrade": self.allow_downgrade,
		})
		.to_string()
		.into_bytes()
	}
}

/// Verifies production update feed authenticity (HTTPS, Ed25519 signature,
/// `expires_at` freshness, and monotonic SemVer anti-downgrade).
pub fn verify_update_feed(
	feed: &UpdateFeed,
	pubkey_hex: &str,
	installed_version: &str,
	current_utc_iso: &str,
) -> Result<bool, String> {
	if !feed.url.starts_with("https://") {
		return Err("Update feed download URL must use HTTPS in production".to_string());
	}
	verify_ed25519_hex(pubkey_hex, &feed.canonical_sign_bytes(), &feed.signature_b64)?;
	if feed.expires_at.as_str() < current_utc_iso {
		return Err(format!("Update feed expired at {}", feed.expires_at));
	}
	let current_v = semver::Version::parse(installed_version).map_err(|e| e.to_string())?;
	let next_v = semver::Version::parse(&feed.version).map_err(|e| e.to_string())?;
	if next_v < current_v && !feed.allow_downgrade {
		return Err(format!(
			"Anti-downgrade rejected version {} (installed {})",
			next_v, current_v
		));
	}
	Ok(next_v > current_v)
}

fn verify_staged_files(stage_dir: &Path, expected: &[FileEntry]) -> Result<(), String> {
	for entry in expected {
		let path = stage_dir.join(&entry.path);
		if !path.is_file() {
			return Err(format!("Missing staged file '{}'", entry.path));
		}
		let actual_hash = sha256_file(&path)?;
		if actual_hash != entry.sha256 {
			return Err(format!(
				"SHA-256 mismatch on '{}': expected {}, got {}",
				entry.path, entry.sha256, actual_hash
			));
		}
	}
	Ok(())
}

/// Computes lowercase hex SHA-256 of a file on disk.
pub fn sha256_file(path: &Path) -> Result<String, String> {
	let mut f = File::open(path).map_err(|e| format!("Failed to open '{}': {e}", path.display()))?;
	let mut hasher = Sha256::new();
	let mut buf = [0u8; 65536];
	loop {
		let n = f.read(&mut buf).map_err(|e| format!("Read error on '{}': {e}", path.display()))?;
		if n == 0 {
			break;
		}
		hasher.update(&buf[..n]);
	}
	Ok(hex::encode(hasher.finalize()))
}

fn write_journal(path: &Path, state: &str, instdir: &Path, stage_dir: &Path) -> Result<(), String> {
	let mut f = File::create(path).map_err(|e| format!("Journal write failed: {e}"))?;
	writeln!(f, "state={state}\ninstdir={}\nstage={}", instdir.display(), stage_dir.display())
		.map_err(|e| format!("Journal write failed: {e}"))?;
	f.sync_all().map_err(|e| format!("Journal sync_all failed: {e}"))?;
	Ok(())
}

fn append_sentinel_block(profile_path: &Path, app_id: &str, dirs: &[String]) -> io::Result<()> {
	let existing = fs::read_to_string(profile_path).unwrap_or_default();
	let start_marker = format!("# >>> {app_id} >>>");
	let end_marker = format!("# <<< {app_id} <<<");
	let cleaned = strip_sentinel_lines(&existing, &start_marker, &end_marker);

	let mut out = cleaned;
	if !out.is_empty() && !out.ends_with('\n') {
		out.push('\n');
	}
	out.push_str(&start_marker);
	out.push('\n');
	for dir in dirs {
		out.push_str(&format!("export PATH=\"{dir}:$PATH\"\n"));
	}
	out.push_str(&end_marker);
	out.push('\n');
	fs::write(profile_path, out)
}

fn remove_sentinel_block(profile_path: &Path, app_id: &str) -> io::Result<()> {
	if !profile_path.exists() {
		return Ok(());
	}
	let existing = fs::read_to_string(profile_path)?;
	let start_marker = format!("# >>> {app_id} >>>");
	let end_marker = format!("# <<< {app_id} <<<");
	let cleaned = strip_sentinel_lines(&existing, &start_marker, &end_marker);
	fs::write(profile_path, cleaned)
}

fn strip_sentinel_lines(content: &str, start_marker: &str, end_marker: &str) -> String {
	let mut out = String::new();
	let mut skipping = false;
	for line in content.lines() {
		if line.trim() == start_marker {
			skipping = true;
			continue;
		}
		if line.trim() == end_marker {
			skipping = false;
			continue;
		}
		if !skipping {
			out.push_str(line);
			out.push('\n');
		}
	}
	out
}

/// Executes hash-verified white-label uninstall for an installed package.
pub fn execute_uninstall(overlay: &LoadedOverlay, purge: bool, dir_override: Option<&Path>) -> (ExitCode, String) {
	let m = &overlay.manifest;
	let app_id = if m.app_id.is_empty() {
		m.package_name.to_lowercase().replace(' ', "-")
	} else {
		m.app_id.clone()
	};
	let instdir = resolve_instdir(m, dir_override, false);
	let mut preserved = 0usize;
	let mut removed = 0usize;

	for entry in &m.files {
		let file_path = instdir.join(&entry.path);
		if !file_path.exists() {
			continue;
		}
		let should_delete = if purge {
			true
		} else {
			sha256_file(&file_path).map(|h| h == entry.sha256).unwrap_or(false)
		};
		if should_delete {
			if fs::remove_file(&file_path).is_ok() {
				removed += 1;
			}
		} else {
			preserved += 1;
		}
	}

	if preserved == 0 && instdir.exists() {
		let _ = fs::remove_dir_all(&instdir);
	}

	if cfg!(unix) {
		if let Ok(home) = std::env::var("HOME") {
			let _ = remove_sentinel_block(&PathBuf::from(home).join(".bashrc"), &app_id);
		}
	}

	(
		ExitCode::Ok,
		format!(
			"Uninstalled {} (removed {} files, preserved {} user-modified files)",
			m.package_name, removed, preserved
		),
	)
}
