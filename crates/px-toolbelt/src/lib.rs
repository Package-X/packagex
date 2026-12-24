//! `px-toolbelt` — Versioned `packx toolbelt` manager, kernel-managed blocking
//! lockfile (`toolbelt.lock`), Component-Level CAS SDK pool (32-char SHA-256
//! folder prefixes + full 64-char verification), `--offline`/`.pxbelt`
//! portable bundles, and global signing key slot configuration.

use fs4::fs_std::FileExt;
use px_spec::{PxManifest, TargetOs};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Global `sdk_index.json` tracking CAS module reference counts and ownership.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SdkIndex {
	pub modules: BTreeMap<String, CasModuleRecord>,
}

/// Ownership mode for a CAS SDK directory (`shared` vs single `owner`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CasMode {
	Shared,
	Owner,
}

/// Metadata record for a single `<32-char-sha256>_<component>` directory.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CasModuleRecord {
	pub sha256: String,
	pub mode: CasMode,
	pub owners: Vec<String>,
}

/// Toolbelt engine release manifest (`~/.packx/toolbelt/<version>/manifest.json`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolbeltManifest {
	pub engine_version: String,
	pub channel: String,
	#[serde(default)]
	pub nightly_commit: Option<String>,
	pub components: Vec<ToolbeltComponent>,
}

/// Individual component inside a toolbelt release.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolbeltComponent {
	pub target_triple: String,
	pub name: String,
	pub sha256: String,
}

/// Non-secret signing key slot bindings (`~/.packx/config.json`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GlobalSignConfig {
	pub slots: BTreeMap<String, SignKeySlot>,
}

/// Descriptor for a globally bound signing identity (secrets stay in OS keyring / protected file).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignKeySlot {
	pub target_os: String,
	pub profile: String,
	pub kind: String,
	pub keyring_ref: String,
}

/// RAII guard for `~/.packx/toolbelt.lock` backed by OS-level file locking.
pub struct ToolbeltLockGuard {
	file: File,
}

impl Drop for ToolbeltLockGuard {
	fn drop(&mut self) {
		let _ = self.file.unlock();
	}
}

/// Manages `~/.packx` (or `$PACKX_HOME` when overridden).
#[derive(Debug, Clone)]
pub struct ToolbeltStore {
	pub root: PathBuf,
}

impl ToolbeltStore {
	/// Opens the default store at `$PACKX_HOME` or `$HOME/.packx`.
	pub fn open_default() -> Self {
		let root = if let Ok(custom) = std::env::var("PACKX_HOME") {
			PathBuf::from(custom)
		} else {
			let home = std::env::var("HOME")
				.or_else(|_| std::env::var("USERPROFILE"))
				.unwrap_or_else(|_| "/tmp".to_string());
			PathBuf::from(home).join(".packx")
		};
		Self { root }
	}

	/// Opens a store rooted at a specific directory (useful for tests/CI).
	pub fn at_path(root: PathBuf) -> Self {
		Self { root }
	}

	pub fn lock_path(&self) -> PathBuf {
		self.root.join("toolbelt.lock")
	}

	pub fn index_path(&self) -> PathBuf {
		self.root.join("sdk_index.json")
	}

	pub fn toolbelt_dir(&self, version: &str) -> PathBuf {
		self.root.join("toolbelt").join(version)
	}

	pub fn sdk_dir(&self) -> PathBuf {
		self.root.join("sdk")
	}

