//! Core application state, production OS project persistence, custom File Manager state,
//! multi-step pipeline & script-to-EXE builder state, cross-OS script language mapping,
//! visual `.pxs` UI Editor state + `wl_animate`, and full `app.px` manifest serialization.

use px_analyzer::{
	analyze_project, normalize_display_path, translate_ps1_to_sh, translate_script_to_spx,
	translate_sh_to_ps1, InstallerProviderKind, ProjectAnalysis, TechStack,
};
use px_assembler::{assemble_overlay_installer, BuildOptions};
use px_spec::{AssemblyStep, TargetOs};
use px_ui_compiler::{PxsSchema, ScreenNode, WidgetNode, WindowSpec};
use serde::{Deserialize, Serialize};
use serde_json::{Map as JsonMap, Value as JsonValue};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use wl_animate::{Easing, FrameClock, PlaybackState, Tween};

/// Active top-level Studio mode: DaVinci-style Project Selector vs. Project Editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StudioScreen {
	Selector,
	Editor,
}

/// Filter tabs along the top-left of the Project Selector launcher.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LauncherTab {
	Local,
	Recent,
	Templates,
}

/// Navigation tabs in the left sidebar of the Main Studio Editor covering all of PackageX.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorTab {
	Overview,
	PackageTargets,
	StepsPipeline,
	ScriptsLanguages,
	UiEditor,
	SecuritySigningUpdater,
	BuildSandbox,
}

impl EditorTab {
	pub fn all() -> &'static [Self] {
		&[
			Self::Overview,
			Self::PackageTargets,
			Self::StepsPipeline,
			Self::ScriptsLanguages,
			Self::UiEditor,
			Self::SecuritySigningUpdater,
			Self::BuildSandbox,
		]
	}

	pub fn label(&self) -> &'static str {
		match self {
			Self::Overview => "Overview & Analysis",
			Self::PackageTargets => "Package & Targets",
			Self::StepsPipeline => "Steps & Pipeline",
			Self::ScriptsLanguages => "Scripts & Languages",
			Self::UiEditor => "UI Editor (WinLook)",
			Self::SecuritySigningUpdater => "Security, Signing & Updater",
			Self::BuildSandbox => "Build, Inspect & Sandbox",
		}
	}
}

/// Identifies every editable text field handled by the UTF-8 QoL `TextEditState` engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveField {
	SearchProjects,
	ProjectName,
	// Package & Assembly
	AppVersion,
	Publisher,
	AppId,
	TemplateName,
	AppExe,
	BinExports,
	InstallDir,
	AddToPath,
	// Steps & Download Script Builder
	StepId,
	StepLabel,
	StepSource,
	StepTarget,
	StepEntry,
	StepUiState,
	StepBefore,
	StepAfter,
	StepCheckCmd,
	StepMinVersion,
	StepDownloadUrl,
	StepDownloadSha256,
	DownloadStepId,
	DownloadStepUrl,
	DownloadStepSha256,
	// Scripts & Languages
	ScriptWinExt,
	ScriptLinuxExt,
	ScriptMacExt,
	ScriptCustomExt,
	ScriptEditorContent,
	// Visual UI Editor
	UiWindowTitle,
	UiWindowWidth,
	UiWindowHeight,
	UiNewScreenName,
	UiWidgetText,
	UiWidgetLabel,
	UiWidgetBind,
	// Security, Signing & Updater
	SecurityRecoveryContact,
	SecurityRecoveryPubkey,
	UpdaterFeedUrl,
	UpdaterVersionPath,
	UpdaterDownloadUrlPath,
	UpdaterSha256Path,
}

/// Persisted recent/local project entry displayed in the Project Selector grid.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectCardEntry {
	pub folder_path: PathBuf,
	pub project_name: String,
	pub tech_stack: String,
	pub has_px_manifest: bool,
	pub has_warning: bool,
	pub summary_line: String,
}

/// Directory item rendered inside the standalone Custom All-Rounder File Manager window.
#[derive(Debug, Clone)]
pub struct FmEntry {
	pub name: String,
	pub path: PathBuf,
	pub is_dir: bool,
	pub size_bytes: u64,
	pub badge: Option<String>,
}

/// Inline modal prompt state inside File Manager for Right-Click New Folder / Rename.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FmInlinePromptKind {
	NewFolder,
	Rename(PathBuf),
}

/// Context menu target inside the File Manager window.
#[derive(Debug, Clone)]
pub struct FmContextMenu {
	pub pos_x: f32,
	pub pos_y: f32,
	pub target_path: PathBuf,
	pub target_is_dir: bool,
}

/// State for the standalone File Manager window ("Where is your Project?").
#[derive(Debug, Clone)]
pub struct FileManagerState {
	pub current_dir: PathBuf,
	pub path_input: String,
	pub filter: String,
	pub selected_dir: PathBuf,
	pub selected_item: Option<PathBuf>,
	pub entries: Vec<FmEntry>,
	pub drives: Vec<PathBuf>,
	pub show_hidden: bool,
	pub inline_prompt: Option<(FmInlinePromptKind, String)>,
	pub context_menu: Option<FmContextMenu>,
	pub error: Option<String>,
	pub status: Option<String>,
}

impl FileManagerState {
	/// Initializes the File Manager at the current working directory or user home.
	pub fn new(initial_dir: PathBuf) -> Self {
		let dir = if initial_dir.is_dir() {
			normalize_display_path(fs::canonicalize(&initial_dir).unwrap_or(initial_dir))
		} else {
			default_home_dir()
		};
		let mut fm = Self {
			current_dir: dir.clone(),
			path_input: dir.display().to_string(),
			filter: String::new(),
			selected_dir: dir.clone(),
			selected_item: None,
			entries: Vec::new(),
			drives: discover_roots(),
			show_hidden: false,
			inline_prompt: None,
			context_menu: None,
			error: None,
			status: None,
		};
		fm.refresh();
		fm
	}

	/// Reloads directory contents and tags project markers (`.git`, `Cargo.toml`, `package.json`, `.px`, etc.).
	pub fn refresh(&mut self) {
		self.error = None;
		self.entries.clear();
		self.path_input = self.current_dir.display().to_string();

		let Ok(rd) = fs::read_dir(&self.current_dir) else {
			self.error = Some(format!("Cannot read directory '{}'", self.current_dir.display()));
			return;
		};

		let mut dirs = Vec::new();
		let mut files = Vec::new();
		let filter_low = self.filter.trim().to_ascii_lowercase();

		for item in rd.flatten() {
			let path = item.path();
			let name = item.file_name().to_string_lossy().to_string();
			if !self.show_hidden && name.starts_with('.') && name != ".git" && name != ".packx" {
				continue;
			}
			if !filter_low.is_empty() && !name.to_ascii_lowercase().contains(&filter_low) {
				continue;
			}
			let meta = item.metadata().ok();
			let is_dir = meta.as_ref().is_some_and(|m| m.is_dir());
			let size_bytes = meta.as_ref().map(|m| m.len()).unwrap_or(0);
			let badge = classify_fm_badge(&path, &name, is_dir);
			let entry = FmEntry {
				name,
				path,
				is_dir,
				size_bytes,
				badge,
			};
			if is_dir {
				dirs.push(entry);
			} else {
				files.push(entry);
			}
		}

		dirs.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
		files.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
		self.entries.extend(dirs);
		self.entries.extend(files);
	}

	/// Navigates into a directory and marks it as the active selection.
	pub fn navigate_to(&mut self, dir: PathBuf) {
		if dir.is_dir() {
			self.current_dir = normalize_display_path(fs::canonicalize(&dir).unwrap_or(dir));
			self.selected_dir = self.current_dir.clone();
			self.selected_item = None;
			self.context_menu = None;
			self.inline_prompt = None;
			self.filter.clear();
			self.refresh();
		} else {
			self.error = Some(format!("Not a folder: {}", dir.display()));
		}
	}

	/// Navigates to the parent folder if present.
	pub fn go_up(&mut self) {
		if let Some(parent) = self.current_dir.parent() {
			self.navigate_to(parent.to_path_buf());
		}
	}
}

fn classify_fm_badge(path: &Path, name: &str, is_dir: bool) -> Option<String> {
	if is_dir {
		if path.join(".git").exists() {
			return Some("GIT".to_string());
		}
		if path.join("app.px").is_file() {
			return Some("PX".to_string());
		}
		if path.join("Cargo.toml").is_file() {
			return Some("RUST".to_string());
		}
		if path.join("package.json").is_file() {
			return Some("NODE".to_string());
		}
		if path.join("CMakeLists.txt").is_file() {
			return Some("C/C++".to_string());
		}
		return None;
	}
	let low = name.to_ascii_lowercase();
	if low.ends_with(".px") || low.ends_with(".pxs") || low.ends_with(".s.px") {
		Some("PACKAGEX".to_string())
	} else if low.ends_with(".ps1") || low.ends_with(".sh") || low.ends_with(".bat") || low.ends_with(".py") {
		Some("SCRIPT".to_string())
	} else if low.ends_with(".nsi") || low.ends_with(".iss") || low.ends_with(".wxs") || low.ends_with(".mpdev") {
		Some("INSTALLER".to_string())
	} else if low.ends_with(".exe") || low.ends_with(".msi") {
		Some("BINARY".to_string())
	} else {
		None
	}
}

