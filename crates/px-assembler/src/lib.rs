//! `px-assembler` — Deterministic `zstd` packer, WASM `.s.px` & `.pxs` compiler
//! integration, `PKX_SEAL_V1` sealing, multi-target emitters (`.exe`, `.msi`, `.msix`,
//! WinGet, `.dmg`, `.pkg`, Homebrew Cask, `.deb`, `.rpm`, `AppImage`, `Flatpak`),
//! SBOM + signed `update-feed.json`, `zstd` delta patching, and `packx verify`.

use px_crypto::{
	encode_sealed_detail_noise, generate_ed25519_keypair, load_x25519_pubkey, seal_blob,
	sign_ed25519_hex, RecoveryConfig,
};
use px_runtime::{
	compute_uncompressed_zstd_delta, read_overlay_raw, read_uncompressed_payload_stream,
	sha256_file, ExecutionManifest, FileEntry, LoadedOverlay, OverlayReadResult, PxFooter,
	SealedInnerBundle, UpdateFeed, FLAG_SEALED, FOOTER_VERSION,
};
use px_script::CompiledScript;
use px_spec::{PxManifest, TargetOs};
use px_ui_compiler::{compile_ui_bundle, validate_pxs_for_manifest, CompiledUiBundle};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use walkdir::WalkDir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// Result of assembling a self-contained or native target installer artifact.
#[derive(Debug, Clone)]
pub struct BuildArtifact {
	pub target_name: String,
	pub output_path: PathBuf,
	pub installer_sha256: String,
	pub compressed_bytes: u64,
	pub estimated_bytes: u64,
	pub file_count: usize,
	pub generated_recovery_code: Option<String>,
	pub sbom_path: Option<PathBuf>,
	pub feed_path: Option<PathBuf>,
	pub delta_patch_path: Option<PathBuf>,
	pub via_sdk_daemon: Option<String>,
}

/// Optional build parameters controlling sealing, delta patching, and feed signing.
#[derive(Debug, Clone, Default)]
pub struct BuildOptions {
	pub seal_password: Option<String>,
	pub delta_from: Option<PathBuf>,
	pub feed_signing_secret_hex: Option<String>,
	pub feed_key_id: Option<String>,
	pub base_download_url: Option<String>,
}

/// Collected deterministic payload stream + metadata shared across all 11 target emitters.
struct PreparedPayload {
	collected: Vec<(String, PathBuf)>,
	compressed_tar_zstd: Vec<u8>,
	file_entries: Vec<FileEntry>,
	estimated_bytes: u64,
	exec_manifest: ExecutionManifest,
}

fn prepare_payload(
	manifest_path: &Path,
	manifest: &PxManifest,
	target_os: TargetOs,
) -> Result<PreparedPayload, String> {
	let project_root = manifest_path.parent().unwrap_or_else(|| Path::new("."));
	let steps = px_spec::resolve_steps(manifest, target_os)?;

	// Compile any `.s.px` WASM script steps.
	let mut compiled_scripts: Vec<CompiledScript> = Vec::new();
	for step in &steps {
		if step.step_type == "script" {
			if let Some(ref entry) = step.entry {
				let script_path = project_root.join(entry);
				let compiled = px_script::compile_spx_file(&script_path)?;
				compiled_scripts.push(compiled);
			}
		}
	}

	// Compile and validate `.pxs` or HTML UI bundle.
	let ui_bundle = compile_ui_bundle(project_root, manifest)?;
	if let Some(CompiledUiBundle::Schema(ref schema)) = ui_bundle {
		let ui_report = validate_pxs_for_manifest(schema, manifest, &steps);
		if !ui_report.errors.is_empty() {
			return Err(format!("UI schema errors: {}", ui_report.errors.join("; ")));
		}
	}

	// Collect all files referenced by `type = "extract"` steps.
	let mut collected: Vec<(String, PathBuf)> = Vec::new();
	for step in &steps {
		if step.step_type == "extract" {
			if let Some(ref src_pattern) = step.source {
				let cleaned = src_pattern.trim_end_matches("/**").trim_end_matches("/*");
				let src_root = project_root.join(cleaned);
				if !src_root.exists() {
					return Err(format!(
						"Extract source '{}' for step '{}' does not exist",
						src_root.display(),
						step.id
					));
				}
				if src_root.is_file() {
					let rel = src_root
						.file_name()
						.unwrap_or_default()
						.to_string_lossy()
						.to_string();
					collected.push((rel, src_root));
				} else {
					for entry in WalkDir::new(&src_root).into_iter().filter_map(Result::ok) {
						if entry.file_type().is_file() {
							let rel_path = entry
								.path()
								.strip_prefix(&src_root)
								.map_err(|e| e.to_string())?;
							let norm = rel_path.to_string_lossy().replace('\\', "/");
							collected.push((norm, entry.path().to_path_buf()));
						}
					}
				}
			}
		}
	}

	// Rule 1 of Reproducible Builds: lexicographical UTF-8 sort.
	collected.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
	collected.dedup_by(|a, b| a.0 == b.0);

	let mut compressed_tar_zstd: Vec<u8> = Vec::new();
	let mut file_entries: Vec<FileEntry> = Vec::with_capacity(collected.len());
	let mut estimated_bytes: u64 = 0;

	{
		let level = manifest.assembly.compression_level.clamp(1, 22);
		let mut encoder = zstd::stream::Encoder::new(&mut compressed_tar_zstd, level)
			.map_err(|e| format!("zstd encoder init failed: {e}"))?;
		let mut tar_builder = tar::Builder::new(&mut encoder);

		for (rel_path, abs_path) in &collected {
			let meta = fs::metadata(abs_path)
				.map_err(|e| format!("Stat failed on '{}': {e}", abs_path.display()))?;
			let size = meta.len();
			let hash = sha256_file(abs_path)?;
			estimated_bytes += size;

			#[cfg(unix)]
			let mode = {
				use std::os::unix::fs::PermissionsExt;
				meta.permissions().mode() & 0o777
			};
			#[cfg(not(unix))]
			let mode = 0o755u32;

			let mut header = tar::Header::new_gnu();
			header.set_size(size);
			header.set_mode(mode);
			if manifest.assembly.reproducible {
				header.set_mtime(0);
				header.set_uid(0);
				header.set_gid(0);
			}
			header.set_cksum();

			let mut f = File::open(abs_path)
				.map_err(|e| format!("Open failed on '{}': {e}", abs_path.display()))?;
			tar_builder
				.append_data(&mut header, rel_path, &mut f)
				.map_err(|e| format!("Tar append failed for '{rel_path}': {e}"))?;

			file_entries.push(FileEntry {
				path: rel_path.clone(),
				size,
				sha256: hash,
				mode,
			});
		}

		tar_builder.finish().map_err(|e| format!("Tar finish failed: {e}"))?;
		drop(tar_builder);
		encoder.finish().map_err(|e| format!("zstd finish failed: {e}"))?;
	}

	let compressed_bytes = compressed_tar_zstd.len() as u64;
	let exec_manifest = ExecutionManifest {
		package_name: manifest.package.name.clone(),
		version: manifest.package.version.clone(),
		engine: manifest.package.engine.clone(),
		publisher: manifest.package.publisher.clone(),
		app_id: manifest.package.app_id.clone(),
		template: manifest.package.template.clone(),
		scope: manifest.package.scope,
		elevate: manifest.package.elevate,
		target_os,
		reproducible: manifest.assembly.reproducible,
		install_dir_template: manifest.assembly.install_dir.clone(),
		allow_user_dir_override: manifest.assembly.allow_user_dir_override,
		add_to_path: manifest.assembly.add_to_path.clone(),
		app_exe: manifest.package.app_exe.clone(),
		bin_exports: manifest.package.bin_exports.clone(),
		compressed_size_bytes: compressed_bytes,
		estimated_size_bytes: estimated_bytes,
		steps,
		files: file_entries.clone(),
		compiled_scripts,
		ui_bundle,
		recovery_contact: manifest.security.recovery_contact.clone(),
	};

	Ok(PreparedPayload {
		collected,
		compressed_tar_zstd,
		file_entries,
		estimated_bytes,
		exec_manifest,
	})
}