	/// Acquires an exclusive kernel-managed lock on `toolbelt.lock`, waiting up to
	/// `timeout_secs` and printing live wait diagnostics if contended.
	pub fn acquire_lock(&self, operation: &str, timeout_secs: u64) -> Result<ToolbeltLockGuard, String> {
		fs::create_dir_all(&self.root)
			.map_err(|e| format!("Failed to create toolbelt root '{}': {e}", self.root.display()))?;

		let lock_path = self.lock_path();
		let mut file = OpenOptions::new()
			.create(true)
			.read(true)
			.write(true)
			.truncate(false)
			.open(&lock_path)
			.map_err(|e| format!("Failed to open '{}': {e}", lock_path.display()))?;

		let start = Instant::now();
		let timeout = Duration::from_secs(timeout_secs);
		let mut printed_wait = false;

		loop {
			match file.try_lock_exclusive() {
				Ok(()) => {
					let pid = std::process::id();
					let _ = file.set_len(0);
					let _ = writeln!(file, "PID {pid} | {operation}");
					let _ = file.sync_all();
					return Ok(ToolbeltLockGuard { file });
				}
				Err(_) => {
					if !printed_wait {
						let holder = fs::read_to_string(&lock_path).unwrap_or_default();
						let holder_line = holder.trim();
						if !holder_line.is_empty() {
							eprintln!(
								"Waiting: Another toolbelt operation is in progress ({holder_line}). Waiting until it finishes..."
							);
						} else {
							eprintln!("Waiting: Another toolbelt operation is in progress. Waiting until it finishes...");
						}
						printed_wait = true;
					}
					if start.elapsed() >= timeout {
						return Err(format!(
							"LOCK_TIMEOUT: Exceeded --lock-timeout={timeout_secs}s waiting for {}",
							lock_path.display()
						));
					}
					std::thread::sleep(Duration::from_millis(100));
				}
			}
		}
	}

	/// Reads `sdk_index.json` (returns empty index if not yet initialized).
	pub fn read_index(&self) -> Result<SdkIndex, String> {
		let path = self.index_path();
		if !path.exists() {
			return Ok(SdkIndex::default());
		}
		let content = fs::read_to_string(&path)
			.map_err(|e| format!("Failed to read '{}': {e}", path.display()))?;
		serde_json::from_str(&content)
			.map_err(|e| format!("Corrupt sdk_index.json: {e}"))
	}

	/// Atomically updates `sdk_index.json` using `<tmp>.<pid>` + `sync_all` + `rename`.
	pub fn write_index_atomic(&self, index: &SdkIndex) -> Result<(), String> {
		fs::create_dir_all(&self.root).map_err(|e| e.to_string())?;
		let tmp_path = self.root.join(format!("sdk_index.json.tmp.{}", std::process::id()));
		let data = serde_json::to_vec_pretty(index)
			.map_err(|e| format!("Serialize sdk_index failed: {e}"))?;
		{
			let mut f = File::create(&tmp_path).map_err(|e| e.to_string())?;
			f.write_all(&data).map_err(|e| e.to_string())?;
			f.sync_all().map_err(|e| e.to_string())?;
		}
		fs::rename(&tmp_path, self.index_path())
			.map_err(|e| format!("Atomic rename sdk_index.json failed: {e}"))
	}

	/// Computes the canonical 32-char SHA-256 CAS directory key (`<target>/<32hex>_<component>`).
	pub fn cas_module_key(target_triple: &str, sha256_hex: &str, component: &str) -> String {
		let prefix: String = sha256_hex.chars().take(32).collect();
		format!("{target_triple}/{prefix}_{component}")
	}