/// Target OS bucket for an assembly step (`[[assembly.steps]]` vs `[[assembly.<os>.steps]]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StepOsScope {
	All,
	Windows,
	MacOs,
	Linux,
}

impl StepOsScope {
	pub fn all() -> &'static [Self] {
		&[Self::All, Self::Windows, Self::MacOs, Self::Linux]
	}

	pub fn label(&self) -> &'static str {
		match self {
			Self::All => "All OS (Cross-OS)",
			Self::Windows => "Windows",
			Self::MacOs => "macOS",
			Self::Linux => "Linux",
		}
	}
}

/// Editable pipeline step exposed in the Studio Steps GUI.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditableStep {
	pub os_scope: StepOsScope,
	pub id: String,
	pub phase: String,
	pub label: String,
	pub step_type: String,
	pub source: String,
	pub target: String,
	pub entry: String,
	pub compile_mode: String,
	pub check_cmd: String,
	pub min_version: String,
	pub on_missing_url: String,
	pub on_missing_sha256: String,
	pub on_missing_allow_http: bool,
	pub weight: u32,
	pub ui_state: String,
	pub before: String,
	pub after: String,
	/// Optional path to auto-built standalone helper executable (e.g. `.packx/bin/<id>.exe`).
	pub generated_bin: String,
}

impl EditableStep {
	fn from_spec(step: &AssemblyStep, os_scope: StepOsScope) -> Self {
		Self {
			os_scope,
			id: step.id.clone(),
			phase: step.phase.as_str().to_string(),
			label: step.label.clone(),
			step_type: step.step_type.clone(),
			source: step.source.clone().unwrap_or_default(),
			target: step.target.clone().unwrap_or_default(),
			entry: step.entry.clone().unwrap_or_default(),
			compile_mode: step.compile_mode.clone().unwrap_or_else(|| "wasm".to_string()),
			check_cmd: step.check_cmd.clone().unwrap_or_default(),
			min_version: step.min_version.clone().unwrap_or_default(),
			on_missing_url: step
				.on_missing
				.as_ref()
				.map(|o| o.url.clone())
				.unwrap_or_default(),
			on_missing_sha256: step
				.on_missing
				.as_ref()
				.and_then(|o| o.sha256.clone())
				.unwrap_or_default(),
			on_missing_allow_http: step
				.on_missing
				.as_ref()
				.is_some_and(|o| o.allow_insecure_http),
			weight: step.weight,
			ui_state: step.ui_state.clone().unwrap_or_default(),
			before: step.before.clone().unwrap_or_default(),
			after: step.after.clone().unwrap_or_default(),
			generated_bin: String::new(),
		}
	}
}

/// Download-and-compile helper step builder inputs & generated script-extension policy.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScriptLanguageConfig {
	pub windows_ext: String,
	pub linux_ext: String,
	pub macos_ext: String,
	pub custom_ext: String,
	pub auto_build_helper_bin: bool,
}

impl Default for ScriptLanguageConfig {
	fn default() -> Self {
		Self {
			windows_ext: "ps1".to_string(),
			linux_ext: "sh".to_string(),
			macos_ext: "sh".to_string(),
			custom_ext: "s.px".to_string(),
			auto_build_helper_bin: true,
		}
	}
}

/// Persisted per-project Studio metadata stored inside `<project_root>/.packx/studio.json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProjectWorkspaceMeta {
	pub script_policy: ScriptLanguageConfig,
	pub generated_bins: Vec<GeneratedHelperBin>,
}

/// Record of an auto-built helper executable generated for a downloaded or custom script step.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GeneratedHelperBin {
	pub step_id: String,
	pub source_label: String,
	pub binary_path: String,
	pub spx_path: String,
	pub sha256: String,
	pub size_bytes: u64,
}

/// Complete editable `.px` + pipeline + script + security + signing + updater draft held in Studio.
#[derive(Debug, Clone)]
pub struct ProjectConfigDraft {
	// [package]
	pub project_name: String,
	pub version: String,
	pub publisher: String,
	pub app_id: String,
	pub template: String,
	pub scope: String,
	pub scope_default: String,
	pub elevate: String,
	pub targets: Vec<String>,
	pub app_exe: String,
	pub bin_exports: String,
	pub selected_provider: InstallerProviderKind,
	// [assembly]
	pub install_dir: String,
	pub allow_user_dir_override: bool,
	pub add_to_path: String,
	pub compression: String,
	pub compression_level: i32,
	pub reproducible: bool,
	pub generate_sbom: String,
	pub steps: Vec<EditableStep>,
	pub selected_step_idx: usize,
	// Download-a-script GUI builder inputs
	pub download_step_id: String,
	pub download_step_url: String,
	pub download_step_sha256: String,
	pub download_step_os: StepOsScope,
	pub download_step_phase: String,
	// [electron]
	pub electron_optimization: String,
	// [security]
	pub password_sealing: bool,
	pub recovery_mode: String,
	pub recovery_pubkey: String,
	pub recovery_contact: String,
	// [signing]
	pub sign_windows: String,
	pub sign_macos_notarize: bool,
	pub sign_linux_gpg: bool,
	// [updater]
	pub updater_enabled: bool,
	pub updater_feed_url: String,
	pub updater_version_path: String,
	pub updater_download_url_path: String,
	pub updater_sha256_path: String,
	pub updater_delta_patching: String,
	pub updater_interval_hours: u32,
	// Scripts & Helper binaries
	pub script_policy: ScriptLanguageConfig,
	pub selected_script_rel: Option<String>,
	pub script_editor_content: String,
	pub generated_bins: Vec<GeneratedHelperBin>,
}