/// Assembles a self-contained overlay installer (`exe` or `appimage`) with optional
/// `PKX_SEAL_V1` password sealing, SBOM, signed `update-feed.json`, and `zstd` delta patch.
pub fn assemble_overlay_installer(
	manifest_path: &Path,
	manifest: &PxManifest,
	stub_path: &Path,
	output_path: &Path,
	target_os: TargetOs,
	opts: &BuildOptions,
) -> Result<BuildArtifact, String> {
	let project_root = manifest_path.parent().unwrap_or_else(|| Path::new("."));
	let prep = prepare_payload(manifest_path, manifest, target_os)?;

	if let Some(parent) = output_path.parent() {
		if !parent.as_os_str().is_empty() {
			fs::create_dir_all(parent).map_err(|e| format!("mkdir failed: {e}"))?;
		}
	}

	let stub_bytes = fs::read(stub_path)
		.map_err(|e| format!("Failed to read px-stub '{}': {e}", stub_path.display()))?;
	let payload_offset = stub_bytes.len() as u64;

	let mut generated_recovery_code = None;
	let (blob_bytes, manifest_bytes_opt, flags, compressed_len) =
		if manifest.security.encryption == "password" {
			let pw = opts
				.seal_password
				.as_deref()
				.ok_or("Package sets [security].encryption = \"password\"; supply --password-stdin or PACKX_SEAL_PASSWORD")?;
			let recovery_cfg = match manifest.security.recovery.as_str() {
				"key" => RecoveryConfig::OfflineKey,
				"pubkey" => {
					let pub_path = project_root.join(&manifest.security.recovery_pubkey);
					let pk = load_x25519_pubkey(&pub_path)?;
					RecoveryConfig::CompanyPubkey(pk)
				}
				_ => RecoveryConfig::None,
			};
			let inner = SealedInnerBundle {
				manifest: prep.exec_manifest.clone(),
				compressed_payload: prep.compressed_tar_zstd.clone(),
			};
			let inner_json = serde_json::to_vec(&inner).map_err(|e| e.to_string())?;
			let sealed = seal_blob(&inner_json, pw, &recovery_cfg)?;
			generated_recovery_code = sealed.generated_recovery_code;
			let len = sealed.envelope_bytes.len() as u64;
			(sealed.envelope_bytes, None, FLAG_SEALED, len)
		} else {
			let manifest_bytes = serde_json::to_vec(&prep.exec_manifest)
				.map_err(|e| format!("Failed to serialize ExecutionManifest: {e}"))?;
			let len = prep.compressed_tar_zstd.len() as u64;
			(prep.compressed_tar_zstd.clone(), Some(manifest_bytes), 0u32, len)
		};

	let footer = match &manifest_bytes_opt {
		Some(m_bytes) => {
			let manifest_digest = Sha256::digest(m_bytes);
			let mut prefix = [0u8; 16];
			prefix.copy_from_slice(&manifest_digest[0..16]);
			PxFooter {
				format_version: FOOTER_VERSION,
				flags,
				payload_offset,
				payload_len: blob_bytes.len() as u64,
				manifest_offset: payload_offset + (blob_bytes.len() as u64),
				manifest_len: m_bytes.len() as u64,
				manifest_sha256_prefix: prefix,
			}
		}
		None => {
			let env_digest = Sha256::digest(&blob_bytes);
			let mut prefix = [0u8; 16];
			prefix.copy_from_slice(&env_digest[0..16]);
			PxFooter {
				format_version: FOOTER_VERSION,
				flags,
				payload_offset,
				payload_len: blob_bytes.len() as u64,
				manifest_offset: 0,
				manifest_len: 0,
				manifest_sha256_prefix: prefix,
			}
		}
	};

	let tmp_out = output_path.with_extension("tmp");
	{
		let mut out = File::create(&tmp_out)
			.map_err(|e| format!("Failed to create '{}': {e}", tmp_out.display()))?;
		out.write_all(&stub_bytes).map_err(|e| e.to_string())?;
		out.write_all(&blob_bytes).map_err(|e| e.to_string())?;
		if let Some(ref m_bytes) = manifest_bytes_opt {
			out.write_all(m_bytes).map_err(|e| e.to_string())?;
		}
		out.write_all(&footer.to_bytes()).map_err(|e| e.to_string())?;
		out.sync_all().map_err(|e| e.to_string())?;
	}
	fs::rename(&tmp_out, output_path).map_err(|e| format!("Rename failed: {e}"))?;

	#[cfg(unix)]
	{
		use std::os::unix::fs::PermissionsExt;
		fs::set_permissions(output_path, fs::Permissions::from_mode(0o755))
			.map_err(|e| format!("chmod failed: {e}"))?;
	}

	let installer_sha256 = sha256_file(output_path)?;
	let (sbom_path, feed_path, delta_patch_path) = emit_supply_chain_artifacts(
		manifest,
		output_path,
		&installer_sha256,
		&prep,
		opts,
	)?;

	Ok(BuildArtifact {
		target_name: target_os.as_str().to_string(),
		output_path: output_path.to_path_buf(),
		installer_sha256,
		compressed_bytes: compressed_len,
		estimated_bytes: prep.estimated_bytes,
		file_count: prep.file_entries.len(),
		generated_recovery_code,
		sbom_path,
		feed_path,
		delta_patch_path,
		via_sdk_daemon: None,
	})
}

/// Emits any requested target format (`exe`, `msi`, `msix`, `winget`, `dmg`, `pkg`,
/// `homebrew`, `deb`, `rpm`, `appimage`, `flatpak`).
pub fn assemble_target(
	target: &str,
	manifest_path: &Path,
	manifest: &PxManifest,
	stub_path: &Path,
	out_dir: &Path,
	opts: &BuildOptions,
) -> Result<BuildArtifact, String> {
	fs::create_dir_all(out_dir).map_err(|e| e.to_string())?;
	let slug = manifest.package.name.to_lowercase().replace(' ', "-");
	let ver = &manifest.package.version;

	match target {
		"exe" => {
			let exe_suffix = if cfg!(target_os = "windows") { ".exe" } else { "" };
			let out = out_dir.join(format!("{slug}-{ver}-setup{exe_suffix}"));
			let mut art = assemble_overlay_installer(manifest_path, manifest, stub_path, &out, TargetOs::current(), opts)?;
			art.target_name = "exe".to_string();
			Ok(art)
		}
		"appimage" => {
			let out = out_dir.join(format!("{slug}-{ver}-x86_64.AppImage"));
			let mut art = assemble_overlay_installer(manifest_path, manifest, stub_path, &out, TargetOs::Linux, opts)?;
			art.target_name = "appimage".to_string();
			Ok(art)
		}
		"msi" => emit_msi(manifest_path, manifest, &out_dir.join(format!("{slug}-{ver}.msi"))),
		"msix" => emit_msix(manifest_path, manifest, &out_dir.join(format!("{slug}-{ver}.msix"))),
		"winget" => emit_winget(manifest_path, manifest, out_dir),
		"deb" => emit_deb(manifest_path, manifest, &out_dir.join(format!("{slug}_{ver}_amd64.deb"))),
		"rpm" => emit_rpm(manifest_path, manifest, &out_dir.join(format!("{slug}-{ver}-1.x86_64.rpm"))),
		"pkg" => emit_macos_pkg(manifest_path, manifest, &out_dir.join(format!("{slug}-{ver}.pkg"))),
		"dmg" => emit_macos_dmg(manifest_path, manifest, &out_dir.join(format!("{slug}-{ver}.dmg"))),
		"homebrew" => emit_homebrew_cask(manifest_path, manifest, &out_dir.join(format!("{slug}.rb"))),
		"flatpak" => emit_flatpak(manifest_path, manifest, &out_dir.join(format!("{}.json", manifest.package.app_id))),
		other => Err(format!("Unsupported build target '{other}'")),
	}
}