	/// Registers or installs a CAS component atomically (extracting into `.tmp.<pid>` first,
	/// verifying the 64-char SHA-256 digest, and incrementing reference-counted owners).
	pub fn install_cas_component(
		&self,
		owner_version: &str,
		target_triple: &str,
		component: &str,
		payload_bytes: &[u8],
		expected_sha256: Option<&str>,
	) -> Result<String, String> {
		let actual_sha = hex::encode(Sha256::digest(payload_bytes));
		if let Some(exp) = expected_sha256 {
			if actual_sha != exp {
				return Err(format!(
					"INTEGRITY_MISMATCH: component '{component}' expected {exp}, got {actual_sha}"
				));
			}
		}

		let key = Self::cas_module_key(target_triple, &actual_sha, component);
		let final_dir = self.sdk_dir().join(&key);

		let mut index = self.read_index()?;
		if final_dir.exists() {
			// Delta install hit: module already exists on disk; append owner and mark shared.
			if let Some(rec) = index.modules.get_mut(&key) {
				if !rec.owners.contains(&owner_version.to_string()) {
					rec.owners.push(owner_version.to_string());
				}
				rec.mode = if rec.owners.len() > 1 { CasMode::Shared } else { CasMode::Owner };
			} else {
				index.modules.insert(
					key.clone(),
					CasModuleRecord {
						sha256: actual_sha.clone(),
						mode: CasMode::Owner,
						owners: vec![owner_version.to_string()],
					},
				);
			}
			self.write_index_atomic(&index)?;
			return Ok(key);
		}

		let parent = final_dir.parent().ok_or("Invalid CAS path")?;
		fs::create_dir_all(parent).map_err(|e| e.to_string())?;
		let tmp_dir = parent.join(format!(
			"{}.tmp.{}",
			final_dir.file_name().unwrap_or_default().to_string_lossy(),
			std::process::id()
		));
		if tmp_dir.exists() {
			let _ = fs::remove_dir_all(&tmp_dir);
		}
		fs::create_dir_all(&tmp_dir).map_err(|e| e.to_string())?;
		fs::write(tmp_dir.join(format!("{component}.bin")), payload_bytes)
			.map_err(|e| format!("Failed writing CAS module: {e}"))?;

		fs::rename(&tmp_dir, &final_dir)
			.map_err(|e| format!("Failed atomic rename into CAS: {e}"))?;

		index.modules.insert(
			key.clone(),
			CasModuleRecord {
				sha256: actual_sha,
				mode: CasMode::Owner,
				owners: vec![owner_version.to_string()],
			},
		);
		self.write_index_atomic(&index)?;
		Ok(key)
	}

	/// Provisions a local toolbelt engine version + host/target sub-belt descriptor
	/// using the blocking lockfile and CAS pool.
	pub fn provision_engine(
		&self,
		version: &str,
		channel: &str,
		nightly_commit: Option<&str>,
		target_triples: &[String],
		core_binary_source: Option<&Path>,
		timeout_secs: u64,
	) -> Result<ToolbeltManifest, String> {
		let _guard = self.acquire_lock(&format!("toolbelt install {version}"), timeout_secs)?;

		let tb_dir = self.toolbelt_dir(version);
		let sub_belts_dir = tb_dir.join("sub-belts");
		fs::create_dir_all(&sub_belts_dir).map_err(|e| e.to_string())?;

		let mut components = Vec::new();
		for triple in target_triples {
			let descriptor = format!(
				"{{\"engine\":\"{version}\",\"target\":\"{triple}\",\"channel\":\"{channel}\"}}"
			);
			let sha = hex::encode(Sha256::digest(descriptor.as_bytes()));
			self.install_cas_component(version, triple, "core", descriptor.as_bytes(), Some(&sha))?;

			let sub_belt_file = sub_belts_dir.join(format!("Belt_{triple}.json"));
			fs::write(&sub_belt_file, descriptor.as_bytes()).map_err(|e| e.to_string())?;
			components.push(ToolbeltComponent {
				target_triple: triple.clone(),
				name: "core".to_string(),
				sha256: sha,
			});
		}

		// Optionally copy a `packx-core` binary into the versioned toolbelt directory.
		if let Some(src_bin) = core_binary_source {
			if src_bin.is_file() {
				let exe_suffix = if cfg!(target_os = "windows") { ".exe" } else { "" };
				let dst_bin = tb_dir.join(format!("packx-core{exe_suffix}"));
				fs::copy(src_bin, &dst_bin).map_err(|e| e.to_string())?;
				#[cfg(unix)]
				{
					use std::os::unix::fs::PermissionsExt;
					let _ = fs::set_permissions(&dst_bin, fs::Permissions::from_mode(0o755));
				}
			}
		}

		let manifest = ToolbeltManifest {
			engine_version: version.to_string(),
			channel: channel.to_string(),
			nightly_commit: nightly_commit.map(|s| s.to_string()),
			components,
		};
		let manifest_json = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
		fs::write(tb_dir.join("manifest.json"), manifest_json).map_err(|e| e.to_string())?;
		Ok(manifest)
	}