impl ProjectConfigDraft {
	/// Builds an initial draft from existing `app.px` + `.packx/studio.json` (if present) or `ProjectAnalysis`.
	pub fn from_analysis(analysis: &ProjectAnalysis) -> Self {
		let meta_path = project_meta_path(&analysis.root_dir);
		let meta: ProjectWorkspaceMeta = fs::read_to_string(&meta_path)
			.ok()
			.and_then(|s| serde_json::from_str(&s).ok())
			.unwrap_or_default();

		let first_script_rel = analysis.scripts.first().map(|s| s.relative_path.clone());
		let first_script_body = analysis
			.scripts
			.first()
			.and_then(|s| fs::read_to_string(&s.abs_path).ok())
			.unwrap_or_else(|| {
				"def main():\n\tpackx.log.info(\"Hello from PackageX WASM hook\")\n\tpackx.ui.set_progress(100, \"Done\")\n"
					.to_string()
			});

		let px_path = analysis.root_dir.join("app.px");
		if let Ok(manifest) = px_spec::parse_file(&px_path) {
			let mut steps = Vec::new();
			for st in &manifest.assembly.steps {
				steps.push(EditableStep::from_spec(st, StepOsScope::All));
			}
			if let Some(ref w) = manifest.assembly.windows {
				for st in &w.steps {
					steps.push(EditableStep::from_spec(st, StepOsScope::Windows));
				}
			}
			if let Some(ref m) = manifest.assembly.macos {
				for st in &m.steps {
					steps.push(EditableStep::from_spec(st, StepOsScope::MacOs));
				}
			}
			if let Some(ref l) = manifest.assembly.linux {
				for st in &l.steps {
					steps.push(EditableStep::from_spec(st, StepOsScope::Linux));
				}
			}
			if steps.is_empty() {
				steps.push(default_extract_step(&analysis.project_name, &analysis.recommended_source_dir));
			}
			for b in &meta.generated_bins {
				if let Some(st) = steps.iter_mut().find(|s| s.id == b.step_id) {
					st.generated_bin = b.binary_path.clone();
				}
			}

			let upd = manifest.updater.unwrap_or_default();
			let sig = manifest.signing.unwrap_or_default();
			let elec = manifest.electron.unwrap_or_default();

			return Self {
				project_name: manifest.package.name,
				version: manifest.package.version,
				publisher: manifest.package.publisher,
				app_id: manifest.package.app_id,
				template: manifest.package.template,
				scope: match manifest.package.scope {
					px_spec::InstallScope::User => "user".to_string(),
					px_spec::InstallScope::Machine => "machine".to_string(),
					px_spec::InstallScope::Choice => "choice".to_string(),
				},
				scope_default: match manifest.package.scope_default {
					Some(px_spec::InstallScope::Machine) => "machine".to_string(),
					_ => "user".to_string(),
				},
				elevate: manifest.package.elevate.display_str().to_string(),
				targets: if manifest.package.targets.is_empty() {
					vec!["exe".to_string()]
				} else {
					manifest.package.targets
				},
				app_exe: manifest.package.app_exe.unwrap_or_default(),
				bin_exports: manifest.package.bin_exports.join(", "),
				selected_provider: InstallerProviderKind::PackageX,
				install_dir: manifest.assembly.install_dir,
				allow_user_dir_override: manifest.assembly.allow_user_dir_override,
				add_to_path: manifest.assembly.add_to_path.join(", "),
				compression: if manifest.assembly.compression.is_empty() {
					"zstd".to_string()
				} else {
					manifest.assembly.compression
				},
				compression_level: manifest.assembly.compression_level,
				reproducible: manifest.assembly.reproducible,
				generate_sbom: manifest.assembly.generate_sbom,
				steps,
				selected_step_idx: 0,
				download_step_id: "fetch-runtime-script".to_string(),
				download_step_url: "https://example.com/setup.ps1".to_string(),
				download_step_sha256: String::new(),
				download_step_os: StepOsScope::All,
				download_step_phase: "pre".to_string(),
				electron_optimization: if elec.optimization.is_empty() {
					"prompt".to_string()
				} else {
					elec.optimization
				},
				password_sealing: manifest.security.encryption == "password",
				recovery_mode: manifest.security.recovery,
				recovery_pubkey: manifest.security.recovery_pubkey,
				recovery_contact: manifest.security.recovery_contact,
				sign_windows: sig.windows.unwrap_or_else(|| "none".to_string()),
				sign_macos_notarize: sig.macos_notarize,
				sign_linux_gpg: sig.linux_gpg,
				updater_enabled: upd.enabled,
				updater_feed_url: upd.feed_url,
				updater_version_path: upd.version_path,
				updater_download_url_path: upd.download_url_path,
				updater_sha256_path: upd.sha256_path,
				updater_delta_patching: if upd.delta_patching.is_empty() {
					"zstd".to_string()
				} else {
					upd.delta_patching
				},
				updater_interval_hours: if upd.check_interval_hours == 0 {
					24
				} else {
					upd.check_interval_hours
				},
				script_policy: meta.script_policy,
				selected_script_rel: first_script_rel,
				script_editor_content: first_script_body,
				generated_bins: meta.generated_bins,
			};
		}

		let slug = analysis.folder_name.to_lowercase().replace(' ', "-");
		let default_provider = analysis
			.existing_installers
			.first()
			.map(|e| e.provider)
			.unwrap_or(InstallerProviderKind::PackageX);
		let template = if analysis.has_ui_code {
			"desktop-app".to_string()
		} else {
			"cli-path-app".to_string()
		};

		let mut steps = vec![default_extract_step(
			&analysis.project_name,
			&analysis.recommended_source_dir,
		)];
		for sc in &analysis.scripts {
			let scope = if sc.target_os_hint == "windows" {
				StepOsScope::Windows
			} else if sc.target_os_hint.contains("linux") {
				StepOsScope::Linux
			} else if sc.target_os_hint == "macos" {
				StepOsScope::MacOs
			} else {
				StepOsScope::All
			};
			steps.push(EditableStep {
				os_scope: scope,
				id: format!("run-{}", sanitize_id(&sc.stem)),
				phase: "post".to_string(),
				label: format!("Run {}", sc.relative_path),
				step_type: if sc.extension == "s.px" {
					"script".to_string()
				} else if sc.extension == "ps1" {
					"powershell".to_string()
				} else {
					"shell".to_string()
				},
				source: String::new(),
				target: "$instdir$".to_string(),
				entry: format!("./{}", sc.relative_path),
				compile_mode: if sc.extension == "s.px" {
					"wasm".to_string()
				} else {
					"native-helper".to_string()
				},
				check_cmd: String::new(),
				min_version: String::new(),
				on_missing_url: String::new(),
				on_missing_sha256: String::new(),
				on_missing_allow_http: false,
				weight: 15,
				ui_state: "updating_path".to_string(),
				before: String::new(),
				after: String::new(),
				generated_bin: String::new(),
			});
		}

		Self {
			project_name: analysis.folder_name.clone(),
			version: analysis.version.clone(),
			publisher: "PackageX Developer".to_string(),
			app_id: format!("com.packagex.{slug}"),
			template,
			scope: "user".to_string(),
			scope_default: "user".to_string(),
			elevate: "false".to_string(),
			targets: vec!["exe".to_string(), "msi".to_string()],
			app_exe: analysis.recommended_exe.clone().unwrap_or_default(),
			bin_exports: String::new(),
			selected_provider: default_provider,
			install_dir: format!("$appdata$/local/{slug}/*"),
			allow_user_dir_override: true,
			add_to_path: "$instdir$/bin".to_string(),
			compression: "zstd".to_string(),
			compression_level: 19,
			reproducible: true,
			generate_sbom: "cyclonedx".to_string(),
			steps,
			selected_step_idx: 0,
			download_step_id: "fetch-runtime-script".to_string(),
			download_step_url: "https://example.com/setup.ps1".to_string(),
			download_step_sha256: String::new(),
			download_step_os: StepOsScope::All,
			download_step_phase: "pre".to_string(),
			electron_optimization: "prompt".to_string(),
			password_sealing: false,
			recovery_mode: "key".to_string(),
			recovery_pubkey: String::new(),
			recovery_contact: "Contact IT Support".to_string(),
			sign_windows: "local-ca".to_string(),
			sign_macos_notarize: false,
			sign_linux_gpg: false,
			updater_enabled: false,
			updater_feed_url: format!("https://releases.example.com/{slug}/update-feed.json"),
			updater_version_path: "$.version".to_string(),
			updater_download_url_path: "$.url".to_string(),
			updater_sha256_path: "$.sha256".to_string(),
			updater_delta_patching: "zstd".to_string(),
			updater_interval_hours: 24,
			script_policy: meta.script_policy,
			selected_script_rel: first_script_rel,
			script_editor_content: first_script_body,
			generated_bins: meta.generated_bins,
		}
	}

	/// Toggles a target format (`exe`, `msi`, `msix`, `dmg`, `pkg`, `deb`, `rpm`, `appimage`, etc.).
	pub fn toggle_target(&mut self, target: &str) {
		if let Some(pos) = self.targets.iter().position(|t| t == target) {
			if self.targets.len() > 1 {
				self.targets.remove(pos);
			}
		} else {
			self.targets.push(target.to_string());
		}
	}

	/// Saves per-project workspace metadata (script extension policy + helper binaries) to `.packx/studio.json`.
	pub fn save_workspace_meta(&self, root_dir: &Path) -> Result<PathBuf, String> {
		let path = project_meta_path(root_dir);
		if let Some(p) = path.parent() {
			fs::create_dir_all(p).map_err(|e| format!("Failed creating {}: {e}", p.display()))?;
		}
		let meta = ProjectWorkspaceMeta {
			script_policy: self.script_policy.clone(),
			generated_bins: self.generated_bins.clone(),
		};
		let bytes = serde_json::to_vec_pretty(&meta).map_err(|e| e.to_string())?;
		fs::write(&path, bytes).map_err(|e| format!("Failed writing {}: {e}", path.display()))?;
		Ok(path)
	}