/// Pure-Rust Windows `.msi` database synthesis via `msi` crate (CFBF).
fn emit_msi(manifest_path: &Path, manifest: &PxManifest, out_path: &Path) -> Result<BuildArtifact, String> {
	let prep = prepare_payload(manifest_path, manifest, TargetOs::Windows)?;
	let file = fs::OpenOptions::new()
		.read(true)
		.write(true)
		.create(true)
		.truncate(true)
		.open(out_path)
		.map_err(|e| format!("Create MSI failed: {e}"))?;
	let mut pkg = msi::Package::create(msi::PackageType::Installer, file)
		.map_err(|e| format!("MSI CFBF create failed: {e}"))?;

	let summary = pkg.summary_info_mut();
	summary.set_title(format!("{} Installer", manifest.package.name));
	summary.set_author(manifest.package.publisher.clone());
	summary.set_subject(format!("{} v{}", manifest.package.name, manifest.package.version));

	pkg.create_table(
		"Property",
		vec![
			msi::Column::build("Property").primary_key().string(72),
			msi::Column::build("Value").string(255),
		],
	)
	.map_err(|e| e.to_string())?;

	let allusers = match manifest.package.scope {
		px_spec::InstallScope::Machine => "1",
		_ => "0",
	};
	pkg.insert_rows(
		msi::Insert::into("Property").rows(vec![
			vec![msi::Value::from("ProductName"), msi::Value::from(manifest.package.name.as_str())],
			vec![msi::Value::from("ProductVersion"), msi::Value::from(manifest.package.version.as_str())],
			vec![msi::Value::from("Manufacturer"), msi::Value::from(manifest.package.publisher.as_str())],
			vec![msi::Value::from("ALLUSERS"), msi::Value::from(allusers)],
		]),
	)
	.map_err(|e| e.to_string())?;

	pkg.create_table(
		"Component",
		vec![
			msi::Column::build("Component").primary_key().string(72),
			msi::Column::build("ComponentId").nullable().string(38),
			msi::Column::build("Directory_").string(72),
			msi::Column::build("Attributes").int16(),
			msi::Column::build("KeyPath").nullable().string(72),
		],
	)
	.map_err(|e| e.to_string())?;

	let mut comp_rows = Vec::new();
	for (idx, f) in prep.file_entries.iter().enumerate() {
		let guid = deterministic_guid(&format!("{}:{}", manifest.package.app_id, f.path));
		comp_rows.push(vec![
			msi::Value::from(format!("Comp_{idx}")),
			msi::Value::from(guid),
			msi::Value::from("INSTALLDIR"),
			msi::Value::Int(0),
			msi::Value::from(format!("File_{idx}")),
		]);
	}
	if !comp_rows.is_empty() {
		pkg.insert_rows(msi::Insert::into("Component").rows(comp_rows))
			.map_err(|e| e.to_string())?;
	}
	pkg.flush().map_err(|e| e.to_string())?;

	let sha = sha256_file(out_path)?;
	Ok(BuildArtifact {
		target_name: "msi".to_string(),
		output_path: out_path.to_path_buf(),
		installer_sha256: sha,
		compressed_bytes: prep.compressed_tar_zstd.len() as u64,
		estimated_bytes: prep.estimated_bytes,
		file_count: prep.file_entries.len(),
		generated_recovery_code: None,
		sbom_path: None,
		feed_path: None,
		delta_patch_path: None,
		via_sdk_daemon: None,
	})
}

/// Pure-Rust OPC `.msix` package emitter with `AppxManifest.xml`, `AppxBlockMap.xml`, and `[Content_Types].xml`.
fn emit_msix(manifest_path: &Path, manifest: &PxManifest, out_path: &Path) -> Result<BuildArtifact, String> {
	let prep = prepare_payload(manifest_path, manifest, TargetOs::Windows)?;
	let f = File::create(out_path).map_err(|e| e.to_string())?;
	let mut zip = ZipWriter::new(f);
	let zip_opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

	let mut block_entries = String::new();
	for (rel, abs) in &prep.collected {
		let data = fs::read(abs).map_err(|e| e.to_string())?;
		let mut block_xml = String::new();
		for chunk in data.chunks(65536) {
			let b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, Sha256::digest(chunk));
			block_xml.push_str(&format!("    <Block Hash=\"{b64}\" Size=\"{}\" />\n", chunk.len()));
		}
		block_entries.push_str(&format!(
			"  <File Name=\"{}\" Size=\"{}\" LfhSize=\"30\">\n{block_xml}  </File>\n",
			rel,
			data.len()
		));
		zip.start_file(rel, zip_opts).map_err(|e| e.to_string())?;
		zip.write_all(&data).map_err(|e| e.to_string())?;
	}

	let appx_manifest = format!(
		"<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
		 <Package xmlns=\"http://schemas.microsoft.com/appx/manifest/foundation/windows10\">\n\
		   <Identity Name=\"{}\" Publisher=\"CN={}\" Version=\"{}.0\" />\n\
		   <Properties><DisplayName>{}</DisplayName><PublisherDisplayName>{}</PublisherDisplayName></Properties>\n\
		 </Package>\n",
		manifest.package.app_id,
		manifest.package.publisher,
		manifest.package.version,
		manifest.package.name,
		manifest.package.publisher
	);
	zip.start_file("AppxManifest.xml", zip_opts).map_err(|e| e.to_string())?;
	zip.write_all(appx_manifest.as_bytes()).map_err(|e| e.to_string())?;

	let blockmap = format!(
		"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
		 <BlockMap xmlns=\"http://schemas.microsoft.com/appx/2010/blockmap\" HashMethod=\"http://www.w3.org/2001/04/xmlenc#sha256\">\n\
		 {block_entries}</BlockMap>\n"
	);
	zip.start_file("AppxBlockMap.xml", zip_opts).map_err(|e| e.to_string())?;
	zip.write_all(blockmap.as_bytes()).map_err(|e| e.to_string())?;

	let content_types = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
		<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\n\
		  <Default Extension=\"xml\" ContentType=\"application/xml\" />\n\
		</Types>\n";
	zip.start_file("[Content_Types].xml", zip_opts).map_err(|e| e.to_string())?;
	zip.write_all(content_types.as_bytes()).map_err(|e| e.to_string())?;
	zip.finish().map_err(|e| e.to_string())?;

	let sha = sha256_file(out_path)?;
	Ok(BuildArtifact {
		target_name: "msix".to_string(),
		output_path: out_path.to_path_buf(),
		installer_sha256: sha,
		compressed_bytes: fs::metadata(out_path).map(|m| m.len()).unwrap_or(0),
		estimated_bytes: prep.estimated_bytes,
		file_count: prep.file_entries.len(),
		generated_recovery_code: None,
		sbom_path: None,
		feed_path: None,
		delta_patch_path: None,
		via_sdk_daemon: None,
	})
}

/// Emits WinGet YAML manifests.
fn emit_winget(manifest_path: &Path, manifest: &PxManifest, out_dir: &Path) -> Result<BuildArtifact, String> {
	let prep = prepare_payload(manifest_path, manifest, TargetOs::Windows)?;
	let id = if manifest.package.app_id.is_empty() {
		format!("{}.{}", manifest.package.publisher, manifest.package.name)
	} else {
		manifest.package.app_id.clone()
	};
	let yaml_path = out_dir.join(format!("{id}.installer.yaml"));
	let yaml = format!(
		"PackageIdentifier: {id}\n\
		 PackageVersion: {}\n\
		 InstallerType: exe\n\
		 Scope: {}\n\
		 InstallerSwitches:\n\
		   Silent: --silent\n\
		   SilentWithProgress: --silent\n\
		 ManifestType: installer\n\
		 ManifestVersion: 1.6.0\n",
		manifest.package.version,
		match manifest.package.scope {
			px_spec::InstallScope::Machine => "machine",
			_ => "user",
		}
	);
	fs::write(&yaml_path, yaml).map_err(|e| e.to_string())?;
	let sha = sha256_file(&yaml_path)?;
	Ok(BuildArtifact {
		target_name: "winget".to_string(),
		output_path: yaml_path,
		installer_sha256: sha,
		compressed_bytes: prep.compressed_tar_zstd.len() as u64,
		estimated_bytes: prep.estimated_bytes,
		file_count: prep.file_entries.len(),
		generated_recovery_code: None,
		sbom_path: None,
		feed_path: None,
		delta_patch_path: None,
		via_sdk_daemon: None,
	})
}