	/// Resolves the required target triples from a `.px` manifest (`--required`).
	pub fn required_triples_for_manifest(manifest: &PxManifest) -> Vec<String> {
		let mut triples = Vec::new();
		if manifest.package.targets.is_empty() {
			triples.push(default_host_triple());
			return triples;
		}
		for t in &manifest.package.targets {
			let triple = match t.as_str() {
				"exe" | "msi" | "msix" | "winget" => "x86_64-windows",
				"dmg" | "pkg" | "homebrew" => "arm64-macos",
				"deb" | "rpm" | "appimage" | "flatpak" => "x86_64-linux",
				_ => continue,
			};
			if !triples.contains(&triple.to_string()) {
				triples.push(triple.to_string());
			}
		}
		if triples.is_empty() {
			triples.push(default_host_triple());
		}
		triples
	}

	/// Lists installed toolbelt versions and attached sub-belts.
	pub fn list_installed(&self) -> Result<Vec<ToolbeltManifest>, String> {
		let tb_root = self.root.join("toolbelt");
		if !tb_root.exists() {
			return Ok(Vec::new());
		}
		let mut out = Vec::new();
		for entry in fs::read_dir(&tb_root).map_err(|e| e.to_string())?.flatten() {
			let manifest_path = entry.path().join("manifest.json");
			if manifest_path.is_file() {
				if let Ok(raw) = fs::read_to_string(&manifest_path) {
					if let Ok(m) = serde_json::from_str::<ToolbeltManifest>(&raw) {
						out.push(m);
					}
				}
			}
		}
		out.sort_by(|a, b| a.engine_version.cmp(&b.engine_version));
		Ok(out)
	}

	/// Reference-counted removal of a toolbelt version (`owner`-only CAS dirs are deleted;
	/// `shared` dirs decrement `owners` and flip back to `owner` when one remains).
	pub fn remove_version(&self, version: &str, timeout_secs: u64) -> Result<(usize, usize), String> {
		let _guard = self.acquire_lock(&format!("toolbelt remove {version}"), timeout_secs)?;
		let tb_dir = self.toolbelt_dir(version);
		if !tb_dir.exists() {
			return Err(format!("Toolbelt version '{version}' is not installed"));
		}

		let mut index = self.read_index()?;
		let mut deleted_modules = 0usize;
		let mut retained_shared = 0usize;
		let mut keys_to_remove = Vec::new();

		for (key, rec) in index.modules.iter_mut() {
			if let Some(pos) = rec.owners.iter().position(|o| o == version) {
				rec.owners.remove(pos);
				if rec.owners.is_empty() {
					let mod_path = self.sdk_dir().join(key);
					if mod_path.exists() {
						let _ = fs::remove_dir_all(&mod_path);
					}
					keys_to_remove.push(key.clone());
					deleted_modules += 1;
				} else {
					rec.mode = if rec.owners.len() > 1 {
						CasMode::Shared
					} else {
						CasMode::Owner
					};
					retained_shared += 1;
				}
			}
		}

		for k in keys_to_remove {
			index.modules.remove(&k);
		}
		self.write_index_atomic(&index)?;
		fs::remove_dir_all(&tb_dir).map_err(|e| format!("Failed removing toolbelt dir: {e}"))?;
		Ok((deleted_modules, retained_shared))
	}

	/// Garbage-collects unreferenced CAS modules and orphaned `.tmp.<pid>` folders.
	pub fn prune(&self, timeout_secs: u64) -> Result<usize, String> {
		let _guard = self.acquire_lock("toolbelt prune", timeout_secs)?;
		let mut cleaned = 0usize;
		let index = self.read_index()?;

		if self.sdk_dir().exists() {
			for arch_entry in fs::read_dir(self.sdk_dir()).map_err(|e| e.to_string())?.flatten() {
				if !arch_entry.path().is_dir() {
					continue;
				}
				let arch_name = arch_entry.file_name().to_string_lossy().to_string();
				for mod_entry in fs::read_dir(arch_entry.path()).map_err(|e| e.to_string())?.flatten() {
					let name = mod_entry.file_name().to_string_lossy().to_string();
					let rel_key = format!("{arch_name}/{name}");
					if name.contains(".tmp.") || !index.modules.contains_key(&rel_key) {
						if fs::remove_dir_all(mod_entry.path()).is_ok() {
							cleaned += 1;
						}
					}
				}
			}
		}
		Ok(cleaned)
	}