	/// Serializes the full Studio configuration (all `[package]`, `[assembly]`, `steps`, `[electron]`,
	/// `[security]`, `[ui]`, `[updater]`, `[signing]`) into `app.px` and `.packx/studio.json`.
	pub fn save_app_px(&self, analysis: &ProjectAnalysis) -> Result<PathBuf, String> {
		let mut out = String::new();
		out.push_str("[package]\n");
		out.push_str(&format!("name = \"{}\"\n", escape_toml(&self.project_name)));
		out.push_str(&format!("version = \"{}\"\n", escape_toml(&self.version)));
		out.push_str("engine = \"2.4\"\n");
		out.push_str(&format!("publisher = \"{}\"\n", escape_toml(&self.publisher)));
		out.push_str(&format!("app_id = \"{}\"\n", escape_toml(&self.app_id)));
		out.push_str(&format!("template = \"{}\"\n", escape_toml(&self.template)));
		out.push_str(&format!("scope = \"{}\"\n", escape_toml(&self.scope)));
		if self.scope == "choice" {
			let def = if self.scope_default == "machine" { "machine" } else { "user" };
			out.push_str(&format!("scope_default = \"{def}\"\n"));
		}
		let elevate_val = match self.elevate.trim() {
			"true" => "true",
			"auto" | "\"auto\"" => "\"auto\"",
			_ => "false",
		};
		out.push_str(&format!("elevate = {elevate_val}\n"));
		let targets_toml = self
			.targets
			.iter()
			.map(|t| format!("\"{}\"", escape_toml(t)))
			.collect::<Vec<_>>()
			.join(", ");
		out.push_str(&format!("targets = [{targets_toml}]\n"));
		if !self.app_exe.trim().is_empty() {
			out.push_str(&format!("app_exe = \"{}\"\n", escape_toml(self.app_exe.trim())));
		}
		let exports: Vec<String> = split_csv(&self.bin_exports);
		if !exports.is_empty() {
			let joined = exports
				.iter()
				.map(|x| format!("\"{}\"", escape_toml(x)))
				.collect::<Vec<_>>()
				.join(", ");
			out.push_str(&format!("bin_exports = [{joined}]\n"));
		}

		out.push_str("\n[assembly]\n");
		out.push_str(&format!("install_dir = \"{}\"\n", escape_toml(&self.install_dir)));
		out.push_str(&format!("allow_user_dir_override = {}\n", self.allow_user_dir_override));
		let path_dirs = split_csv(&self.add_to_path);
		if !path_dirs.is_empty() {
			let joined = path_dirs
				.iter()
				.map(|x| format!("\"{}\"", escape_toml(x)))
				.collect::<Vec<_>>()
				.join(", ");
			out.push_str(&format!("add_to_path = [{joined}]\n"));
		}
		out.push_str(&format!("compression = \"{}\"\n", escape_toml(&self.compression)));
		out.push_str(&format!("compression_level = {}\n", self.compression_level));
		out.push_str(&format!("reproducible = {}\n", self.reproducible));
		out.push_str(&format!("generate_sbom = \"{}\"\n", escape_toml(&self.generate_sbom)));

		for (scope, header) in [
			(StepOsScope::All, "[[assembly.steps]]"),
			(StepOsScope::Windows, "[[assembly.windows.steps]]"),
			(StepOsScope::MacOs, "[[assembly.macos.steps]]"),
			(StepOsScope::Linux, "[[assembly.linux.steps]]"),
		] {
			for step in self.steps.iter().filter(|s| s.os_scope == scope) {
				out.push('\n');
				out.push_str(header);
				out.push('\n');
				out.push_str(&format!("id = \"{}\"\n", escape_toml(&step.id)));
				out.push_str(&format!("phase = \"{}\"\n", escape_toml(&step.phase)));
				if !step.label.trim().is_empty() {
					out.push_str(&format!("label = \"{}\"\n", escape_toml(&step.label)));
				}
				out.push_str(&format!("type = \"{}\"\n", escape_toml(&step.step_type)));
				if !step.source.trim().is_empty() {
					out.push_str(&format!("source = \"{}\"\n", escape_toml(step.source.trim())));
				}
				if !step.target.trim().is_empty() {
					out.push_str(&format!("target = \"{}\"\n", escape_toml(step.target.trim())));
				}
				if !step.entry.trim().is_empty() {
					out.push_str(&format!("entry = \"{}\"\n", escape_toml(step.entry.trim())));
				}
				if !step.compile_mode.trim().is_empty() && step.step_type == "script" {
					out.push_str(&format!("compile_mode = \"{}\"\n", escape_toml(step.compile_mode.trim())));
				}
				if !step.check_cmd.trim().is_empty() {
					out.push_str(&format!("check_cmd = \"{}\"\n", escape_toml(step.check_cmd.trim())));
				}
				if !step.min_version.trim().is_empty() {
					out.push_str(&format!("min_version = \"{}\"\n", escape_toml(step.min_version.trim())));
				}
				if step.weight > 0 {
					out.push_str(&format!("weight = {}\n", step.weight));
				}
				if !step.ui_state.trim().is_empty() {
					out.push_str(&format!("ui_state = \"{}\"\n", escape_toml(step.ui_state.trim())));
				}
				if !step.before.trim().is_empty() {
					out.push_str(&format!("before = \"{}\"\n", escape_toml(step.before.trim())));
				}
				if !step.after.trim().is_empty() {
					out.push_str(&format!("after = \"{}\"\n", escape_toml(step.after.trim())));
				}
				if !step.on_missing_url.trim().is_empty() {
					let sub_prefix = match scope {
						StepOsScope::All => "assembly.steps.on_missing",
						StepOsScope::Windows => "assembly.windows.steps.on_missing",
						StepOsScope::MacOs => "assembly.macos.steps.on_missing",
						StepOsScope::Linux => "assembly.linux.steps.on_missing",
					};
					out.push_str(&format!("[{sub_prefix}]\n"));
					out.push_str(&format!("url = \"{}\"\n", escape_toml(step.on_missing_url.trim())));
					if !step.on_missing_sha256.trim().is_empty() {
						out.push_str(&format!("sha256 = \"{}\"\n", escape_toml(step.on_missing_sha256.trim())));
					}
					if step.on_missing_allow_http {
						out.push_str("allow_insecure_http = true\n");
					}
				}
			}
		}

		if self.electron_optimization != "prompt"
			|| analysis.tech_stack == TechStack::ElectronNode
		{
			out.push_str("\n[electron]\n");
			out.push_str(&format!("optimization = \"{}\"\n", escape_toml(&self.electron_optimization)));
		}

		out.push_str("\n[security]\n");
		out.push_str(&format!(
			"encryption = \"{}\"\n",
			if self.password_sealing { "password" } else { "none" }
		));
		out.push_str(&format!("recovery = \"{}\"\n", escape_toml(&self.recovery_mode)));
		if !self.recovery_pubkey.trim().is_empty() {
			out.push_str(&format!(
				"recovery_pubkey = \"{}\"\n",
				escape_toml(self.recovery_pubkey.trim())
			));
		}
		if !self.recovery_contact.trim().is_empty() {
			out.push_str(&format!(
				"recovery_contact = \"{}\"\n",
				escape_toml(self.recovery_contact.trim())
			));
		}

		out.push_str("\n[ui]\nmode = \"schema\"\nentry = \"./wizard.pxs\"\ntheme = \"winlook.dark\"\nwinlook_backend = \"win10\"\n");

		if self.updater_enabled {
			out.push_str("\n[updater]\nenabled = true\n");
			out.push_str(&format!("feed_url = \"{}\"\n", escape_toml(&self.updater_feed_url)));
			if !self.updater_version_path.trim().is_empty() {
				out.push_str(&format!(
					"version_path = \"{}\"\n",
					escape_toml(&self.updater_version_path)
				));
			}
			if !self.updater_download_url_path.trim().is_empty() {
				out.push_str(&format!(
					"download_url_path = \"{}\"\n",
					escape_toml(&self.updater_download_url_path)
				));
			}
			if !self.updater_sha256_path.trim().is_empty() {
				out.push_str(&format!(
					"sha256_path = \"{}\"\n",
					escape_toml(&self.updater_sha256_path)
				));
			}
			out.push_str(&format!(
				"delta_patching = \"{}\"\n",
				escape_toml(&self.updater_delta_patching)
			));
			out.push_str(&format!(
				"check_interval_hours = {}\n",
				self.updater_interval_hours
			));
		}

		if self.sign_windows != "none" || self.sign_macos_notarize || self.sign_linux_gpg {
			out.push_str("\n[signing]\n");
			if self.sign_windows != "none" {
				out.push_str(&format!("windows = \"{}\"\n", escape_toml(&self.sign_windows)));
			}
			out.push_str(&format!("macos_notarize = {}\n", self.sign_macos_notarize));
			out.push_str(&format!("linux_gpg = {}\n", self.sign_linux_gpg));
		}

		let px_path = analysis.root_dir.join("app.px");
		fs::write(&px_path, out).map_err(|e| format!("Failed writing {}: {e}", px_path.display()))?;
		let _ = self.save_workspace_meta(&analysis.root_dir);
		Ok(px_path)
	}
}

/// Interactive visual `.pxs` installer UI editor powered by WinLook's `wl_animate`.
pub struct UiDesignerState {
	pub mode: String,
	pub theme: String,
	pub backend: String,
	pub headless_fallback: String,
	pub window_title: String,
	pub window_width: String,
	pub window_height: String,
	pub new_screen_name: String,
	pub accent_rgb: u32,
	pub screens: BTreeMap<String, ScreenNode>,
	pub state_bindings: BTreeMap<String, String>,
	pub active_screen: String,
	pub selected_widget_idx: Option<usize>,
	pub widget_text_buf: String,
	pub widget_label_buf: String,
	pub widget_bind_buf: String,
	pub easing_name: String,
	pub easing: Easing,
	pub clock: FrameClock,
	pub started_at: Instant,
	pub transition_tween: Tween<f64>,
	pub progress_tween: Tween<f64>,
	pub playing: bool,
}