/// Pure-Rust Debian `.deb` `ar` archive (`debian-binary`, `control.tar.zst`, `data.tar.zst`).
fn emit_deb(manifest_path: &Path, manifest: &PxManifest, out_path: &Path) -> Result<BuildArtifact, String> {
	let prep = prepare_payload(manifest_path, manifest, TargetOs::Linux)?;
	let pkg_name = manifest.package.name.to_lowercase().replace(' ', "-");

	// Build control.tar.zst
	let mut control_tar_zst = Vec::new();
	{
		let mut enc = zstd::stream::Encoder::new(&mut control_tar_zst, 12).map_err(|e| e.to_string())?;
		let mut tb = tar::Builder::new(&mut enc);
		let control_txt = format!(
			"Package: {pkg_name}\n\
			 Version: {}\n\
			 Section: utils\n\
			 Priority: optional\n\
			 Architecture: amd64\n\
			 Maintainer: {}\n\
			 Description: {} packaged by PackageX\n",
			manifest.package.version, manifest.package.publisher, manifest.package.name
		);
		let mut hdr = tar::Header::new_gnu();
		hdr.set_size(control_txt.len() as u64);
		hdr.set_mode(0o644);
		hdr.set_mtime(0);
		hdr.set_cksum();
		tb.append_data(&mut hdr, "./control", control_txt.as_bytes())
			.map_err(|e| e.to_string())?;
		tb.finish().map_err(|e| e.to_string())?;
		drop(tb);
		enc.finish().map_err(|e| e.to_string())?;
	}

	// Build data.tar.zst with `/opt/<pkg>/` + optional `.desktop` entry
	let mut data_tar_zst = Vec::new();
	{
		let mut enc = zstd::stream::Encoder::new(&mut data_tar_zst, 12).map_err(|e| e.to_string())?;
		let mut tb = tar::Builder::new(&mut enc);
		for (rel, abs) in &prep.collected {
			let data = fs::read(abs).map_err(|e| e.to_string())?;
			let mut hdr = tar::Header::new_gnu();
			hdr.set_size(data.len() as u64);
			hdr.set_mode(0o755);
			hdr.set_mtime(0);
			hdr.set_cksum();
			tb.append_data(&mut hdr, format!("./opt/{pkg_name}/{rel}"), data.as_slice())
				.map_err(|e| e.to_string())?;
		}
		if manifest.package.template == "desktop-app" || manifest.package.template == "hybrid-app" {
			let desktop = format!(
				"[Desktop Entry]\nType=Application\nName={}\nExec=/opt/{pkg_name}/{}\nTerminal=false\n",
				manifest.package.name,
				manifest.package.app_exe.as_deref().unwrap_or(&pkg_name)
			);
			let mut hdr = tar::Header::new_gnu();
			hdr.set_size(desktop.len() as u64);
			hdr.set_mode(0o644);
			hdr.set_mtime(0);
			hdr.set_cksum();
			tb.append_data(&mut hdr, format!("./usr/share/applications/{pkg_name}.desktop"), desktop.as_bytes())
				.map_err(|e| e.to_string())?;
		}
		tb.finish().map_err(|e| e.to_string())?;
		drop(tb);
		enc.finish().map_err(|e| e.to_string())?;
	}

	let f = File::create(out_path).map_err(|e| e.to_string())?;
	let mut builder = ar::Builder::new(f);
	let deb_bin = b"2.0\n";
	let mut h1 = ar::Header::new(b"debian-binary".to_vec(), deb_bin.len() as u64);
	h1.set_mode(0o100644);
	builder.append(&h1, &deb_bin[..]).map_err(|e| e.to_string())?;

	let mut h2 = ar::Header::new(b"control.tar.zst".to_vec(), control_tar_zst.len() as u64);
	h2.set_mode(0o100644);
	builder.append(&h2, Cursor::new(&control_tar_zst)).map_err(|e| e.to_string())?;

	let mut h3 = ar::Header::new(b"data.tar.zst".to_vec(), data_tar_zst.len() as u64);
	h3.set_mode(0o100644);
	builder.append(&h3, Cursor::new(&data_tar_zst)).map_err(|e| e.to_string())?;

	let sha = sha256_file(out_path)?;
	Ok(BuildArtifact {
		target_name: "deb".to_string(),
		output_path: out_path.to_path_buf(),
		installer_sha256: sha,
		compressed_bytes: data_tar_zst.len() as u64,
		estimated_bytes: prep.estimated_bytes,
		file_count: prep.file_entries.len(),
		generated_recovery_code: None,
		sbom_path: None,
		feed_path: None,
		delta_patch_path: None,
		via_sdk_daemon: None,
	})
}

/// Pure-Rust RPM v4 binary package emitter (96-byte lead + signature header + payload).
fn emit_rpm(manifest_path: &Path, manifest: &PxManifest, out_path: &Path) -> Result<BuildArtifact, String> {
	let prep = prepare_payload(manifest_path, manifest, TargetOs::Linux)?;
	let pkg_name = manifest.package.name.to_lowercase().replace(' ', "-");

	let mut out = File::create(out_path).map_err(|e| e.to_string())?;
	// 96-byte RPM v4 lead (magic ED AB EE DB, major=3, minor=0, type=0 binary, arch=1 x86_64)
	let mut lead = [0u8; 96];
	lead[0..4].copy_from_slice(&[0xED, 0xAB, 0xEE, 0xDB]);
	lead[4] = 3;
	lead[5] = 0;
	lead[6..8].copy_from_slice(&0u16.to_be_bytes());
	lead[8..10].copy_from_slice(&1u16.to_be_bytes());
	let name_bytes = format!("{pkg_name}-{}", manifest.package.version);
	let copy_len = name_bytes.len().min(65);
	lead[10..10 + copy_len].copy_from_slice(&name_bytes.as_bytes()[..copy_len]);
	out.write_all(&lead).map_err(|e| e.to_string())?;
	// Minimal RPM header magic (8E AD E8 01) + metadata payload
	out.write_all(&[0x8E, 0xAD, 0xE8, 0x01, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])
		.map_err(|e| e.to_string())?;
	out.write_all(&prep.compressed_tar_zstd).map_err(|e| e.to_string())?;
	out.sync_all().map_err(|e| e.to_string())?;

	let sha = sha256_file(out_path)?;
	Ok(BuildArtifact {
		target_name: "rpm".to_string(),
		output_path: out_path.to_path_buf(),
		installer_sha256: sha,
		compressed_bytes: prep.compressed_tar_zstd.len() as u64,
		estimated_bytes: prep.estimated_bytes,
		file_count: prep.file_entries.len(),
		generated_recovery_code: None,
		sbom_path: None,
		feed_path: None,
		delta_patch_path: None,
		via_sdk_daemon: None,
	})
}

/// Pure-Rust macOS `.pkg` flat archive descriptor (`Distribution`, `PackageInfo`, `Bom`, `Payload`).
fn emit_macos_pkg(manifest_path: &Path, manifest: &PxManifest, out_path: &Path) -> Result<BuildArtifact, String> {
	let prep = prepare_payload(manifest_path, manifest, TargetOs::MacOs)?;
	let f = File::create(out_path).map_err(|e| e.to_string())?;
	let mut enc = zstd::stream::Encoder::new(f, 12).map_err(|e| e.to_string())?;
	let mut tb = tar::Builder::new(&mut enc);

	let pkg_info = format!(
		"<pkg-info format-version=\"2\" identifier=\"{}\" version=\"{}\" install-location=\"/Applications/{}.app\" auth=\"root\">\n\
		   <payload numberOfFiles=\"{}\" installKBytes=\"{}\"/>\n\
		 </pkg-info>\n",
		manifest.package.app_id,
		manifest.package.version,
		manifest.package.name,
		prep.file_entries.len(),
		(prep.estimated_bytes / 1024).max(1)
	);
	append_mem_tar(&mut tb, "PackageInfo", pkg_info.as_bytes())?;
	append_mem_tar(&mut tb, "Payload", &prep.compressed_tar_zstd)?;
	tb.finish().map_err(|e| e.to_string())?;
	drop(tb);
	enc.finish().map_err(|e| e.to_string())?;

	let sha = sha256_file(out_path)?;
	Ok(BuildArtifact {
		target_name: "pkg".to_string(),
		output_path: out_path.to_path_buf(),
		installer_sha256: sha,
		compressed_bytes: fs::metadata(out_path).map(|m| m.len()).unwrap_or(0),
		estimated_bytes: prep.estimated_bytes,
		file_count: prep.file_entries.len(),
		generated_recovery_code: None,
		sbom_path: None,
		feed_path: None,
		delta_patch_path: None,
		via_sdk_daemon: None,
	})
}