	/// Exports a portable `.pxbelt` (`tar.zst`) offline bundle for the requested engine version.
	pub fn export_pxbelt(&self, version: &str, out_file: &Path) -> Result<(), String> {
		let tb_dir = self.toolbelt_dir(version);
		if !tb_dir.exists() {
			return Err(format!("Cannot export missing toolbelt version '{version}'"));
		}
		if let Some(parent) = out_file.parent() {
			if !parent.as_os_str().is_empty() {
				fs::create_dir_all(parent).map_err(|e| e.to_string())?;
			}
		}
		let f = File::create(out_file).map_err(|e| e.to_string())?;
		let mut enc = zstd::stream::Encoder::new(f, 12).map_err(|e| e.to_string())?;
		let mut tar = tar::Builder::new(&mut enc);
		tar.append_dir_all(format!("toolbelt/{version}"), &tb_dir)
			.map_err(|e| e.to_string())?;

		let index = self.read_index()?;
		for (key, rec) in &index.modules {
			if rec.owners.iter().any(|o| o == version) {
				let mod_path = self.sdk_dir().join(key);
				if mod_path.exists() {
					tar.append_dir_all(format!("sdk/{key}"), &mod_path)
						.map_err(|e| e.to_string())?;
				}
			}
		}
		tar.finish().map_err(|e| e.to_string())?;
		drop(tar);
		enc.finish().map_err(|e| e.to_string())?;
		Ok(())
	}

	/// Imports an air-gapped `.pxbelt` (`tar.zst`) bundle into the local CAS pool.
	pub fn import_pxbelt(&self, bundle_file: &Path, timeout_secs: u64) -> Result<Vec<String>, String> {
		let _guard = self.acquire_lock("toolbelt import", timeout_secs)?;
		fs::create_dir_all(&self.root).map_err(|e| e.to_string())?;
		let f = File::open(bundle_file).map_err(|e| format!("Open '{}': {e}", bundle_file.display()))?;
		let dec = zstd::stream::Decoder::new(f).map_err(|e| e.to_string())?;
		let mut archive = tar::Archive::new(dec);
		let mut imported_versions = Vec::new();

		for entry_res in archive.entries().map_err(|e| e.to_string())? {
			let mut entry = entry_res.map_err(|e| e.to_string())?;
			let rel = entry.path().map_err(|e| e.to_string())?.into_owned();
			if rel.is_absolute()
				|| rel.components().any(|c| matches!(c, std::path::Component::ParentDir))
			{
				return Err(format!("Unsafe path in .pxbelt: {}", rel.display()));
			}
			let dest = self.root.join(&rel);
			if entry.header().entry_type().is_dir() {
				fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
			} else {
				if let Some(p) = dest.parent() {
					fs::create_dir_all(p).map_err(|e| e.to_string())?;
				}
				entry.unpack(&dest).map_err(|e| e.to_string())?;
				if rel.starts_with("toolbelt") && rel.file_name().is_some_and(|n| n == "manifest.json") {
					if let Some(ver) = rel.components().nth(1) {
						imported_versions.push(ver.as_os_str().to_string_lossy().to_string());
					}
				}
			}
		}

		// Reconcile sdk_index.json for each imported version's manifest.
		let mut index = self.read_index()?;
		for ver in &imported_versions {
			let m_path = self.toolbelt_dir(ver).join("manifest.json");
			if let Ok(raw) = fs::read_to_string(&m_path) {
				if let Ok(m) = serde_json::from_str::<ToolbeltManifest>(&raw) {
					for c in &m.components {
						let key = Self::cas_module_key(&c.target_triple, &c.sha256, &c.name);
						let entry = index.modules.entry(key).or_insert(CasModuleRecord {
							sha256: c.sha256.clone(),
							mode: CasMode::Owner,
							owners: Vec::new(),
						});
						if !entry.owners.contains(ver) {
							entry.owners.push(ver.clone());
						}
						entry.mode = if entry.owners.len() > 1 {
							CasMode::Shared
						} else {
							CasMode::Owner
						};
					}
				}
			}
		}
		self.write_index_atomic(&index)?;
		Ok(imported_versions)
	}