impl UiDesignerState {
	/// Loads existing `wizard.pxs` screens & widgets or creates a clean default wizard schema.
	pub fn from_project(root: &Path, project_name: &str) -> Self {
		let mut mode = "schema".to_string();
		let mut theme = "winlook.dark".to_string();
		let mut backend = "win10".to_string();
		let mut headless_fallback = "tui".to_string();
		if let Ok(manifest) = px_spec::parse_file(&root.join("app.px")) {
			if !manifest.ui.mode.is_empty() {
				mode = manifest.ui.mode;
			}
			if !manifest.ui.theme.is_empty() {
				theme = manifest.ui.theme;
			}
			if !manifest.ui.winlook_backend.is_empty() {
				backend = manifest.ui.winlook_backend;
			}
			if !manifest.ui.headless_fallback.is_empty() {
				headless_fallback = manifest.ui.headless_fallback;
			}
		}

		let mut title = format!("{project_name} Setup");
		let mut w = 680u32;
		let mut h = 460u32;
		let mut state_bindings = default_state_bindings();
		let mut screens = default_screens(project_name);

		let pxs_path = root.join("wizard.pxs");
		if let Ok(schema) = px_ui_compiler::parse_pxs_file(&pxs_path) {
			if !schema.window.title.is_empty() {
				title = schema.window.title;
			}
			if schema.window.width > 0 {
				w = schema.window.width;
			}
			if schema.window.height > 0 {
				h = schema.window.height;
			}
			if !schema.state_bindings.is_empty() {
				state_bindings = schema.state_bindings;
			}
			if !schema.screens.is_empty() {
				screens = schema.screens;
			}
		}

		let active_screen = if screens.contains_key("WelcomePage") {
			"WelcomePage".to_string()
		} else {
			screens.keys().next().cloned().unwrap_or_else(|| "WelcomePage".to_string())
		};

		let mut st = Self {
			mode,
			theme,
			backend,
			headless_fallback,
			window_title: title,
			window_width: w.to_string(),
			window_height: h.to_string(),
			new_screen_name: "CustomStepPage".to_string(),
			accent_rgb: 0xe05a47,
			screens,
			state_bindings,
			active_screen,
			selected_widget_idx: Some(0),
			widget_text_buf: String::new(),
			widget_label_buf: String::new(),
			widget_bind_buf: String::new(),
			easing_name: "EaseOutCubic".to_string(),
			easing: Easing::EaseOutCubic,
			clock: FrameClock::sixty_fps(),
			started_at: Instant::now(),
			transition_tween: Tween::new(0.0, 1.0, Duration::from_millis(550), Easing::EaseOutCubic),
			progress_tween: Tween::new(0.0, 78.0, Duration::from_millis(1400), Easing::EaseInOutCubic),
			playing: true,
		};
		st.load_widget_buffers();
		st.replay();
		st
	}

	/// Selects a screen tab inside the UI Editor and refreshes widget property buffers.
	pub fn select_screen(&mut self, name: &str) {
		self.active_screen = name.to_string();
		let has_widgets = self
			.screens
			.get(name)
			.is_some_and(|s| !s.children.is_empty());
		self.selected_widget_idx = if has_widgets { Some(0) } else { None };
		self.load_widget_buffers();
		self.replay();
	}

	/// Selects a widget by index in the current screen.
	pub fn select_widget(&mut self, idx: usize) {
		self.selected_widget_idx = Some(idx);
		self.load_widget_buffers();
	}

	/// Copies the currently selected widget's `text`/`label`/`bind` props into editable buffers.
	pub fn load_widget_buffers(&mut self) {
		self.widget_text_buf.clear();
		self.widget_label_buf.clear();
		self.widget_bind_buf.clear();
		let Some(idx) = self.selected_widget_idx else { return };
		let Some(screen) = self.screens.get(&self.active_screen) else { return };
		let Some(w) = screen.children.get(idx) else { return };
		self.widget_text_buf = w
			.props
			.get("text")
			.and_then(|v| v.as_str())
			.unwrap_or("")
			.to_string();
		self.widget_label_buf = w
			.props
			.get("label")
			.and_then(|v| v.as_str())
			.unwrap_or("")
			.to_string();
		self.widget_bind_buf = w
			.props
			.get("bind")
			.and_then(|v| v.as_str())
			.unwrap_or("")
			.to_string();
	}

	/// Writes editable property buffers back into the selected widget's `props`.
	pub fn sync_selected_widget_props(&mut self) {
		let Some(idx) = self.selected_widget_idx else { return };
		let Some(screen) = self.screens.get_mut(&self.active_screen) else { return };
		let Some(w) = screen.children.get_mut(idx) else { return };
		update_or_remove_prop(&mut w.props, "text", &self.widget_text_buf);
		update_or_remove_prop(&mut w.props, "label", &self.widget_label_buf);
		update_or_remove_prop(&mut w.props, "bind", &self.widget_bind_buf);
	}

	/// Appends a new component node from the Studio palette into the active screen.
	pub fn add_widget(&mut self, component: &str) {
		let mut props = BTreeMap::new();
		match component {
			"Heading" => {
				props.insert("text".to_string(), JsonValue::String("Section Heading".to_string()));
			}
			"Text" => {
				props.insert(
					"text".to_string(),
					JsonValue::String("Informational text rendered natively via WinLook.".to_string()),
				);
			}
			"DirectoryPicker" => {
				props.insert("label".to_string(), JsonValue::String("Install Directory".to_string()));
				props.insert("bind".to_string(), JsonValue::String("assembly.install_dir".to_string()));
			}
			"PasswordInput" => {
				props.insert("label".to_string(), JsonValue::String("Unlock Passphrase".to_string()));
				props.insert("bind".to_string(), JsonValue::String("security.password".to_string()));
			}
			"ProgressBar" => {
				props.insert("bind".to_string(), JsonValue::String("progress_percent".to_string()));
			}
			"Checkbox" => {
				props.insert("label".to_string(), JsonValue::String("Add binaries to $PATH".to_string()));
				props.insert("bind".to_string(), JsonValue::String("assembly.add_to_path".to_string()));
			}
			"Button" => {
				props.insert("label".to_string(), JsonValue::String("Continue".to_string()));
			}
			"LogView" => {
				props.insert("bind".to_string(), JsonValue::String("log_lines".to_string()));
			}
			_ => {}
		}

		let screen = self
			.screens
			.entry(self.active_screen.clone())
			.or_insert_with(|| ScreenNode {
				layout: "vertical".to_string(),
				padding: Some(20),
				gap: Some(12),
				children: Vec::new(),
			});
		screen.children.push(WidgetNode {
			component: Some(component.to_string()),
			layout: None,
			align: None,
			gap: None,
			props,
			children: Vec::new(),
		});
		self.selected_widget_idx = Some(screen.children.len() - 1);
		self.load_widget_buffers();
	}

	/// Removes the currently selected widget from the active screen.
	pub fn remove_selected_widget(&mut self) {
		let Some(idx) = self.selected_widget_idx else { return };
		let Some(screen) = self.screens.get_mut(&self.active_screen) else { return };
		if idx < screen.children.len() {
			screen.children.remove(idx);
			self.selected_widget_idx = if screen.children.is_empty() {
				None
			} else {
				Some(idx.min(screen.children.len() - 1))
			};
			self.load_widget_buffers();
		}
	}

	/// Moves the selected widget up (-1) or down (+1) in the active screen.
	pub fn move_selected_widget(&mut self, delta: isize) {
		let Some(idx) = self.selected_widget_idx else { return };
		let Some(screen) = self.screens.get_mut(&self.active_screen) else { return };
		let target = idx as isize + delta;
		if target >= 0 && (target as usize) < screen.children.len() {
			screen.children.swap(idx, target as usize);
			self.selected_widget_idx = Some(target as usize);
		}
	}

	/// Adds a new custom screen tab to the `.pxs` schema and switches to it.
	pub fn add_screen(&mut self, name: &str) {
		let clean = name.trim();
		if clean.is_empty() {
			return;
		}
		if !self.screens.contains_key(clean) {
			let mut props = BTreeMap::new();
			props.insert("text".to_string(), JsonValue::String(clean.to_string()));
			self.screens.insert(
				clean.to_string(),
				ScreenNode {
					layout: "vertical".to_string(),
					padding: Some(20),
					gap: Some(12),
					children: vec![WidgetNode {
						component: Some("Heading".to_string()),
						layout: None,
						align: None,
						gap: None,
						props,
						children: Vec::new(),
					}],
				},
			);
		}
		self.select_screen(clean);
	}

	/// Restarts the `wl_animate` transition & progress tweens for live previewing.
	pub fn replay(&mut self) {
		self.clock.reset();
		self.started_at = Instant::now();
		self.transition_tween = Tween::new(0.0, 1.0, Duration::from_millis(550), self.easing);
		self.progress_tween = Tween::new(8.0, 88.0, Duration::from_millis(1600), self.easing);
		self.playing = true;
	}