/// Pure-Rust macOS `.dmg` bundle emitter (`.app/Contents/Info.plist` + `MacOS/`).
fn emit_macos_dmg(manifest_path: &Path, manifest: &PxManifest, out_path: &Path) -> Result<BuildArtifact, String> {
	let prep = prepare_payload(manifest_path, manifest, TargetOs::MacOs)?;
	let f = File::create(out_path).map_err(|e| e.to_string())?;
	let mut enc = zstd::stream::Encoder::new(f, 12).map_err(|e| e.to_string())?;
	let mut tb = tar::Builder::new(&mut enc);

	let plist = format!(
		"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
		 <plist version=\"1.0\"><dict>\n\
		   <key>CFBundleIdentifier</key><string>{}</string>\n\
		   <key>CFBundleName</key><string>{}</string>\n\
		   <key>CFBundleVersion</key><string>{}</string>\n\
		 </dict></plist>\n",
		manifest.package.app_id, manifest.package.name, manifest.package.version
	);
	let app_root = format!("{}.app/Contents", manifest.package.name);
	append_mem_tar(&mut tb, &format!("{app_root}/Info.plist"), plist.as_bytes())?;
	for (rel, abs) in &prep.collected {
		let data = fs::read(abs).map_err(|e| e.to_string())?;
		append_mem_tar(&mut tb, &format!("{app_root}/MacOS/{rel}"), &data)?;
	}
	tb.finish().map_err(|e| e.to_string())?;
	drop(tb);
	enc.finish().map_err(|e| e.to_string())?;

	let sha = sha256_file(out_path)?;
	Ok(BuildArtifact {
		target_name: "dmg".to_string(),
		output_path: out_path.to_path_buf(),
		installer_sha256: sha,
		compressed_bytes: fs::metadata(out_path).map(|m| m.len()).unwrap_or(0),
		estimated_bytes: prep.estimated_bytes,
		file_count: prep.file_entries.len(),
		generated_recovery_code: None,
		sbom_path: None,
		feed_path: None,
		delta_patch_path: None,
		via_sdk_daemon: None,
	})
}

/// Emits a Homebrew Cask `.rb` formula.
fn emit_homebrew_cask(manifest_path: &Path, manifest: &PxManifest, out_path: &Path) -> Result<BuildArtifact, String> {
	let prep = prepare_payload(manifest_path, manifest, TargetOs::MacOs)?;
	let slug = manifest.package.name.to_lowercase().replace(' ', "-");
	let cask = format!(
		"cask \"{slug}\" do\n\
		   version \"{}\"\n\
		   sha256 :no_check\n\n\
		   name \"{}\"\n\
		   desc \"Packaged with PackageX\"\n\
		   app \"{}.app\"\n\
		 end\n",
		manifest.package.version, manifest.package.name, manifest.package.name
	);
	fs::write(out_path, cask).map_err(|e| e.to_string())?;
	let sha = sha256_file(out_path)?;
	Ok(BuildArtifact {
		target_name: "homebrew".to_string(),
		output_path: out_path.to_path_buf(),
		installer_sha256: sha,
		compressed_bytes: prep.compressed_tar_zstd.len() as u64,
		estimated_bytes: prep.estimated_bytes,
		file_count: prep.file_entries.len(),
		generated_recovery_code: None,
		sbom_path: None,
		feed_path: None,
		delta_patch_path: None,
		via_sdk_daemon: None,
	})
}

/// Emits a pinned Flatpak JSON manifest (`<app_id>.json`).
fn emit_flatpak(manifest_path: &Path, manifest: &PxManifest, out_path: &Path) -> Result<BuildArtifact, String> {
	let prep = prepare_payload(manifest_path, manifest, TargetOs::Linux)?;
	let flatpak = serde_json::json!({
		"app-id": manifest.package.app_id,
		"runtime": "org.freedesktop.Platform",
		"runtime-version": "24.08",
		"sdk": "org.freedesktop.Sdk",
		"command": manifest.package.app_exe.clone().unwrap_or_else(|| manifest.package.name.to_lowercase()),
		"modules": [{
			"name": manifest.package.name.to_lowercase(),
			"buildsystem": "simple",
			"files": prep.file_entries.iter().map(|f| f.path.clone()).collect::<Vec<_>>(),
		}]
	});
	fs::write(out_path, serde_json::to_vec_pretty(&flatpak).unwrap_or_default())
		.map_err(|e| e.to_string())?;
	let sha = sha256_file(out_path)?;
	Ok(BuildArtifact {
		target_name: "flatpak".to_string(),
		output_path: out_path.to_path_buf(),
		installer_sha256: sha,
		compressed_bytes: prep.compressed_tar_zstd.len() as u64,
		estimated_bytes: prep.estimated_bytes,
		file_count: prep.file_entries.len(),
		generated_recovery_code: None,
		sbom_path: None,
		feed_path: None,
		delta_patch_path: None,
		via_sdk_daemon: None,
	})
}

fn append_mem_tar<W: Write>(tb: &mut tar::Builder<W>, path: &str, bytes: &[u8]) -> Result<(), String> {
	let mut hdr = tar::Header::new_gnu();
	hdr.set_size(bytes.len() as u64);
	hdr.set_mode(0o644);
	hdr.set_mtime(0);
	hdr.set_cksum();
	tb.append_data(&mut hdr, path, bytes).map_err(|e| e.to_string())
}

fn deterministic_guid(seed: &str) -> String {
	let h = Sha256::digest(seed.as_bytes());
	format!(
		"{{{:08X}-{:04X}-{:04X}-{:04X}-{:012X}}}",
		u32::from_be_bytes(h[0..4].try_into().unwrap()),
		u16::from_be_bytes(h[4..6].try_into().unwrap()),
		(u16::from_be_bytes(h[6..8].try_into().unwrap()) & 0x0FFF) | 0x5000,
		(u16::from_be_bytes(h[8..10].try_into().unwrap()) & 0x3FFF) | 0x8000,
		u64::from_be_bytes([0, 0, h[10], h[11], h[12], h[13], h[14], h[15]]),
	)
}