	/// Formats the canonical offline-belt-missing diagnostic (exit code 13).
	pub fn format_offline_error(&self, required_version: &str, target_triple: &str) -> String {
		let installed: Vec<String> = self
			.list_installed()
			.unwrap_or_default()
			.into_iter()
			.map(|m| m.engine_version)
			.collect();
		let found = if installed.is_empty() {
			"none".to_string()
		} else {
			installed.join(", ")
		};
		format!(
			"Error: Requires packx {required_version} (Belt_{target_triple}), found {found}.\n\
			 Reason: Offline mode enabled — cannot fetch from network.\n\
			 Fix: From the project directory, run `packx toolbelt install --required` online, or import the project's required `.pxbelt` bundle."
		)
	}

	/// Binds a signing key globally across all toolbelt versions without storing secrets in `config.json`.
	pub fn set_signkey(
		&self,
		key_material_or_path: &str,
		target_override: Option<&str>,
		profile: &str,
	) -> Result<SignKeySlot, String> {
		fs::create_dir_all(&self.root).map_err(|e| e.to_string())?;
		let trimmed = key_material_or_path.trim();
		let lower = trimmed.to_lowercase();

		let (detected_os, kind) = if let Some(t) = target_override {
			(t.to_string(), "explicit".to_string())
		} else if lower.ends_with(".p12") {
			("macos".to_string(), "apple-p12".to_string())
		} else if lower.ends_with(".pfx") || lower.contains("local-ca") || lower.ends_with(".pem") {
			("windows".to_string(), "authenticode-ca".to_string())
		} else {
			("linux".to_string(), "gpg".to_string())
		};

		let keyring_dir = self.root.join("keyring");
		fs::create_dir_all(&keyring_dir).map_err(|e| e.to_string())?;
		let secret_ref = format!("{detected_os}-{profile}.keyref");
		let secret_file = keyring_dir.join(&secret_ref);
		fs::write(&secret_file, trimmed.as_bytes()).map_err(|e| e.to_string())?;
		#[cfg(unix)]
		{
			use std::os::unix::fs::PermissionsExt;
			let _ = fs::set_permissions(&secret_file, fs::Permissions::from_mode(0o600));
		}

		let config_path = self.root.join("config.json");
		let mut cfg: GlobalSignConfig = if config_path.exists() {
			fs::read_to_string(&config_path)
				.ok()
				.and_then(|s| serde_json::from_str(&s).ok())
				.unwrap_or_default()
		} else {
			GlobalSignConfig::default()
		};

		let slot = SignKeySlot {
			target_os: detected_os.clone(),
			profile: profile.to_string(),
			kind,
			keyring_ref: format!("os-keyring://{secret_ref}"),
		};
		cfg.slots.insert(format!("{detected_os}:{profile}"), slot.clone());
		fs::write(&config_path, serde_json::to_vec_pretty(&cfg).unwrap_or_default())
			.map_err(|e| e.to_string())?;
		Ok(slot)
	}
}

/// Installed packaged SDK metadata resolved from CAS (`~/.packx/sdk/...`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstalledSdkInfo {
	pub package_id: String,
	pub version: String,
	pub channel: String,
	pub target_slug: String,
	pub os: String,
	pub architecture: String,
	pub cas_key: String,
	pub root_dir: PathBuf,
	pub worker_bin: PathBuf,
	pub stub_bin: Option<PathBuf>,
}