	/// Advances `wl_animate::FrameClock` and both tweens; returns `true` if still animating.
	pub fn tick(&mut self) -> bool {
		if !self.playing {
			return false;
		}
		let elapsed = self.started_at.elapsed();
		if let Some(frame) = self.clock.tick(elapsed) {
			self.transition_tween.advance(frame.delta);
			self.progress_tween.advance(frame.delta);
			if self.transition_tween.state() == PlaybackState::Finished
				&& self.progress_tween.state() == PlaybackState::Finished
			{
				self.playing = false;
			}
		}
		self.playing
	}

	/// Selects an easing curve by label and replays the animation.
	pub fn set_easing(&mut self, name: &str) {
		self.easing_name = name.to_string();
		self.easing = match name {
			"Linear" => Easing::Linear,
			"EaseOutQuad" => Easing::EaseOutQuad,
			"EaseInOutCubic" => Easing::EaseInOutCubic,
			"EaseOutSine" => Easing::EaseOutSine,
			_ => Easing::EaseOutCubic,
		};
		self.replay();
	}

	/// Saves the full edited `.pxs` schema back to `wizard.pxs` and updates `[ui]` in `app.px`.
	pub fn save_wizard_pxs(&self, root: &Path) -> Result<PathBuf, String> {
		let pxs_path = root.join("wizard.pxs");
		let w = self.window_width.trim().parse::<u32>().unwrap_or(680);
		let h = self.window_height.trim().parse::<u32>().unwrap_or(460);
		let schema = PxsSchema {
			schema_url: None,
			engine: "packagex-schema".to_string(),
			target: if self.mode == "html" {
				"tauri.webview".to_string()
			} else {
				"cross-os.native".to_string()
			},
			windows_backend: Some(self.backend.clone()),
			theme: Some(self.theme.clone()),
			headless_fallback: Some(self.headless_fallback.clone()),
			window: WindowSpec {
				title: self.window_title.clone(),
				width: w,
				height: h,
				resizable: false,
			},
			state_bindings: self.state_bindings.clone(),
			screens: self.screens.clone(),
		};

		let mut root_val = serde_json::to_value(&schema).unwrap_or_else(|_| JsonValue::Object(JsonMap::new()));
		if let Some(obj) = root_val.as_object_mut() {
			obj.insert(
				"accentColor".to_string(),
				JsonValue::String(format!("#{:06x}", self.accent_rgb)),
			);
			obj.insert(
				"animation".to_string(),
				serde_json::json!({
					"library": "wl_animate",
					"easing": self.easing_name,
				}),
			);
		}
		fs::write(&pxs_path, serde_json::to_vec_pretty(&root_val).unwrap_or_default())
			.map_err(|e| format!("Failed writing {}: {e}", pxs_path.display()))?;
		Ok(pxs_path)
	}
}

/// Downloads a script from `url` (supports `https://`, optional `http://`, `file://`, or local path),
/// saves it under `.packx/scripts/`, translates a `.s.px` WASM wrapper, compiles it, and builds
/// a standalone executable helper binary (`.packx/bin/<step_id>[.exe]`) using `px-stub`.
pub fn download_and_build_script_step(
	project_root: &Path,
	app_name: &str,
	step_id: &str,
	url_or_path: &str,
	expected_sha256: Option<&str>,
	os_scope: StepOsScope,
	phase: &str,
	stub_bin: Option<&Path>,
) -> Result<(EditableStep, GeneratedHelperBin), String> {
	let clean_id = sanitize_id(step_id);
	if clean_id.is_empty() {
		return Err("Step ID must not be empty.".to_string());
	}
	let raw_url = url_or_path.trim();
	if raw_url.is_empty() {
		return Err("Script URL or local file path must not be empty.".to_string());
	}

	let fetched_bytes = fetch_url_or_file(raw_url)?;
	let actual_sha = hex::encode(Sha256::digest(&fetched_bytes));
	if let Some(exp) = expected_sha256.map(str::trim).filter(|s| !s.is_empty()) {
		if !actual_sha.eq_ignore_ascii_case(exp) {
			return Err(format!(
				"SHA-256 mismatch for '{raw_url}': expected {exp}, got {actual_sha}"
			));
		}
	}

	let ext = raw_url
		.rsplit('/')
		.next()
		.and_then(|name| {
			if name.to_ascii_lowercase().ends_with(".s.px") {
				Some("s.px")
			} else {
				name.rsplit_once('.').map(|(_, e)| e)
			}
		})
		.filter(|e| matches!(e.to_ascii_lowercase().as_str(), "ps1" | "sh" | "bat" | "py" | "s.px"))
		.unwrap_or(match os_scope {
			StepOsScope::Windows => "ps1",
			StepOsScope::Linux | StepOsScope::MacOs => "sh",
			StepOsScope::All => "s.px",
		});

	let scripts_dir = project_root.join(".packx").join("scripts");
	fs::create_dir_all(&scripts_dir).map_err(|e| e.to_string())?;
	let downloaded_rel = format!(".packx/scripts/{clean_id}.{ext}");
	let downloaded_abs = project_root.join(&downloaded_rel);
	fs::write(&downloaded_abs, &fetched_bytes)
		.map_err(|e| format!("Failed saving {}: {e}", downloaded_abs.display()))?;

	let script_text = String::from_utf8_lossy(&fetched_bytes).to_string();
	let helper = build_script_helper_binary(
		project_root,
		app_name,
		&clean_id,
		&script_text,
		&downloaded_rel,
		stub_bin,
	)?;

	let step = EditableStep {
		os_scope,
		id: clean_id.clone(),
		phase: if matches!(phase, "pre" | "install" | "post") {
			phase.to_string()
		} else {
			"pre".to_string()
		},
		label: format!("Run downloaded script {clean_id}"),
		step_type: "script".to_string(),
		source: String::new(),
		target: "$instdir$".to_string(),
		entry: format!("./{}", helper.spx_path),
		compile_mode: "wasm".to_string(),
		check_cmd: format!("{} --version", helper.binary_path),
		min_version: String::new(),
		on_missing_url: if raw_url.starts_with("http://") || raw_url.starts_with("https://") {
			raw_url.to_string()
		} else {
			String::new()
		},
		on_missing_sha256: actual_sha,
		on_missing_allow_http: raw_url.starts_with("http://"),
		weight: 15,
		ui_state: "installing_dependency".to_string(),
		before: String::new(),
		after: String::new(),
		generated_bin: helper.binary_path.clone(),
	};

	Ok((step, helper))
}

/// Compiles a script into a deterministic `.s.px` WASM hook AND packages a standalone
/// self-contained helper executable (`.packx/bin/<step_id>[.exe]`) using `px-stub` when present.
pub fn build_script_helper_binary(
	project_root: &Path,
	app_name: &str,
	step_id: &str,
	script_source: &str,
	source_label: &str,
	stub_bin: Option<&Path>,
) -> Result<GeneratedHelperBin, String> {
	let clean_id = sanitize_id(step_id);
	let scripts_dir = project_root.join(".packx").join("scripts");
	let bin_dir = project_root.join(".packx").join("bin");
	fs::create_dir_all(&scripts_dir).map_err(|e| e.to_string())?;
	fs::create_dir_all(&bin_dir).map_err(|e| e.to_string())?;

	let spx_rel = format!(".packx/scripts/{clean_id}.s.px");
	let spx_abs = project_root.join(&spx_rel);
	let spx_src = if source_label.to_ascii_lowercase().ends_with(".s.px") {
		script_source.to_string()
	} else {
		translate_script_to_spx(script_source, app_name, source_label)
	};

	// Validate compilation to deterministic WASM bytecode via `px-script`.
	let compiled = px_script::compile_spx_str(&spx_rel, &spx_src)?;
	fs::write(&spx_abs, &spx_src).map_err(|e| e.to_string())?;

	let exe_suffix = if cfg!(windows) { ".exe" } else { "" };
	let wasm_abs = bin_dir.join(format!("{clean_id}.wasm"));
	fs::write(&wasm_abs, &compiled.wasm_bytes).map_err(|e| e.to_string())?;

	let helper_px = format!(
		"[package]\n\
		name = \"{clean_id}\"\n\
		version = \"1.0.0\"\n\
		engine = \"2.4\"\n\
		publisher = \"PackageX Helper\"\n\
		app_id = \"com.packagex.helper.{clean_id}\"\n\
		template = \"cli-path-app\"\n\
		scope = \"user\"\n\
		elevate = false\n\
		targets = [\"exe\"]\n\n\
		[assembly]\n\
		install_dir = \"$appdata$/local/packagex-helpers/{clean_id}/*\"\n\
		allow_user_dir_override = false\n\
		reproducible = true\n\n\
		[[assembly.steps]]\n\
		id = \"extract-helper-script\"\n\
		phase = \"install\"\n\
		label = \"Staging helper script\"\n\
		type = \"extract\"\n\
		source = \"./{spx_rel}\"\n\
		target = \"$instdir$\"\n\
		weight = 50\n\n\
		[[assembly.steps]]\n\
		id = \"run-helper-wasm\"\n\
		phase = \"post\"\n\
		label = \"Executing helper WASM hook\"\n\
		type = \"script\"\n\
		entry = \"./{spx_rel}\"\n\
		compile_mode = \"wasm\"\n\
		weight = 50\n"
	);
	let helper_px_abs = scripts_dir.join(format!("{clean_id}.helper.px"));
	fs::write(&helper_px_abs, &helper_px).map_err(|e| e.to_string())?;
	let parsed = px_spec::parse_file(&helper_px_abs)?;

	let bin_rel = format!(".packx/bin/{clean_id}{exe_suffix}");
	let bin_abs = project_root.join(&bin_rel);
	if let Some(stub) = stub_bin.filter(|p| p.is_file()) {
		let art = assemble_overlay_installer(
			&helper_px_abs,
			&parsed,
			stub,
			&bin_abs,
			TargetOs::current(),
			&BuildOptions::default(),
		)?;
		let size_bytes = fs::metadata(&bin_abs).map(|m| m.len()).unwrap_or(0);
		return Ok(GeneratedHelperBin {
			step_id: clean_id,
			source_label: source_label.to_string(),
			binary_path: bin_rel,
			spx_path: spx_rel,
			sha256: art.installer_sha256,
			size_bytes,
		});
	}

	// Fallback if `px-stub` wasn't built yet: record compiled `.wasm` runner artifact cleanly.
	let wasm_rel = format!(".packx/bin/{clean_id}.wasm");
	let sha256 = hex::encode(Sha256::digest(&compiled.wasm_bytes));
	Ok(GeneratedHelperBin {
		step_id: clean_id,
		source_label: source_label.to_string(),
		binary_path: wasm_rel,
		spx_path: spx_rel,
		sha256,
		size_bytes: compiled.wasm_bytes.len() as u64,
	})
}