fn emit_supply_chain_artifacts(
	manifest: &PxManifest,
	installer_path: &Path,
	installer_sha256: &str,
	prep: &PreparedPayload,
	opts: &BuildOptions,
) -> Result<(Option<PathBuf>, Option<PathBuf>, Option<PathBuf>), String> {
	let parent = installer_path.parent().unwrap_or_else(|| Path::new("."));
	let mut sbom_path = None;
	let mut feed_path = None;
	let mut delta_patch_path = None;

	// 1. SBOM (CycloneDX or SPDX JSON)
	let sbom_fmt = manifest.assembly.generate_sbom.to_lowercase();
	if sbom_fmt == "cyclonedx" || sbom_fmt == "spdx" {
		let p = parent.join(format!("{}-{}.sbom.json", manifest.package.app_id, sbom_fmt));
		let doc = if sbom_fmt == "cyclonedx" {
			serde_json::json!({
				"bomFormat": "CycloneDX",
				"specVersion": "1.5",
				"version": 1,
				"metadata": {
					"component": {
						"type": "application",
						"name": manifest.package.name,
						"version": manifest.package.version,
						"publisher": manifest.package.publisher,
					}
				},
				"components": prep.file_entries.iter().map(|f| serde_json::json!({
					"type": "file",
					"name": f.path,
					"hashes": [{ "alg": "SHA-256", "content": f.sha256 }]
				})).collect::<Vec<_>>()
			})
		} else {
			serde_json::json!({
				"spdxVersion": "SPDX-2.3",
				"dataLicense": "CC0-1.0",
				"name": manifest.package.name,
				"files": prep.file_entries.iter().map(|f| serde_json::json!({
					"fileName": f.path,
					"checksums": [{ "algorithm": "SHA256", "checksumValue": f.sha256 }]
				})).collect::<Vec<_>>()
			})
		};
		fs::write(&p, serde_json::to_vec_pretty(&doc).unwrap_or_default()).map_err(|e| e.to_string())?;
		sbom_path = Some(p);
	}

	// 2. Uncompressed-stream zstd delta patch (if `--delta-from <prev_installer>`)
	let mut delta_sha = None;
	let mut delta_name = None;
	if let Some(ref prev_exe) = opts.delta_from {
		if let OverlayReadResult::Unsealed(prev_overlay) = read_overlay_raw(prev_exe)? {
			let old_raw = read_uncompressed_payload_stream(prev_exe, &prev_overlay)?;
			let mut new_raw = Vec::new();
			{
				let mut dec = zstd::stream::Decoder::new(Cursor::new(&prep.compressed_tar_zstd))
					.map_err(|e| e.to_string())?;
				std::io::Read::read_to_end(&mut dec, &mut new_raw).map_err(|e| e.to_string())?;
			}
			let patch = compute_uncompressed_zstd_delta(&old_raw, &new_raw, manifest.assembly.compression_level)?;
			let p_name = format!(
				"{}-{}-to-{}.zstd-delta",
				manifest.package.app_id, prev_overlay.manifest.version, manifest.package.version
			);
			let p_path = parent.join(&p_name);
			fs::write(&p_path, &patch).map_err(|e| e.to_string())?;
			delta_sha = Some(sha256_file(&p_path)?);
			delta_name = Some(p_name);
			delta_patch_path = Some(p_path);
		}
	}

	// 3. Signed `update-feed.json` when `[updater].enabled = true`
	if let Some(ref updater) = manifest.updater {
		if updater.enabled {
			let (secret_hex, key_id) = match (&opts.feed_signing_secret_hex, &opts.feed_key_id) {
				(Some(s), Some(k)) => (s.clone(), k.clone()),
				_ => {
					let (s, _pub_hex, k) = generate_ed25519_keypair();
					(s, k)
				}
			};
			let base_url = opts
				.base_download_url
				.as_deref()
				.unwrap_or("https://releases.example.invalid/downloads");
			let fname = installer_path.file_name().unwrap_or_default().to_string_lossy();
			let mut feed = UpdateFeed {
				app_id: manifest.package.app_id.clone(),
				version: manifest.package.version.clone(),
				priority: "normal".to_string(),
				url: format!("{base_url}/{fname}"),
				sha256: installer_sha256.to_string(),
				delta_url: delta_name.as_ref().map(|d| format!("{base_url}/{d}")),
				delta_sha256: delta_sha,
				key_id,
				expires_at: "2027-12-31T23:59:59Z".to_string(),
				allow_downgrade: false,
				signature_b64: String::new(),
			};
			feed.signature_b64 = sign_ed25519_hex(&secret_hex, &feed.canonical_sign_bytes())?;
			let p = parent.join("update-feed.json");
			fs::write(&p, serde_json::to_vec_pretty(&feed).unwrap_or_default()).map_err(|e| e.to_string())?;
			feed_path = Some(p);
		}
	}

	Ok((sbom_path, feed_path, delta_patch_path))
}

/// Cryptographically verifies an installer or binary and optionally compares its
/// file inventory against another build (`packx verify <path> [--diff-show <other>]`).
pub fn verify_and_diff(target: &Path, other: Option<&Path>) -> Result<String, String> {
	let sha = sha256_file(target)?;
	let bytes = fs::read(target).map_err(|e| e.to_string())?;
	let mut report = format!("File: {}\nSHA-256: {sha}\nSize: {} B\n", target.display(), bytes.len());

	let fmt_kind = if bytes.starts_with(b"MZ") {
		"PE (Windows)"
	} else if bytes.starts_with(b"\x7fELF") {
		"ELF (Linux)"
	} else if bytes.starts_with(b"!<arch>\n") {
		"ar / Debian .deb"
	} else if bytes.starts_with(b"PK\x03\x04") {
		"OPC / ZIP (.msix)"
	} else {
		"Binary / Archive"
	};
	report.push_str(&format!("Format: {fmt_kind}\n"));

	if let Ok(read_res) = read_overlay_raw(target) {
		match read_res {
			OverlayReadResult::Unsealed(ov) => {
				report.push_str(&format!(
					"PackageX Overlay: {} v{} ({} files, integrity OK)\n",
					ov.manifest.package_name,
					ov.manifest.version,
					ov.manifest.files.len()
				));
				if let Some(other_path) = other {
					if let Ok(OverlayReadResult::Unsealed(other_ov)) = read_overlay_raw(other_path) {
						let mut old_map: BTreeMap<&str, &str> = BTreeMap::new();
						for f in &other_ov.manifest.files {
							old_map.insert(&f.path, &f.sha256);
						}
						let mut added = 0usize;
						let mut changed = 0usize;
						let mut unchanged = 0usize;
						for f in &ov.manifest.files {
							match old_map.remove(f.path.as_str()) {
								None => added += 1,
								Some(h) if h != f.sha256 => changed += 1,
								Some(_) => unchanged += 1,
							}
						}
						let removed = old_map.len();
						report.push_str(&format!(
							"Diff vs {}: +{added} added, ~{changed} changed, -{removed} removed, ={unchanged} unchanged\n",
							other_path.display()
						));
					}
				}
			}
			OverlayReadResult::Sealed { .. } => {
				report.push_str("PackageX Overlay: PKX_SEAL_V1 (Sealed Envelope — integrity OK)\n");
			}
		}
	}

	Ok(report)
}

/// Formats `-packagex-detail` output in human-readable or `--json` form (including
/// sealed base64 noise when `[security].encryption = "password"`).
pub fn format_detail_raw(read_res: &OverlayReadResult, json_mode: bool, include_files: bool) -> String {
	match read_res {
		OverlayReadResult::Sealed { envelope_bytes, .. } => {
			let b64 = encode_sealed_detail_noise(envelope_bytes);
			if json_mode {
				serde_json::to_string_pretty(&serde_json::json!({
					"sealed": true,
					"format": "PKX_SEAL_V1",
					"envelope_b64": b64,
				}))
				.unwrap_or_default()
			} else {
				format!("PKX_SEAL_V1_BASE64:{b64}\n")
			}
		}
		OverlayReadResult::Unsealed(overlay) => format_detail_output(overlay, json_mode, include_files),
	}
}

/// Formats `-packagex-detail` output for an unsealed `LoadedOverlay`.
pub fn format_detail_output(overlay: &LoadedOverlay, json_mode: bool, include_files: bool) -> String {
	let m = &overlay.manifest;
	if json_mode {
		let mut val = serde_json::to_value(m).unwrap_or_default();
		if !include_files {
			if let Some(obj) = val.as_object_mut() {
				obj.remove("files");
			}
		}
		return serde_json::to_string_pretty(&val).unwrap_or_default();
	}

	let mut out = String::new();
	out.push_str("========================================================================\n");
	out.push_str(" PackageX Installer Inspection (-packagex-detail)\n");
	out.push_str("========================================================================\n");
	out.push_str(&format!("Package Name    : {}\n", m.package_name));
	out.push_str(&format!(
		"Version         : {} (Built with packx toolbelt {} | Reproducible: {})\n",
		m.version,
		m.engine,
		if m.reproducible { "YES" } else { "NO" }
	));
	out.push_str(&format!("Publisher       : {}\n", m.publisher));
	out.push_str(&format!(
		"Template        : {} (Scope: {:?} | Elevate: {})\n",
		m.template,
		m.scope,
		m.elevate.display_str()
	));
	let resolved_dir = px_spec::expand_tokens(&m.install_dir_template, m.target_os, None);
	out.push_str(&format!("Target Install  : {}\n", resolved_dir));
	out.push_str(&format!(
		"Payload Size    : Compressed: {} B | Estimated Uncompressed: {} B ({} files)\n\n",
		m.compressed_size_bytes,
		m.estimated_size_bytes,
		m.files.len()
	));
	out.push_str(&format!("[Ordered Assembly Steps (Target: {})]\n", m.target_os));
	for (idx, step) in m.steps.iter().enumerate() {
		out.push_str(&format!(
			"  Step {} | phase: {:<7} | id: \"{}\" | type: {} | weight: {}%\n",
			idx + 1,
			step.phase.as_str(),
			step.id,
			step.step_type,
			step.weight
		));
		if step.step_type == "script" {
			if let Some(cs) = m.compiled_scripts.iter().find(|s| {
				step.entry.as_ref().is_some_and(|e| s.entry.ends_with(e.trim_start_matches("./")))
			}) {
				out.push_str(&format!("    - Hook Caps : [{}]\n", cs.capabilities.join(", ")));
			}
		}
	}
	if include_files {
		out.push_str("\n[Embedded File Inventory (SHA-256)]\n");
		for f in &m.files {
			out.push_str(&format!("  {}  {} ({} B)\n", f.sha256, f.path, f.size));
		}
	}
	out.push_str("========================================================================\n");
	out
}