impl ToolbeltStore {
	/// Installs a packaged `.tar.zst` SDK release archive into the CAS SDK pool,
	/// verifying every file against `checksums.json` and setting it as active for its host triple.
	pub fn install_sdk_archive(
		&self,
		archive_path: &Path,
		owner_engine: &str,
		timeout_secs: u64,
	) -> Result<InstalledSdkInfo, String> {
		let _guard = self.acquire_lock(&format!("install-sdk {}", archive_path.display()), timeout_secs)?;

		let archive_bytes = fs::read(archive_path)
			.map_err(|e| format!("Failed reading SDK archive '{}': {e}", archive_path.display()))?;
		let archive_sha = hex::encode(Sha256::digest(&archive_bytes));

		let stage_tmp = self.root.join(format!("sdk-stage.tmp.{}", std::process::id()));
		if stage_tmp.exists() {
			let _ = fs::remove_dir_all(&stage_tmp);
		}
		fs::create_dir_all(&stage_tmp).map_err(|e| e.to_string())?;

		let dec = zstd::stream::Decoder::new(std::io::Cursor::new(&archive_bytes))
			.map_err(|e| format!("zstd decode failed: {e}"))?;
		let mut tar = tar::Archive::new(dec);
		for entry_res in tar.entries().map_err(|e| e.to_string())? {
			let mut entry = entry_res.map_err(|e| e.to_string())?;
			let rel = entry.path().map_err(|e| e.to_string())?.into_owned();
			if rel.is_absolute()
				|| rel.components().any(|c| matches!(c, std::path::Component::ParentDir))
			{
				let _ = fs::remove_dir_all(&stage_tmp);
				return Err(format!("Unsafe path in SDK archive: {}", rel.display()));
			}
			let dest = stage_tmp.join(&rel);
			if entry.header().entry_type().is_dir() {
				fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
			} else {
				if let Some(p) = dest.parent() {
					fs::create_dir_all(p).map_err(|e| e.to_string())?;
				}
				entry.unpack(&dest).map_err(|e| e.to_string())?;
			}
		}

		// Verify `manifest.json` and every file digest listed in `checksums.json`.
		let manifest_raw = fs::read_to_string(stage_tmp.join("manifest.json"))
			.map_err(|e| format!("Missing manifest.json in SDK archive: {e}"))?;
		let manifest_val: serde_json::Value = serde_json::from_str(&manifest_raw)
			.map_err(|e| format!("Invalid SDK manifest.json: {e}"))?;

		let checksums_raw = fs::read_to_string(stage_tmp.join("checksums.json"))
			.map_err(|e| format!("Missing checksums.json in SDK archive: {e}"))?;
		let checksums: BTreeMap<String, String> = serde_json::from_str(&checksums_raw)
			.map_err(|e| format!("Invalid checksums.json: {e}"))?;

		for (rel, expected_sha) in &checksums {
			let f_path = stage_tmp.join(rel);
			let bytes = fs::read(&f_path)
				.map_err(|e| format!("Missing SDK file '{rel}': {e}"))?;
			let actual = hex::encode(Sha256::digest(&bytes));
			if &actual != expected_sha {
				let _ = fs::remove_dir_all(&stage_tmp);
				return Err(format!(
					"INTEGRITY_MISMATCH in SDK file '{rel}': expected {expected_sha}, got {actual}"
				));
			}
		}

		let package_id = manifest_val["package_id"].as_str().unwrap_or("px-sdk").to_string();
		let version = manifest_val["version"].as_str().unwrap_or("0.0.0").to_string();
		let channel = manifest_val["channel"].as_str().unwrap_or("stable").to_string();
		let target_slug = manifest_val["target_slug"].as_str().unwrap_or("desktop-x86_64-linux").to_string();
		let os = manifest_val["os"].as_str().unwrap_or("linux").to_string();
		let architecture = manifest_val["architecture"].as_str().unwrap_or("x86_64").to_string();

		let triple = format!(
			"{}-{}",
			if architecture == "aarch64" { "arm64" } else { "x86_64" },
			os
		);
		let cas_key = Self::cas_module_key(&triple, &archive_sha, "sdk");
		let final_dir = self.sdk_dir().join(&cas_key);
		if let Some(p) = final_dir.parent() {
			fs::create_dir_all(p).map_err(|e| e.to_string())?;
		}
		if final_dir.exists() {
			let _ = fs::remove_dir_all(&stage_tmp);
		} else {
			fs::rename(&stage_tmp, &final_dir).map_err(|e| format!("Atomic SDK CAS install failed: {e}"))?;
		}

		let mut index = self.read_index()?;
		let rec = index.modules.entry(cas_key.clone()).or_insert(CasModuleRecord {
			sha256: archive_sha,
			mode: CasMode::Owner,
			owners: Vec::new(),
		});
		if !rec.owners.contains(&owner_engine.to_string()) {
			rec.owners.push(owner_engine.to_string());
		}
		rec.mode = if rec.owners.len() > 1 { CasMode::Shared } else { CasMode::Owner };
		self.write_index_atomic(&index)?;

		let entry_name = if os == "windows" { "lib.exe" } else { "px-sdk" };
		let worker_bin = final_dir.join(entry_name);
		#[cfg(unix)]
		if worker_bin.is_file() {
			use std::os::unix::fs::PermissionsExt;
			let _ = fs::set_permissions(&worker_bin, fs::Permissions::from_mode(0o755));
		}
		let stub_candidate = final_dir.join("stubs").join(if os == "windows" { "px-stub.exe" } else { "px-stub" });
		let stub_bin = if stub_candidate.is_file() { Some(stub_candidate) } else { None };

		let info = InstalledSdkInfo {
			package_id,
			version,
			channel,
			target_slug,
			os,
			architecture,
			cas_key,
			root_dir: final_dir,
			worker_bin,
			stub_bin,
		};
		fs::write(
			self.root.join("active_sdk.json"),
			serde_json::to_vec_pretty(&info).unwrap_or_default(),
		)
		.map_err(|e| e.to_string())?;
		Ok(info)
	}