fn fetch_url_or_file(raw: &str) -> Result<Vec<u8>, String> {
	if let Some(rest) = raw.strip_prefix("file://") {
		let path = if cfg!(windows) && rest.starts_with('/') && rest.chars().nth(2) == Some(':') {
			&rest[1..]
		} else {
			rest
		};
		return fs::read(path).map_err(|e| format!("Failed reading file URL '{raw}': {e}"));
	}
	if !raw.starts_with("http://") && !raw.starts_with("https://") {
		return fs::read(raw).map_err(|e| format!("Failed reading local script '{raw}': {e}"));
	}

	let curl_bin = if cfg!(windows) { "curl.exe" } else { "curl" };
	let out = Command::new(curl_bin)
		.args(["-fsSL", "--max-time", "20", raw])
		.output()
		.map_err(|e| format!("Failed executing '{curl_bin}' to download '{raw}': {e}"))?;
	if !out.status.success() {
		let err = String::from_utf8_lossy(&out.stderr);
		return Err(format!("Download failed ({}): {}", out.status, err.trim()));
	}
	Ok(out.stdout)
}

/// Generates an OS counterpart script (`.sh`, `.ps1`, or `.s.px`) for an existing detected script.
pub fn generate_script_counterpart(
	project_root: &Path,
	app_name: &str,
	src_rel: &str,
	target_ext: &str,
) -> Result<(String, String), String> {
	let src_abs = project_root.join(src_rel);
	let src_text = fs::read_to_string(&src_abs)
		.map_err(|e| format!("Failed reading '{}': {e}", src_abs.display()))?;
	let clean_ext = target_ext.trim().trim_start_matches('.');
	let out_text = match clean_ext {
		"sh" | "bash" | "zsh" => translate_ps1_to_sh(&src_text, app_name),
		"ps1" => translate_sh_to_ps1(&src_text, app_name),
		"s.px" => translate_script_to_spx(&src_text, app_name, src_rel),
		other => format!("# Generated .{other} counterpart from {src_rel}\n{src_text}"),
	};

	let stem_path = if src_rel.to_ascii_lowercase().ends_with(".s.px") {
		src_rel[..src_rel.len() - 5].to_string()
	} else if let Some((base, _)) = src_rel.rsplit_once('.') {
		base.to_string()
	} else {
		src_rel.to_string()
	};
	let dst_rel = format!("{stem_path}.{clean_ext}");
	let dst_abs = project_root.join(&dst_rel);
	if let Some(p) = dst_abs.parent() {
		fs::create_dir_all(p).map_err(|e| e.to_string())?;
	}
	fs::write(&dst_abs, &out_text)
		.map_err(|e| format!("Failed writing '{}': {e}", dst_abs.display()))?;
	Ok((dst_rel, out_text))
}

/// Returns the production registry file path where Studio persists its project launcher list:
/// - `$PACKX_HOME/studio_projects.json` when overridden
/// - Windows: `%LOCALAPPDATA%\PackageX\Studio\projects.json`
/// - macOS: `~/Library/Application Support/PackageX/Studio/projects.json`
/// - Linux: `$XDG_DATA_HOME/packagex/studio/projects.json` (or `~/.local/share/packagex/studio/projects.json`)
pub fn studio_store_path() -> PathBuf {
	if let Ok(custom) = std::env::var("PACKX_HOME") {
		if !custom.trim().is_empty() {
			return PathBuf::from(custom).join("studio_projects.json");
		}
	}
	#[cfg(windows)]
	{
		let local_app = std::env::var("LOCALAPPDATA")
			.map(PathBuf::from)
			.unwrap_or_else(|_| default_home_dir().join("AppData").join("Local"));
		local_app.join("PackageX").join("Studio").join("projects.json")
	}
	#[cfg(target_os = "macos")]
	{
		default_home_dir()
			.join("Library")
			.join("Application Support")
			.join("PackageX")
			.join("Studio")
			.join("projects.json")
	}
	#[cfg(all(not(windows), not(target_os = "macos")))]
	{
		let xdg = std::env::var("XDG_DATA_HOME")
			.map(PathBuf::from)
			.unwrap_or_else(|_| default_home_dir().join(".local").join("share"));
		xdg.join("packagex").join("studio").join("projects.json")
	}
}

pub fn project_meta_path(root_dir: &Path) -> PathBuf {
	root_dir.join(".packx").join("studio.json")
}

/// Loads saved projects (auto-migrating legacy `~/.packx/studio_projects.json`) and seeds `examples/hello-app`.
pub fn load_saved_projects() -> Vec<ProjectCardEntry> {
	let primary = studio_store_path();
	let legacy = default_home_dir().join(".packx").join("studio_projects.json");

	let mut items: Vec<ProjectCardEntry> = fs::read_to_string(&primary)
		.ok()
		.or_else(|| fs::read_to_string(&legacy).ok())
		.and_then(|raw| serde_json::from_str(&raw).ok())
		.unwrap_or_default();

	if items.is_empty() {
		if let Ok(cwd) = std::env::current_dir() {
			for cand in [cwd.join("examples/hello-app"), cwd.join("../examples/hello-app")] {
				if cand.is_dir() {
					if let Ok(analysis) = analyze_project(&cand) {
						items.push(card_from_analysis(&analysis));
						break;
					}
				}
			}
		}
	}
	items
}

/// Saves the Studio project list to the production Studio registry path.
pub fn save_projects(projects: &[ProjectCardEntry]) {
	let path = studio_store_path();
	if let Some(parent) = path.parent() {
		let _ = fs::create_dir_all(parent);
	}
	if let Ok(json) = serde_json::to_vec_pretty(projects) {
		let _ = fs::write(&path, json);
	}
}

/// Converts a `ProjectAnalysis` into a compact DaVinci-style Project Selector card.
pub fn card_from_analysis(analysis: &ProjectAnalysis) -> ProjectCardEntry {
	let has_px = analysis.root_dir.join("app.px").is_file()
		|| analysis
			.existing_installers
			.iter()
			.any(|e| e.provider == InstallerProviderKind::PackageX);
	let has_warning = (!has_px && analysis.existing_installers.is_empty()) || !analysis.script_gaps.is_empty();
	let stack_label = if analysis.tech_stack == TechStack::Unknown && has_px {
		"PackageX".to_string()
	} else {
		analysis.tech_stack.label().to_string()
	};
	let summary_line = format!(
		"{} cache · {} bin · {} script",
		analysis.cache_dirs.len(),
		analysis.binaries.len(),
		analysis.scripts.len()
	);
	ProjectCardEntry {
		folder_path: analysis.root_dir.clone(),
		project_name: analysis.folder_name.clone(),
		tech_stack: stack_label,
		has_px_manifest: has_px,
		has_warning,
		summary_line,
	}
}