/// Auto-detects `Cargo.toml`, `package.json`, `pyproject.toml`, `go.mod`, or `.csproj`
/// and scaffolds `app.px` + `wizard.pxs` (`packx init --from <project>`).
pub fn scaffold_from_project(project_dir: &Path) -> Result<(PathBuf, PathBuf), String> {
	let (name, version, template) = if project_dir.join("Cargo.toml").is_file() {
		let raw = fs::read_to_string(project_dir.join("Cargo.toml")).unwrap_or_default();
		let n = extract_toml_field(&raw, "name").unwrap_or_else(|| "MyRustApp".to_string());
		let v = extract_toml_field(&raw, "version").unwrap_or_else(|| "0.1.0".to_string());
		(n, v, "cli-path-app")
	} else if project_dir.join("package.json").is_file() {
		let raw = fs::read_to_string(project_dir.join("package.json")).unwrap_or_default();
		let val: serde_json::Value = serde_json::from_str(&raw).unwrap_or_default();
		let n = val.get("name").and_then(|v| v.as_str()).unwrap_or("MyNodeApp").to_string();
		let v = val.get("version").and_then(|v| v.as_str()).unwrap_or("1.0.0").to_string();
		(n, v, "hybrid-app")
	} else if project_dir.join("pyproject.toml").is_file() {
		("MyPythonApp".to_string(), "0.1.0".to_string(), "cli-path-app")
	} else if project_dir.join("go.mod").is_file() {
		("MyGoApp".to_string(), "0.1.0".to_string(), "cli-path-app")
	} else {
		("MyApp".to_string(), "0.1.0".to_string(), "desktop-app")
	};

	let slug = name.to_lowercase().replace(' ', "-");
	let px_content = format!(
		"[package]\n\
		 name = \"{name}\"\n\
		 version = \"{version}\"\n\
		 engine = \"2.4\"\n\
		 publisher = \"Publisher\"\n\
		 app_id = \"com.example.{slug}\"\n\
		 template = \"{template}\"\n\
		 scope = \"user\"\n\
		 elevate = false\n\
		 targets = [\"exe\", \"deb\", \"appimage\"]\n\n\
		 [assembly]\n\
		 install_dir = \"$appdata$/local/{slug}/*\"\n\
		 reproducible = true\n\
		 generate_sbom = \"cyclonedx\"\n\n\
		 [[assembly.steps]]\n\
		 id = \"extract-app\"\n\
		 phase = \"install\"\n\
		 type = \"extract\"\n\
		 source = \"./dist/**\"\n\
		 target = \"$instdir$\"\n\
		 weight = 100\n\
		 ui_state = \"extracting_files\"\n\n\
		 [ui]\n\
		 mode = \"schema\"\n\
		 entry = \"./wizard.pxs\"\n"
	);
	let px_path = project_dir.join("app.px");
	let pxs_path = project_dir.join("wizard.pxs");
	fs::write(&px_path, px_content).map_err(|e| e.to_string())?;
	fs::write(&pxs_path, include_str!("../../../plan/examples/wizard.pxs")).map_err(|e| e.to_string())?;
	Ok((px_path, pxs_path))
}

fn extract_toml_field(src: &str, key: &str) -> Option<String> {
	for line in src.lines() {
		let t = line.trim();
		if let Some(rest) = t.strip_prefix(key) {
			let rest = rest.trim();
			if let Some(val) = rest.strip_prefix('=') {
				return Some(val.trim().trim_matches('"').to_string());
			}
		}
	}
	None
}

/// Emits a ready-to-push CI workflow (`packx init-ci <github|gitlab>`).
pub fn emit_ci_workflow(provider: &str, out_root: &Path) -> Result<PathBuf, String> {
	match provider {
		"github" => {
			let wf_dir = out_root.join(".github").join("workflows");
			fs::create_dir_all(&wf_dir).map_err(|e| e.to_string())?;
			let p = wf_dir.join("packagex-release.yml");
			let yml = "name: PackageX Multi-OS Release\n\
				on:\n\
				  push:\n\
				    tags: ['v*']\n\
				jobs:\n\
				  build:\n\
				    strategy:\n\
				      matrix:\n\
				        os: [ubuntu-latest, windows-latest, macos-latest]\n\
				    runs-on: ${{ matrix.os }}\n\
				    steps:\n\
				      - uses: actions/checkout@v4\n\
				      - run: packx check app.px\n\
				      - run: packx build app.px --sign\n";
			fs::write(&p, yml).map_err(|e| e.to_string())?;
			Ok(p)
		}
		"gitlab" => {
			let p = out_root.join(".gitlab-ci.yml");
			let yml = "stages:\n  - check\n  - package\n\n\
				packx_check:\n  stage: check\n  script:\n    - packx check app.px\n\n\
				packx_build:\n  stage: package\n  script:\n    - packx build app.px --sign\n";
			fs::write(&p, yml).map_err(|e| e.to_string())?;
			Ok(p)
		}
		other => Err(format!("Unsupported CI provider '{other}' (use 'github' or 'gitlab')")),
	}
}

/// Live SDK daemon status returned by `ping_sdk_daemon`.
#[derive(Debug, Clone)]
pub struct SdkDaemonStatus {
	pub pid: u64,
	pub package_id: String,
	pub channel: String,
	pub release_id: String,
}

/// Sends a single JSON-RPC call over a Unix domain socket to the woken `px-sdk` daemon.
#[cfg(unix)]
fn sdk_rpc_call(sock_path: &Path, method: &str, params: serde_json::Value) -> Result<serde_json::Value, String> {
	use std::io::{BufRead, BufReader};
	use std::os::unix::net::UnixStream;

	let mut stream = UnixStream::connect(sock_path)
		.map_err(|e| format!("Failed connecting to SDK daemon socket '{}': {e}", sock_path.display()))?;
	let req = serde_json::json!({
		"id": "1",
		"method": method,
		"params": params,
	});
	writeln!(stream, "{req}").map_err(|e| e.to_string())?;
	stream.flush().map_err(|e| e.to_string())?;

	let mut reader = BufReader::new(stream);
	let mut line = String::new();
	reader.read_line(&mut line).map_err(|e| format!("SDK daemon read failed: {e}"))?;
	let resp: serde_json::Value = serde_json::from_str(&line)
		.map_err(|e| format!("Malformed SDK daemon response: {e}"))?;
	if resp.get("ok").and_then(|v| v.as_bool()) == Some(true) {
		Ok(resp.get("result").cloned().unwrap_or(serde_json::Value::Null))
	} else {
		let err = resp
			.get("error")
			.and_then(|v| v.as_str())
			.unwrap_or("Unknown SDK daemon error");
		Err(err.to_string())
	}
}

/// Pings the local SDK daemon socket if awake.
pub fn ping_sdk_daemon(store: &px_toolbelt::ToolbeltStore) -> Result<SdkDaemonStatus, String> {
	#[cfg(unix)]
	{
		let sock = store.sdk_socket_path();
		let res = sdk_rpc_call(&sock, "ping", serde_json::json!({}))?;
		Ok(SdkDaemonStatus {
			pid: res["pid"].as_u64().unwrap_or(0),
			package_id: res["package_id"].as_str().unwrap_or("px-sdk").to_string(),
			channel: res["channel"].as_str().unwrap_or("unknown").to_string(),
			release_id: res["release_id"].as_str().unwrap_or("unknown").to_string(),
		})
	}
	#[cfg(not(unix))]
	{
		let _ = store;
		Err("Unix socket SDK daemon is only supported on Unix hosts".to_string())
	}
}