	/// Returns the currently active installed SDK package, if any.
	pub fn active_sdk(&self) -> Option<InstalledSdkInfo> {
		let p = self.root.join("active_sdk.json");
		let raw = fs::read_to_string(p).ok()?;
		let info: InstalledSdkInfo = serde_json::from_str(&raw).ok()?;
		if info.worker_bin.is_file() {
			Some(info)
		} else {
			None
		}
	}

	/// Returns the Unix socket path for the local SDK daemon (`<PACKX_HOME>/run/px-sdk.sock`).
	pub fn sdk_socket_path(&self) -> PathBuf {
		self.root.join("run").join("px-sdk.sock")
	}
}

/// Returns the current host's belt triple (`x86_64-linux`, `x86_64-windows`, `arm64-macos`).
pub fn default_host_triple() -> String {
	let arch = if cfg!(target_arch = "aarch64") { "arm64" } else { "x86_64" };
	let os = TargetOs::current().as_str();
	format!("{arch}-{os}")
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn toolbelt_cas_refcount_and_pxbelt_roundtrip() {
		let tmp = std::env::temp_dir().join(format!("px-tb-test-{}", std::process::id()));
		let _ = fs::remove_dir_all(&tmp);
		let store = ToolbeltStore::at_path(tmp.clone());

		let triples = vec!["x86_64-linux".to_string()];
		store.provision_engine("2.3", "stable", None, &triples, None, 5).unwrap();
		store.provision_engine("2.4", "stable", None, &triples, None, 5).unwrap();

		let shared_key = store
			.install_cas_component("2.3", "x86_64-linux", "runtime-sdk", b"shared-sdk-blob", None)
			.unwrap();
		store
			.install_cas_component("2.4", "x86_64-linux", "runtime-sdk", b"shared-sdk-blob", None)
			.unwrap();

		let idx = store.read_index().unwrap();
		let rec = idx.modules.get(&shared_key).unwrap();
		assert_eq!(rec.mode, CasMode::Shared);
		assert_eq!(rec.owners, vec!["2.3", "2.4"]);

		let bundle = tmp.join("linux-2.4.pxbelt");
		store.export_pxbelt("2.4", &bundle).unwrap();
		assert!(bundle.exists());

		let (deleted, retained) = store.remove_version("2.3", 5).unwrap();
		assert_eq!(deleted, 1);
		assert_eq!(retained, 1);

		let idx_after = store.read_index().unwrap();
		let rec_after = idx_after.modules.get(&shared_key).unwrap();
		assert_eq!(rec_after.mode, CasMode::Owner);
		assert_eq!(rec_after.owners, vec!["2.4"]);

		let _ = fs::remove_dir_all(&tmp);
	}
}