pub fn default_extract_step(project_name: &str, source_dir: &str) -> EditableStep {
	EditableStep {
		os_scope: StepOsScope::All,
		id: "extract-app".to_string(),
		phase: "install".to_string(),
		label: format!("Installing {project_name}"),
		step_type: "extract".to_string(),
		source: source_dir.to_string(),
		target: "$instdir$".to_string(),
		entry: String::new(),
		compile_mode: String::new(),
		check_cmd: String::new(),
		min_version: String::new(),
		on_missing_url: String::new(),
		on_missing_sha256: String::new(),
		on_missing_allow_http: false,
		weight: 85,
		ui_state: "extracting_files".to_string(),
		before: String::new(),
		after: String::new(),
		generated_bin: String::new(),
	}
}

fn default_state_bindings() -> BTreeMap<String, String> {
	let mut m = BTreeMap::new();
	m.insert("password_prompt".to_string(), "PasswordPage".to_string());
	m.insert("welcome".to_string(), "WelcomePage".to_string());
	m.insert("installing_dependency".to_string(), "ProgressPage".to_string());
	m.insert("extracting_files".to_string(), "ProgressPage".to_string());
	m.insert("updating_path".to_string(), "ProgressPage".to_string());
	m.insert("finished".to_string(), "FinishPage".to_string());
	m
}

fn default_screens(project_name: &str) -> BTreeMap<String, ScreenNode> {
	let mut screens = BTreeMap::new();
	screens.insert(
		"PasswordPage".to_string(),
		ScreenNode {
			layout: "vertical".to_string(),
			padding: Some(24),
			gap: Some(12),
			children: vec![
				widget("Heading", Some("Unlock Encrypted Installer"), None, None),
				widget("PasswordInput", None, Some("Passphrase"), Some("security.password")),
				widget("Button", None, Some("Unlock"), None),
			],
		},
	);
	screens.insert(
		"WelcomePage".to_string(),
		ScreenNode {
			layout: "vertical".to_string(),
			padding: Some(24),
			gap: Some(12),
			children: vec![
				widget("Heading", Some(&format!("Install {project_name}")), None, None),
				widget("Text", Some("Atomic same-volume install with automatic rollback."), None, None),
				widget("DirectoryPicker", None, Some("Install Directory"), Some("assembly.install_dir")),
				widget("Button", None, Some("Install"), None),
			],
		},
	);
	screens.insert(
		"ProgressPage".to_string(),
		ScreenNode {
			layout: "vertical".to_string(),
			padding: Some(24),
			gap: Some(12),
			children: vec![
				widget("Heading", Some("Installing..."), None, None),
				widget("ProgressBar", None, None, Some("progress_percent")),
				widget("LogView", None, None, Some("log_lines")),
			],
		},
	);
	screens.insert(
		"FinishPage".to_string(),
		ScreenNode {
			layout: "vertical".to_string(),
			padding: Some(24),
			gap: Some(12),
			children: vec![
				widget("Heading", Some("Installation Complete"), None, None),
				widget("Text", Some("Verified and committed cleanly."), None, None),
				widget("Button", None, Some("Finish"), None),
			],
		},
	);
	screens
}

fn widget(component: &str, text: Option<&str>, label: Option<&str>, bind: Option<&str>) -> WidgetNode {
	let mut props = BTreeMap::new();
	if let Some(t) = text {
		props.insert("text".to_string(), JsonValue::String(t.to_string()));
	}
	if let Some(l) = label {
		props.insert("label".to_string(), JsonValue::String(l.to_string()));
	}
	if let Some(b) = bind {
		props.insert("bind".to_string(), JsonValue::String(b.to_string()));
	}
	WidgetNode {
		component: Some(component.to_string()),
		layout: None,
		align: None,
		gap: None,
		props,
		children: Vec::new(),
	}
}

fn update_or_remove_prop(props: &mut BTreeMap<String, JsonValue>, key: &str, val: &str) {
	if val.is_empty() {
		props.remove(key);
	} else {
		props.insert(key.to_string(), JsonValue::String(val.to_string()));
	}
}

fn split_csv(raw: &str) -> Vec<String> {
	raw.split(',')
		.map(str::trim)
		.filter(|s| !s.is_empty())
		.map(ToString::to_string)
		.collect()
}

fn escape_toml(s: &str) -> String {
	s.replace('\\', "\\\\").replace('"', "\\\"")
}

pub fn sanitize_id(raw: &str) -> String {
	raw.chars()
		.map(|c| {
			if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
				c.to_ascii_lowercase()
			} else {
				'-'
			}
		})
		.collect::<String>()
		.trim_matches('-')
		.to_string()
}

pub fn default_home_dir() -> PathBuf {
	std::env::var("HOME")
		.or_else(|_| std::env::var("USERPROFILE"))
		.map(PathBuf::from)
		.unwrap_or_else(|_| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
}

pub fn default_desktop_dir() -> PathBuf {
	default_home_dir().join("Desktop")
}

pub fn default_downloads_dir() -> PathBuf {
	default_home_dir().join("Downloads")
}

pub fn default_documents_dir() -> PathBuf {
	default_home_dir().join("Documents")
}

fn discover_roots() -> Vec<PathBuf> {
	#[cfg(windows)]
	{
		let mut roots = Vec::new();
		for letter in b'C'..=b'Z' {
			let p = PathBuf::from(format!("{}:\\", letter as char));
			if p.exists() {
				roots.push(p);
			}
		}
		if roots.is_empty() {
			roots.push(PathBuf::from("C:\\"));
		}
		roots
	}
	#[cfg(not(windows))]
	{
		vec![PathBuf::from("/")]
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn file_manager_navigates_filters_and_persists_meta() {
		let tmp = std::env::temp_dir().join(format!("px-studio-fm-{}", std::process::id()));
		let _ = fs::remove_dir_all(&tmp);
		fs::create_dir_all(tmp.join("alpha-app")).unwrap();
		fs::create_dir_all(tmp.join("beta-tool")).unwrap();
		fs::write(tmp.join("alpha-app/Cargo.toml"), "[package]\nname=\"alpha\"\n").unwrap();

		let mut fm = FileManagerState::new(tmp.clone());
		assert_eq!(fm.entries.len(), 2);
		assert_eq!(fm.entries[0].badge.as_deref(), Some("RUST"));

		fm.filter = "beta".to_string();
		fm.refresh();
		assert_eq!(fm.entries.len(), 1);
		assert_eq!(fm.entries[0].name, "beta-tool");

		fm.navigate_to(tmp.join("alpha-app"));
		assert_eq!(fm.selected_dir.file_name().unwrap().to_string_lossy(), "alpha-app");
		let _ = fs::remove_dir_all(&tmp);
	}

	#[test]
	fn ui_designer_uses_wl_animate_and_edits_screens_and_widgets() {
		let tmp = std::env::temp_dir().join(format!("px-studio-ui-{}", std::process::id()));
		let _ = fs::remove_dir_all(&tmp);
		fs::create_dir_all(&tmp).unwrap();

		let mut ui = UiDesignerState::from_project(&tmp, "DemoApp");
		ui.set_easing("EaseInOutCubic");
		ui.clock.tick(Duration::ZERO);
		ui.clock.tick(Duration::from_millis(200));
		ui.add_widget("Checkbox");
		let saved = ui.save_wizard_pxs(&tmp).unwrap();
		assert!(saved.is_file());
		let parsed = px_ui_compiler::parse_pxs_file(&saved).unwrap();
		assert_eq!(parsed.window.title, "DemoApp Setup");
		assert!(parsed.screens["WelcomePage"].children.len() >= 5);

		let _ = fs::remove_dir_all(&tmp);
	}

	#[test]
	fn download_script_step_and_generate_counterpart_work() {
		let tmp = std::env::temp_dir().join(format!("px-studio-script-{}", std::process::id()));
		let _ = fs::remove_dir_all(&tmp);
		fs::create_dir_all(&tmp).unwrap();

		let local_ps1 = tmp.join("bootstrap.ps1");
		fs::write(&local_ps1, "Write-Host \"Installing Tool\"\n").unwrap();

		let (step, bin) = download_and_build_script_step(
			&tmp,
			"DemoApp",
			"boot-step",
			&local_ps1.to_string_lossy(),
			None,
			StepOsScope::All,
			"pre",
			None,
		)
		.unwrap();
		assert_eq!(step.id, "boot-step");
		assert!(tmp.join(&bin.spx_path).is_file());
		assert!(tmp.join(&bin.binary_path).is_file());

		let (sh_rel, _) = generate_script_counterpart(&tmp, "DemoApp", "bootstrap.ps1", "sh").unwrap();
		assert_eq!(sh_rel, "bootstrap.sh");
		assert!(tmp.join("bootstrap.sh").is_file());

		let _ = fs::remove_dir_all(&tmp);
	}
}