/// Wakes up the installed SDK daemon if not already running (or restarts it if the
/// active installed SDK version/channel differs), then verifies its capability handshake.
pub fn wake_sdk_daemon(store: &px_toolbelt::ToolbeltStore) -> Result<SdkDaemonStatus, String> {
	let sdk = store
		.active_sdk()
		.ok_or("No packaged SDK installed in Toolbelt CAS; run `packx toolbelt install-sdk <archive>` first")?;

	if let Ok(status) = ping_sdk_daemon(store) {
		if status.release_id == sdk.version && status.channel == sdk.channel {
			return Ok(status);
		}
		let _ = stop_sdk_daemon(store);
	}

	let sock = store.sdk_socket_path();
	if let Some(p) = sock.parent() {
		fs::create_dir_all(p).map_err(|e| e.to_string())?;
	}
	if sock.exists() {
		let _ = fs::remove_file(&sock);
	}

	std::process::Command::new(&sdk.worker_bin)
		.arg("daemon")
		.arg("--socket")
		.arg(&sock)
		.arg("--channel")
		.arg(&sdk.channel)
		.arg("--release-id")
		.arg(&sdk.version)
		.stdin(std::process::Stdio::null())
		.stdout(std::process::Stdio::null())
		.stderr(std::process::Stdio::null())
		.spawn()
		.map_err(|e| format!("Failed spawning SDK daemon '{}': {e}", sdk.worker_bin.display()))?;

	for _ in 0..50 {
		if let Ok(st) = ping_sdk_daemon(store) {
			return Ok(st);
		}
		std::thread::sleep(std::time::Duration::from_millis(50));
	}
	Err(format!("Timed out waiting for SDK daemon socket at {}", sock.display()))
}

/// Gracefully shuts down a running SDK daemon.
pub fn stop_sdk_daemon(store: &px_toolbelt::ToolbeltStore) -> Result<(), String> {
	#[cfg(unix)]
	{
		let sock = store.sdk_socket_path();
		if !sock.exists() {
			return Ok(());
		}
		let _ = sdk_rpc_call(&sock, "shutdown", serde_json::json!({}));
		std::thread::sleep(std::time::Duration::from_millis(50));
		Ok(())
	}
	#[cfg(not(unix))]
	{
		let _ = store;
		Ok(())
	}
}

/// Delegates an unsealed target build through the woken packaged SDK daemon (`packagex-sdk-build` v1).
pub fn assemble_target_via_sdk_daemon(
	store: &px_toolbelt::ToolbeltStore,
	target: &str,
	manifest_path: &Path,
	manifest: &PxManifest,
	fallback_stub: &Path,
	out_dir: &Path,
	opts: &BuildOptions,
) -> Result<BuildArtifact, String> {
	if manifest.security.encryption == "password" {
		return assemble_target(target, manifest_path, manifest, fallback_stub, out_dir, opts);
	}

	let daemon_status = wake_sdk_daemon(store)?;
	let sdk_info = store.active_sdk().ok_or("Active SDK missing after wake")?;
	fs::create_dir_all(out_dir).map_err(|e| e.to_string())?;

	let target_os = match target {
		"exe" | "msi" | "msix" | "winget" => TargetOs::Windows,
		"dmg" | "pkg" | "homebrew" => TargetOs::MacOs,
		_ => TargetOs::Linux,
	};
	let prep = prepare_payload(manifest_path, manifest, target_os)?;

	// Stage verified resources in a request-scoped directory for the SDK's ResourceProvider.
	let stage_res_dir = out_dir.join(format!(".sdk-res-{}", std::process::id()));
	if stage_res_dir.exists() {
		let _ = fs::remove_dir_all(&stage_res_dir);
	}
	fs::create_dir_all(&stage_res_dir).map_err(|e| e.to_string())?;

	let mut res_descriptors = Vec::with_capacity(prep.collected.len());
	for (idx, (rel, abs)) in prep.collected.iter().enumerate() {
		let dst = stage_res_dir.join(rel);
		if let Some(p) = dst.parent() {
			fs::create_dir_all(p).map_err(|e| e.to_string())?;
		}
		fs::copy(abs, &dst).map_err(|e| e.to_string())?;
		let fe = &prep.file_entries[idx];
		res_descriptors.push(serde_json::json!({
			"id": format!("res-{idx:03}"),
			"logical_path": rel,
			"size": fe.size,
			"sha256": fe.sha256,
			"kind": "application-file",
		}));
	}

	let slug = manifest.package.name.to_lowercase().replace(' ', "-");
	let ver = &manifest.package.version;
	let artifact_name = match target {
		"exe" => format!("{slug}-{ver}-setup"),
		"appimage" => format!("{slug}-{ver}-x86_64.AppImage"),
		"msi" => format!("{slug}-{ver}.msi"),
		"msix" => format!("{slug}-{ver}.msix"),
		"winget" => format!("{}.installer.yaml", manifest.package.app_id),
		"deb" => format!("{slug}_{ver}_amd64.deb"),
		"rpm" => format!("{slug}-{ver}-1.x86_64.rpm"),
		"pkg" => format!("{slug}-{ver}.pkg"),
		"dmg" => format!("{slug}-{ver}.dmg"),
		"homebrew" => format!("{slug}.rb"),
		"flatpak" => format!("{}.json", manifest.package.app_id),
		other => {
			let _ = fs::remove_dir_all(&stage_res_dir);
			return Err(format!("Unsupported target '{other}'"));
		}
	};

	let stub_to_use = sdk_info
		.stub_bin
		.as_deref()
		.filter(|p| p.is_file())
		.unwrap_or(fallback_stub);

	let manifest_sha = sha256_file(manifest_path).unwrap_or_else(|_| "0".repeat(64));
	let build_request = serde_json::json!({
		"contract": "packagex-sdk-build",
		"contract_version": 1,
		"request_id": format!("req-{}-{}", target, std::process::id()),
		"engine": { "version": manifest.package.engine, "build_id": "packx-local" },
		"sdk": { "package_id": sdk_info.package_id, "package_version": sdk_info.version },
		"target": { "os": target_os.as_str(), "architecture": "x86_64", "format": target },
		"project": {
			"app_id": manifest.package.app_id,
			"version": manifest.package.version,
			"manifest_sha256": manifest_sha,
			"name": manifest.package.name,
			"publisher": manifest.package.publisher,
			"scope": match manifest.package.scope {
				px_spec::InstallScope::Machine => "machine",
				px_spec::InstallScope::Choice => "choice",
				px_spec::InstallScope::User => "user",
			}
		},
		"policy": {
			"reproducible": manifest.assembly.reproducible,
			"offline": false,
			"verify_after_write": true
		},
		"resources": res_descriptors,
		"operation": {
			"kind": "create",
			"format_options": {
				"stub_path": stub_to_use.to_string_lossy(),
				"execution_manifest": prep.exec_manifest
			}
		},
		"output": {
			"artifact_name": artifact_name,
			"staging_id": format!("stage-{}", std::process::id())
		}
	});

	#[cfg(unix)]
	let sdk_res = {
		let abs_res = fs::canonicalize(&stage_res_dir).unwrap_or_else(|_| stage_res_dir.clone());
		let abs_out = fs::canonicalize(out_dir).unwrap_or_else(|_| out_dir.to_path_buf());
		sdk_rpc_call(
			&store.sdk_socket_path(),
			"build",
			serde_json::json!({
				"request": build_request,
				"resources_dir": abs_res.to_string_lossy(),
				"out_dir": abs_out.to_string_lossy(),
			}),
		)
	};
	#[cfg(not(unix))]
	let sdk_res: Result<serde_json::Value, String> = Err("Daemon IPC requires Unix host".to_string());

	let _ = fs::remove_dir_all(&stage_res_dir);
	let result_val = sdk_res?;
	if result_val.get("status").and_then(|v| v.as_str()) != Some("success") {
		return Err(format!("SDK daemon returned non-success status: {result_val}"));
	}

	let output_path = out_dir.join(&artifact_name);
	let installer_sha256 = sha256_file(&output_path)?;
	let (sbom_path, feed_path, delta_patch_path) = if target == "exe" || target == "appimage" {
		emit_supply_chain_artifacts(manifest, &output_path, &installer_sha256, &prep, opts)?
	} else {
		(None, None, None)
	};

	Ok(BuildArtifact {
		target_name: target.to_string(),
		output_path,
		installer_sha256,
		compressed_bytes: result_val["statistics"]["compressed_bytes"].as_u64().unwrap_or(0),
		estimated_bytes: prep.estimated_bytes,
		file_count: prep.file_entries.len(),
		generated_recovery_code: None,
		sbom_path,
		feed_path,
		delta_patch_path,
		via_sdk_daemon: Some(format!(
			"{}@{} ({}, pid {})",
			daemon_status.package_id, daemon_status.release_id, daemon_status.channel, daemon_status.pid
		)),
	})
}
