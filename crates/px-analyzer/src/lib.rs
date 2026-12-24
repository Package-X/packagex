//! `px-analyzer` — Deep project, Git, build-cache, binary/assembly (PE/ELF/Mach-O),
//! Electron, and existing-installer analyzer powering PackageX Studio and `packx init`.

use goblin::Object;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

/// Supported primary language/runtime stacks recognized by `px-analyzer`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TechStack {
	Rust,
	ElectronNode,
	NodeJs,
	CCpp,
	Python,
	Go,
	DotNet,
	Unknown,
}

impl TechStack {
	/// Human-readable display label for Studio cards and sidebars.
	pub fn label(&self) -> &'static str {
		match self {
			Self::Rust => "Rust",
			Self::ElectronNode => "Electron / Node.js",
			Self::NodeJs => "Node.js",
			Self::CCpp => "C / C++",
			Self::Python => "Python",
			Self::Go => "Go",
			Self::DotNet => ".NET / C#",
			Self::Unknown => "Generic / Binary",
		}
	}
}

/// Installer provider engines configurable inside PackageX Studio.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum InstallerProviderKind {
	PackageX,
	MasterPackager,
	Nsis,
	InnoSetup,
	WixToolset,
}

impl InstallerProviderKind {
	/// All supported providers in UI display order.
	pub fn all() -> &'static [Self] {
		&[
			Self::PackageX,
			Self::MasterPackager,
			Self::Nsis,
			Self::InnoSetup,
			Self::WixToolset,
		]
	}

	/// Display name shown in Studio provider tabs.
	pub fn label(&self) -> &'static str {
		match self {
			Self::PackageX => "PackageX Engine",
			Self::MasterPackager => "Master Packager",
			Self::Nsis => "NSIS",
			Self::InnoSetup => "Inno Setup",
			Self::WixToolset => "WiX Toolset",
		}
	}

	/// Primary configuration file extension associated with this provider.
	pub fn config_extension(&self) -> &'static str {
		match self {
			Self::PackageX => "px",
			Self::MasterPackager => "mpdev",
			Self::Nsis => "nsi",
			Self::InnoSetup => "iss",
			Self::WixToolset => "wxs",
		}
	}
}

/// Git repository metadata extracted directly from `.git/` without spawning `git`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GitInfo {
	pub is_git_repo: bool,
	pub branch: Option<String>,
	pub commit_short: Option<String>,
	pub remote_url: Option<String>,
}

/// Discovered build/cache directory (e.g., `target/release`, `dist`, `out`, `node_modules/.cache`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheDirInfo {
	pub relative_path: String,
	pub abs_path: PathBuf,
	pub kind: String,
	pub file_count: usize,
	pub total_bytes: u64,
	pub contains_executables: bool,
}

/// Binary/assembly inspection report derived via `goblin` PE/ELF/Mach-O parsing.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BinaryInspection {
	pub relative_path: String,
	pub abs_path: PathBuf,
	pub format: String,
	pub arch: String,
	pub subsystem: String,
	pub is_gui: bool,
	pub has_embedded_resources: bool,
	pub is_authenticode_signed: bool,
	pub ui_frameworks: Vec<String>,
	pub sample_imports: Vec<String>,
	pub size_bytes: u64,
}

/// Existing installer script or manifest detected inside the project folder.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExistingInstaller {
	pub provider: InstallerProviderKind,
	pub relative_path: String,
	pub abs_path: PathBuf,
}

/// Host availability check for each supported installer provider CLI.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderToolStatus {
	pub provider: InstallerProviderKind,
	pub available: bool,
	pub executable_hint: String,
	pub detected_path: Option<String>,
}

/// Remote or local script discovered inside the project directory.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetectedScript {
	pub relative_path: String,
	pub abs_path: PathBuf,
	pub stem: String,
	pub extension: String,
	pub language: String,
	pub target_os_hint: String,
	pub size_bytes: u64,
	pub line_count: usize,
	pub preview: String,
}

/// Real-time progress update emitted while analyzing a project folder.
#[derive(Debug, Clone)]
pub struct AnalysisProgress {
	pub stage_index: usize,
	pub total_stages: usize,
	pub percent: u32,
	pub stage_title: String,
	pub detail: String,
}

/// Complete analysis result for a project directory selected in Studio or CLI.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectAnalysis {
	pub root_dir: PathBuf,
	pub folder_name: String,
	pub project_name: String,
	pub version: String,
	pub tech_stack: TechStack,
	pub detected_frameworks: Vec<String>,
	pub git: GitInfo,
	pub cache_dirs: Vec<CacheDirInfo>,
	pub binaries: Vec<BinaryInspection>,
	#[serde(default)]
	pub scripts: Vec<DetectedScript>,
	#[serde(default)]
	pub script_gaps: Vec<String>,
	pub existing_installers: Vec<ExistingInstaller>,
	pub provider_tools: Vec<ProviderToolStatus>,
	pub recommended_source_dir: String,
	pub recommended_exe: Option<String>,
	pub has_ui_code: bool,
	pub notes: Vec<String>,
}

/// Strips Windows `\\?\` UNC verbatim prefix returned by `fs::canonicalize` for clean display.
pub fn normalize_display_path(path: PathBuf) -> PathBuf {
	#[cfg(windows)]
	{
		let s = path.to_string_lossy();
		if let Some(stripped) = s.strip_prefix(r"\\?\UNC\") {
			return PathBuf::from(format!(r"\\{stripped}"));
		}
		if let Some(stripped) = s.strip_prefix(r"\\?\") {
			return PathBuf::from(stripped);
		}
	}
	path
}

/// Analyzes a project folder for Git metadata, languages, build/cache folders,
/// compiled PE/ELF/Mach-O binaries + UI imports, scripts, and existing installer definitions.
pub fn analyze_project(root_dir: &Path) -> Result<ProjectAnalysis, String> {
	analyze_project_with_progress(root_dir, |_| {})
}

/// Runs project analysis step-by-step while reporting stage progress to the Analyzing window.
pub fn analyze_project_with_progress<F: FnMut(AnalysisProgress)>(
	root_dir: &Path,
	mut on_progress: F,
) -> Result<ProjectAnalysis, String> {
	if !root_dir.is_dir() {
		return Err(format!("Project path '{}' is not a directory", root_dir.display()));
	}
	let canonical = normalize_display_path(
		fs::canonicalize(root_dir).unwrap_or_else(|_| root_dir.to_path_buf()),
	);
	let folder_name = canonical
		.file_name()
		.map(|n| n.to_string_lossy().to_string())
		.filter(|s| !s.is_empty())
		.unwrap_or_else(|| "Untitled Project".to_string());

	let total_stages = 6;

	on_progress(AnalysisProgress {
		stage_index: 1,
		total_stages,
		percent: 15,
		stage_title: "Inspecting Git repository".to_string(),
		detail: format!("Checking .git/ metadata in {}", canonical.display()),
	});
	let git = inspect_git_dir(&canonical);

	on_progress(AnalysisProgress {
		stage_index: 2,
		total_stages,
		percent: 32,
		stage_title: "Detecting language stack & frameworks".to_string(),
		detail: "Reading Cargo.toml, package.json, CMakeLists, .csproj, go.mod...".to_string(),
	});
	let (tech_stack, mut project_name, version, mut frameworks, mut notes) =
		detect_stack_and_metadata(&canonical, &folder_name);

	if project_name.trim().is_empty() {
		project_name = folder_name.clone();
	}

	on_progress(AnalysisProgress {
		stage_index: 3,
		total_stages,
		percent: 50,
		stage_title: "Scanning build & cache directories".to_string(),
		detail: "Checking target/, dist/, build/, out/, .next/, resources/...".to_string(),
	});
	let mut cache_dirs = scan_cache_directories(&canonical);

	on_progress(AnalysisProgress {
		stage_index: 4,
		total_stages,
		percent: 72,
		stage_title: "Inspecting compiled binaries (goblin PE/ELF/Mach-O)".to_string(),
		detail: format!("Inspecting binaries across {} cache dir(s)...", cache_dirs.len()),
	});
	let binaries = scan_and_inspect_binaries(&canonical, &cache_dirs);

	// Mark cache directories that contain discovered executable binaries.
	for cache in &mut cache_dirs {
		let prefix = if cache.relative_path == "." {
			String::new()
		} else {
			format!("{}/", cache.relative_path)
		};
		cache.contains_executables = binaries.iter().any(|b| {
			b.relative_path.starts_with(&prefix)
				&& (b.format.starts_with("PE") || b.format.starts_with("ELF") || b.format.starts_with("Mach-O"))
		});
	}

	let has_ui_code = binaries.iter().any(|b| b.is_gui || !b.ui_frameworks.is_empty())
		|| frameworks.iter().any(|f| {
			matches!(
				f.as_str(),
				"Electron" | "Tauri" | "WinLook" | "GPUI" | "egui" | "React" | "Next.js" | "Qt" | "GTK"
			)
		});

	for b in &binaries {
		for ui in &b.ui_frameworks {
			if !frameworks.contains(ui) {
				frameworks.push(ui.clone());
			}
		}
	}

	on_progress(AnalysisProgress {
		stage_index: 5,
		total_stages,
		percent: 88,
		stage_title: "Scanning project scripts & OS script parity".to_string(),
		detail: "Looking for .s.px, .ps1, .sh, .bat, .cmd, .py scripts...".to_string(),
	});
	let (scripts, script_gaps) = scan_project_scripts(&canonical);

	on_progress(AnalysisProgress {
		stage_index: 6,
		total_stages,
		percent: 100,
		stage_title: "Detecting installer configs & host provider tools".to_string(),
		detail: "Scanning .px, .nsi, .iss, .wxs, .mpdev and local SDK/CLI tools...".to_string(),
	});
	let existing_installers = detect_existing_installers(&canonical);
	let provider_tools = detect_provider_tools();

	// Pick the best default payload source dir and entry executable for `.px` scaffolding.
	let recommended_exe = binaries
		.iter()
		.find(|b| !b.relative_path.to_lowercase().ends_with(".dll") && !b.relative_path.to_lowercase().ends_with(".so"))
		.map(|b| b.relative_path.clone());

	let recommended_source_dir = if let Some(cache) = cache_dirs
		.iter()
		.find(|c| c.contains_executables && c.kind != "node-cache")
	{
		format!("./{}/**", cache.relative_path)
	} else if let Some(cache) = cache_dirs.iter().find(|c| c.kind == "build-output" && c.file_count > 0) {
		format!("./{}/**", cache.relative_path)
	} else {
		"./dist/**".to_string()
	};

	if cache_dirs.is_empty() {
		notes.push("No existing build or cache directory found yet; defaulted payload source to ./dist/**.".to_string());
	}
	if binaries.is_empty() {
		notes.push("No compiled PE/ELF/Mach-O binaries discovered yet; build your project first to enable binary UI analysis.".to_string());
	}
	if existing_installers.is_empty() {
		notes.push("No existing installer config (.px, .nsi, .iss, .wxs, .mpdev) detected yet.".to_string());
	}
	for gap in &script_gaps {
		notes.push(gap.clone());
	}

	Ok(ProjectAnalysis {
		root_dir: canonical,
		folder_name,
		project_name,
		version,
		tech_stack,
		detected_frameworks: frameworks,
		git,
		cache_dirs,
		binaries,
		scripts,
		script_gaps,
		existing_installers,
		provider_tools,
		recommended_source_dir,
		recommended_exe,
		has_ui_code,
		notes,
	})
}

/// Reads `.git/HEAD` and `.git/config` directly so Git analysis works without spawning `git`.
pub fn inspect_git_dir(root: &Path) -> GitInfo {
	let git_dir = root.join(".git");
	if !git_dir.exists() {
		return GitInfo::default();
	}

	let mut info = GitInfo {
		is_git_repo: true,
		branch: None,
		commit_short: None,
		remote_url: None,
	};

	if let Ok(head_raw) = fs::read_to_string(git_dir.join("HEAD")) {
		let head = head_raw.trim();
		if let Some(ref_path) = head.strip_prefix("ref:") {
			let ref_clean = ref_path.trim();
			if let Some(branch) = ref_clean.strip_prefix("refs/heads/") {
				info.branch = Some(branch.to_string());
			} else {
				info.branch = Some(ref_clean.to_string());
			}
			let loose_ref = git_dir.join(ref_clean);
			if let Ok(sha) = fs::read_to_string(&loose_ref) {
				let s = sha.trim();
				if s.len() >= 8 {
					info.commit_short = Some(s[..8].to_string());
				}
			} else if let Ok(packed) = fs::read_to_string(git_dir.join("packed-refs")) {
				for line in packed.lines() {
					if line.starts_with('#') || line.starts_with('^') {
						continue;
					}
					let mut parts = line.split_whitespace();
					if let (Some(sha), Some(rname)) = (parts.next(), parts.next()) {
						if rname == ref_clean && sha.len() >= 8 {
							info.commit_short = Some(sha[..8].to_string());
							break;
						}
					}
				}
			}
		} else if head.len() >= 8 {
			info.commit_short = Some(head[..8].to_string());
			info.branch = Some("HEAD (detached)".to_string());
		}
	}

	if let Ok(cfg) = fs::read_to_string(git_dir.join("config")) {
		let mut in_origin = false;
		for line in cfg.lines() {
			let trimmed = line.trim();
			if trimmed.starts_with('[') {
				in_origin = trimmed.eq_ignore_ascii_case("[remote \"origin\"]");
				continue;
			}
			if in_origin {
				if let Some(rest) = trimmed.strip_prefix("url") {
					if let Some(val) = rest.trim().strip_prefix('=') {
						info.remote_url = Some(val.trim().to_string());
						break;
					}
				}
			}
		}
	}

	info
}

fn detect_stack_and_metadata(
	root: &Path,
	fallback_name: &str,
) -> (TechStack, String, String, Vec<String>, Vec<String>) {
	let mut frameworks = Vec::new();
	let mut notes = Vec::new();

	// 1. Rust (`Cargo.toml`)
	if root.join("Cargo.toml").is_file() {
		let raw = fs::read_to_string(root.join("Cargo.toml")).unwrap_or_default();
		let parsed: toml::Value = toml::from_str(&raw).unwrap_or(toml::Value::Table(Default::default()));
		let pkg = parsed.get("package").and_then(|v| v.as_table());
		let name = pkg
			.and_then(|t| t.get("name"))
			.and_then(|v| v.as_str())
			.unwrap_or(fallback_name)
			.to_string();
		let version = pkg
			.and_then(|t| t.get("version"))
			.and_then(|v| v.as_str())
			.unwrap_or("0.1.0")
			.to_string();

		if raw.contains("gpui") {
			frameworks.push("GPUI".to_string());
		}
		if raw.contains("wl_ui") || raw.contains("wl_animate") {
			frameworks.push("WinLook".to_string());
		}
		if raw.contains("egui") || raw.contains("eframe") {
			frameworks.push("egui".to_string());
		}
		if raw.contains("tauri") {
			frameworks.push("Tauri".to_string());
		}
		if parsed.get("workspace").is_some() && pkg.is_none() {
			notes.push("Detected Cargo workspace root.".to_string());
		}
		return (TechStack::Rust, name, version, frameworks, notes);
	}

	// 2. Node.js / Electron (`package.json`)
	if root.join("package.json").is_file() {
		let raw = fs::read_to_string(root.join("package.json")).unwrap_or_default();
		let val: serde_json::Value = serde_json::from_str(&raw).unwrap_or_default();
		let name = val
			.get("name")
			.and_then(|v| v.as_str())
			.unwrap_or(fallback_name)
			.to_string();
		let version = val
			.get("version")
			.and_then(|v| v.as_str())
			.unwrap_or("1.0.0")
			.to_string();

		let lower = raw.to_lowercase();
		let is_electron = lower.contains("\"electron\"")
			|| lower.contains("electron-builder")
			|| lower.contains("electron-forge")
			|| root.join("electron-builder.yml").is_file()
			|| root.join("forge.config.js").is_file()
			|| root.join("forge.config.ts").is_file();

		if is_electron {
			frameworks.push("Electron".to_string());
		}
		if lower.contains("\"next\"") {
			frameworks.push("Next.js".to_string());
		}
		if lower.contains("\"react\"") {
			frameworks.push("React".to_string());
		}
		if lower.contains("\"vite\"") {
			frameworks.push("Vite".to_string());
		}
		if lower.contains("@tauri-apps") {
			frameworks.push("Tauri".to_string());
		}

		let stack = if is_electron {
			TechStack::ElectronNode
		} else {
			TechStack::NodeJs
		};
		return (stack, name, version, frameworks, notes);
	}

	// 3. C / C++ (`CMakeLists.txt`, `meson.build`, `Makefile`, `*.sln`, `*.vcxproj`)
	let has_cmake = root.join("CMakeLists.txt").is_file();
	let has_meson = root.join("meson.build").is_file();
	let has_makefile = root.join("Makefile").is_file() || root.join("makefile").is_file();
	let has_msvc = has_extension_in_root(root, &["sln", "vcxproj"]);
	if has_cmake || has_meson || has_makefile || has_msvc {
		if has_cmake {
			frameworks.push("CMake".to_string());
		}
		if has_meson {
			frameworks.push("Meson".to_string());
		}
		if has_msvc {
			frameworks.push("MSVC / MSBuild".to_string());
		}
		if has_makefile {
			frameworks.push("Make".to_string());
		}
		return (
			TechStack::CCpp,
			fallback_name.to_string(),
			"1.0.0".to_string(),
			frameworks,
			notes,
		);
	}

	// 4. .NET (`*.csproj`)
	if has_extension_in_root(root, &["csproj"]) {
		frameworks.push(".NET".to_string());
		return (
			TechStack::DotNet,
			fallback_name.to_string(),
			"1.0.0".to_string(),
			frameworks,
			notes,
		);
	}

	// 5. Python (`pyproject.toml` / `setup.py`)
	if root.join("pyproject.toml").is_file() || root.join("setup.py").is_file() {
		frameworks.push("Python".to_string());
		return (
			TechStack::Python,
			fallback_name.to_string(),
			"0.1.0".to_string(),
			frameworks,
			notes,
		);
	}

	// 6. Go (`go.mod`)
	if root.join("go.mod").is_file() {
		frameworks.push("Go".to_string());
		return (
			TechStack::Go,
			fallback_name.to_string(),
			"0.1.0".to_string(),
			frameworks,
			notes,
		);
	}

	(
		TechStack::Unknown,
		fallback_name.to_string(),
		"1.0.0".to_string(),
		frameworks,
		notes,
	)
}

fn has_extension_in_root(root: &Path, exts: &[&str]) -> bool {
	let Ok(entries) = fs::read_dir(root) else {
		return false;
	};
	for entry in entries.flatten() {
		if let Some(ext) = entry.path().extension().and_then(|e| e.to_str()) {
			if exts.iter().any(|cand| cand.eq_ignore_ascii_case(ext)) {
				return true;
			}
		}
	}
	false
}

/// Scans well-known build and cache directories inside the selected project root.
pub fn scan_cache_directories(root: &Path) -> Vec<CacheDirInfo> {
	let candidates: &[(&str, &str)] = &[
		("target/release", "rust-release-cache"),
		("target/debug", "rust-debug-cache"),
		("dist", "build-output"),
		("out", "build-output"),
		("build", "build-output"),
		("release", "build-output"),
		(".next", "nextjs-cache"),
		("cmake-build-release", "cmake-cache"),
		("cmake-build-debug", "cmake-cache"),
		("bin/Release", "dotnet-release-cache"),
		("bin/Debug", "dotnet-debug-cache"),
		("node_modules/.cache", "node-cache"),
		("resources", "electron-resources"),
	];

	let mut found = Vec::new();
	for (rel, kind) in candidates {
		let abs = root.join(rel);
		if abs.is_dir() {
			let (file_count, total_bytes) = summarize_dir_Bounded(&abs, 2000);
			found.push(CacheDirInfo {
				relative_path: (*rel).to_string(),
				abs_path: abs,
				kind: (*kind).to_string(),
				file_count,
				total_bytes,
				contains_executables: false,
			});
		}
	}
	found
}

#[allow(non_snake_case)]
fn summarize_dir_Bounded(dir: &Path, max_files: usize) -> (usize, u64) {
	let mut count = 0usize;
	let mut bytes = 0u64;
	for entry in WalkDir::new(dir).max_depth(4).into_iter().filter_map(Result::ok) {
		if entry.file_type().is_file() {
			count += 1;
			bytes = bytes.saturating_add(entry.metadata().map(|m| m.len()).unwrap_or(0));
			if count >= max_files {
				break;
			}
		}
	}
	(count, bytes)
}

/// Scans build/cache dirs (and top-level project files) for compiled binaries and inspects them via `goblin`.
pub fn scan_and_inspect_binaries(root: &Path, cache_dirs: &[CacheDirInfo]) -> Vec<BinaryInspection> {
	let mut search_roots: Vec<PathBuf> = vec![root.to_path_buf()];
	for c in cache_dirs {
		if c.kind != "node-cache" && c.kind != "nextjs-cache" {
			search_roots.push(c.abs_path.clone());
		}
	}

	let mut seen = BTreeSet::new();
	let mut results = Vec::new();

	for sr in search_roots {
		let max_depth = if sr == root { 1 } else { 2 };
		for entry in WalkDir::new(&sr).max_depth(max_depth).into_iter().filter_map(Result::ok) {
			if !entry.file_type().is_file() {
				continue;
			}
			let path = entry.path().to_path_buf();
			if !seen.insert(path.clone()) {
				continue;
			}

			// Skip obvious text/source files before reading bytes.
			let ext = path
				.extension()
				.and_then(|e| e.to_str())
				.map(|s| s.to_ascii_lowercase())
				.unwrap_or_default();
			if matches!(
				ext.as_str(),
				"rs" | "toml" | "json" | "md" | "txt" | "js" | "ts" | "tsx" | "jsx" | "css" | "html"
					| "py" | "c" | "cpp" | "h" | "hpp" | "lock" | "yml" | "yaml" | "png" | "svg"
					| "pdb" | "d" | "rlib" | "rmeta" | "px" | "pxs" | "nsi" | "iss" | "wxs"
			) {
				continue;
			}

			let Ok(meta) = entry.metadata() else { continue };
			if meta.len() < 64 || meta.len() > 256 * 1024 * 1024 {
				continue;
			}

			if let Some(insp) = inspect_binary_file(root, &path, meta.len()) {
				results.push(insp);
				if results.len() >= 24 {
					return results;
				}
			}
		}
	}

	results
}

/// Inspects a single binary file with `goblin` to determine format, subsystem, UI imports, and resources.
pub fn inspect_binary_file(root: &Path, path: &Path, size_bytes: u64) -> Option<BinaryInspection> {
	let bytes = fs::read(path).ok()?;
	let obj = Object::parse(&bytes).ok()?;
	let rel = path
		.strip_prefix(root)
		.unwrap_or(path)
		.to_string_lossy()
		.replace('\\', "/");

	match obj {
		Object::PE(pe) => {
			let arch = match pe.header.coff_header.machine {
				0x8664 => "x86_64",
				0xaa64 => "aarch64",
				0x014c => "x86",
				_ => "pe-unknown",
			}
			.to_string();

			let mut subsystem_code = 0u16;
			let mut has_cert = false;
			if let Some(opt) = pe.header.optional_header {
				subsystem_code = opt.windows_fields.subsystem;
				if let Some(cert) = opt.data_directories.get_certificate_table() {
					has_cert = cert.virtual_address > 0 && cert.size > 0;
				}
			}
			let subsystem = match subsystem_code {
				2 => "WINDOWS_GUI",
				3 => "WINDOWS_CUI",
				10 => "EFI_APPLICATION",
				_ => "UNKNOWN",
			}
			.to_string();

			let has_rsrc = pe.sections.iter().any(|s| s.name().unwrap_or("") == ".rsrc");
			let mut ui_frameworks = Vec::new();
			let mut sample_imports = Vec::new();
			for imp in &pe.imports {
				let dll = imp.dll.to_string();
				if sample_imports.len() < 12 && !sample_imports.contains(&dll) {
					sample_imports.push(dll.clone());
				}
				classify_ui_library(&dll, &mut ui_frameworks);
			}

			let is_gui = subsystem_code == 2 || !ui_frameworks.is_empty();
			Some(BinaryInspection {
				relative_path: rel,
				abs_path: path.to_path_buf(),
				format: if pe.is_lib { "PE DLL".to_string() } else { "PE Executable (.exe)".to_string() },
				arch,
				subsystem,
				is_gui,
				has_embedded_resources: has_rsrc,
				is_authenticode_signed: has_cert,
				ui_frameworks,
				sample_imports,
				size_bytes,
			})
		}
		Object::Elf(elf) => {
			let arch = match elf.header.e_machine {
				62 => "x86_64",
				183 => "aarch64",
				3 => "x86",
				_ => "elf-unknown",
			}
			.to_string();
			let mut ui_frameworks = Vec::new();
			let mut sample_imports = Vec::new();
			for lib in &elf.libraries {
				let name = (*lib).to_string();
				if sample_imports.len() < 12 {
					sample_imports.push(name.clone());
				}
				classify_ui_library(&name, &mut ui_frameworks);
			}
			let is_gui = !ui_frameworks.is_empty();
			Some(BinaryInspection {
				relative_path: rel,
				abs_path: path.to_path_buf(),
				format: if elf.is_lib { "ELF Shared Library".to_string() } else { "ELF Executable".to_string() },
				arch,
				subsystem: if is_gui { "DESKTOP_GUI".to_string() } else { "POSIX_CLI".to_string() },
				is_gui,
				has_embedded_resources: false,
				is_authenticode_signed: false,
				ui_frameworks,
				sample_imports,
				size_bytes,
			})
		}
		Object::Mach(goblin::mach::Mach::Binary(macho)) => {
			let mut ui_frameworks = Vec::new();
			let mut sample_imports = Vec::new();
			for lib in &macho.libs {
				let name = (*lib).to_string();
				if sample_imports.len() < 12 {
					sample_imports.push(name.clone());
				}
				classify_ui_library(&name, &mut ui_frameworks);
			}
			let is_gui = !ui_frameworks.is_empty();
			Some(BinaryInspection {
				relative_path: rel,
				abs_path: path.to_path_buf(),
				format: "Mach-O Binary".to_string(),
				arch: format!("{:?}", macho.header.cputype),
				subsystem: if is_gui { "MACOS_APPKIT".to_string() } else { "MACOS_CLI".to_string() },
				is_gui,
				has_embedded_resources: false,
				is_authenticode_signed: false,
				ui_frameworks,
				sample_imports,
				size_bytes,
			})
		}
		_ => None,
	}
}

fn classify_ui_library(lib_name: &str, out: &mut Vec<String>) {
	let low = lib_name.to_ascii_lowercase();
	let mut push_unique = |label: &str| {
		if !out.iter().any(|x| x == label) {
			out.push(label.to_string());
		}
	};
	if low.contains("webview2") {
		push_unique("WebView2 / Tauri");
	}
	if low.contains("libcef") || low.contains("electron") || low.contains("node.dll") {
		push_unique("Electron / Chromium");
	}
	if low.contains("d3d11") || low.contains("d3d12") || low.contains("dxgi") || low.contains("dwrite") {
		push_unique("DirectX / GPUI");
	}
	if low.contains("user32") || low.contains("gdi32") || low.contains("dwmapi") || low.contains("comctl32") {
		push_unique("Win32 GUI");
	}
	if low.contains("qt5") || low.contains("qt6") {
		push_unique("Qt");
	}
	if low.contains("libgtk") || low.contains("libgdk") {
		push_unique("GTK");
	}
	if low.contains("libwayland") || low.contains("libx11") || low.contains("libxcb") {
		push_unique("Wayland / X11");
	}
	if low.contains("appkit") || low.contains("cocoa") {
		push_unique("AppKit");
	}
}

/// Detects existing installer scripts/configs inside the project folder.
pub fn detect_existing_installers(root: &Path) -> Vec<ExistingInstaller> {
	let mut found = Vec::new();
	for entry in WalkDir::new(root)
		.max_depth(3)
		.into_iter()
		.filter_entry(|e| {
			let n = e.file_name().to_string_lossy();
			!matches!(n.as_ref(), ".git" | "target" | "node_modules" | ".px-build")
		})
		.filter_map(Result::ok)
	{
		if !entry.file_type().is_file() {
			continue;
		}
		let path = entry.path();
		let ext = path
			.extension()
			.and_then(|e| e.to_str())
			.map(|s| s.to_ascii_lowercase())
			.unwrap_or_default();
		let provider = match ext.as_str() {
			"px" => Some(InstallerProviderKind::PackageX),
			"nsi" | "nsh" => Some(InstallerProviderKind::Nsis),
			"iss" => Some(InstallerProviderKind::InnoSetup),
			"wxs" | "wixproj" => Some(InstallerProviderKind::WixToolset),
			"mpdev" | "mpproj" => Some(InstallerProviderKind::MasterPackager),
			_ => None,
		};
		if let Some(prov) = provider {
			let rel = path
				.strip_prefix(root)
				.unwrap_or(path)
				.to_string_lossy()
				.replace('\\', "/");
			found.push(ExistingInstaller {
				provider: prov,
				relative_path: rel,
				abs_path: path.to_path_buf(),
			});
		}
	}
	found
}

/// Probes `$PATH` and standard Windows install locations for external installer providers.
pub fn detect_provider_tools() -> Vec<ProviderToolStatus> {
	vec![
		ProviderToolStatus {
			provider: InstallerProviderKind::PackageX,
			available: true,
			executable_hint: "packx".to_string(),
			detected_path: std::env::current_exe().ok().map(|p| p.display().to_string()),
		},
		probe_tool(
			InstallerProviderKind::MasterPackager,
			&["masterpackager", "MasterPackager.exe", "mpdev"],
			&[
				r"C:\Program Files\Master Packager\Master Packager.exe",
				r"C:\Program Files (x86)\Master Packager\Master Packager.exe",
			],
		),
		probe_tool(
			InstallerProviderKind::Nsis,
			&["makensis", "makensis.exe"],
			&[
				r"C:\Program Files (x86)\NSIS\makensis.exe",
				r"C:\Program Files\NSIS\makensis.exe",
			],
		),
		probe_tool(
			InstallerProviderKind::InnoSetup,
			&["iscc", "ISCC.exe"],
			&[
				r"C:\Program Files (x86)\Inno Setup 6\ISCC.exe",
				r"C:\Program Files\Inno Setup 6\ISCC.exe",
			],
		),
		probe_tool(
			InstallerProviderKind::WixToolset,
			&["wix", "wix.exe", "candle.exe"],
			&[r"C:\Program Files\WiX Toolset v4\bin\wix.exe"],
		),
	]
}

fn probe_tool(
	provider: InstallerProviderKind,
	path_names: &[&str],
	fallback_paths: &[&str],
) -> ProviderToolStatus {
	if let Ok(path_var) = std::env::var("PATH") {
		let sep = if cfg!(windows) { ';' } else { ':' };
		for dir in path_var.split(sep) {
			for name in path_names {
				let cand = Path::new(dir).join(name);
				if cand.is_file() {
					return ProviderToolStatus {
						provider,
						available: true,
						executable_hint: (*name).to_string(),
						detected_path: Some(cand.display().to_string()),
					};
				}
			}
		}
	}
	for fb in fallback_paths {
		let p = Path::new(fb);
		if p.is_file() {
			return ProviderToolStatus {
				provider,
				available: true,
				executable_hint: p
					.file_name()
					.map(|n| n.to_string_lossy().to_string())
					.unwrap_or_else(|| provider.label().to_string()),
				detected_path: Some(fb.to_string()),
			};
		}
	}
	ProviderToolStatus {
		provider,
		available: false,
		executable_hint: path_names[0].to_string(),
		detected_path: None,
	}
}

/// Generates or updates an installer configuration file for the chosen provider based on
/// the deep `ProjectAnalysis` results (e.g., `app.px` + `wizard.pxs`, `.nsi`, `.iss`, `.wxs`, `.mpdev`).
pub fn scaffold_provider_config(
	analysis: &ProjectAnalysis,
	provider: InstallerProviderKind,
) -> Result<Vec<PathBuf>, String> {
	let slug = analysis.project_name.to_lowercase().replace(' ', "-");
	match provider {
		InstallerProviderKind::PackageX => {
			let template = if analysis.has_ui_code {
				"desktop-app"
			} else {
				"cli-path-app"
			};
			let app_exe_line = analysis
				.recommended_exe
				.as_deref()
				.map(|e| format!("app_exe = \"{e}\"\n"))
				.unwrap_or_default();
			let px_content = format!(
				"[package]\n\
				name = \"{}\"\n\
				version = \"{}\"\n\
				engine = \"2.4\"\n\
				publisher = \"PackageX Developer\"\n\
				app_id = \"com.packagex.{slug}\"\n\
				template = \"{template}\"\n\
				scope = \"user\"\n\
				elevate = false\n\
				targets = [\"exe\", \"msi\"]\n\
				{app_exe_line}\n\
				[assembly]\n\
				install_dir = \"$appdata$/local/{slug}/*\"\n\
				allow_user_dir_override = true\n\
				reproducible = true\n\
				generate_sbom = \"cyclonedx\"\n\n\
				[[assembly.steps]]\n\
				id = \"extract-app\"\n\
				phase = \"install\"\n\
				label = \"Installing {}\"\n\
				type = \"extract\"\n\
				source = \"{}\"\n\
				target = \"$instdir$\"\n\
				weight = 100\n\
				ui_state = \"extracting_files\"\n\n\
				[ui]\n\
				mode = \"schema\"\n\
				entry = \"./wizard.pxs\"\n\
				theme = \"winlook.dark\"\n\
				winlook_backend = \"win10\"\n",
				analysis.project_name,
				analysis.version,
				analysis.project_name,
				analysis.recommended_source_dir,
			);
			let px_path = analysis.root_dir.join("app.px");
			let pxs_path = analysis.root_dir.join("wizard.pxs");
			fs::write(&px_path, px_content).map_err(|e| e.to_string())?;
			if !pxs_path.exists() {
				fs::write(&pxs_path, include_str!("../../../plan/examples/wizard.pxs"))
					.map_err(|e| e.to_string())?;
			}
			Ok(vec![px_path, pxs_path])
		}
		InstallerProviderKind::Nsis => {
			let nsi_path = analysis.root_dir.join(format!("{slug}.nsi"));
			let nsi = format!(
				"; Generated by PackageX Studio\n\
				Name \"{}\"\n\
				OutFile \"{slug}-{}-setup.exe\"\n\
				InstallDir \"$LOCALAPPDATA\\{slug}\"\n\
				RequestExecutionLevel user\n\n\
				Section \"Install\"\n\
				\tSetOutPath \"$INSTDIR\"\n\
				\tFile /r \"{}\"\n\
				SectionEnd\n",
				analysis.project_name,
				analysis.version,
				analysis.recommended_source_dir.trim_end_matches("/**").replace("./", ""),
			);
			fs::write(&nsi_path, nsi).map_err(|e| e.to_string())?;
			Ok(vec![nsi_path])
		}
		InstallerProviderKind::InnoSetup => {
			let iss_path = analysis.root_dir.join(format!("{slug}.iss"));
			let iss = format!(
				"; Generated by PackageX Studio\n\
				[Setup]\n\
				AppName={}\n\
				AppVersion={}\n\
				DefaultDirName={{localappdata}}\\{slug}\n\
				OutputBaseFilename={slug}-{}-setup\n\
				PrivilegesRequired=lowest\n",
				analysis.project_name,
				analysis.version,
				analysis.version,
			);
			fs::write(&iss_path, iss).map_err(|e| e.to_string())?;
			Ok(vec![iss_path])
		}
		InstallerProviderKind::WixToolset => {
			let wxs_path = analysis.root_dir.join(format!("{slug}.wxs"));
			let wxs = format!(
				"<Wix xmlns=\"http://wixtoolset.org/schemas/v4/wxs\">\n\
				\t<Package Name=\"{}\" Version=\"{}\" Manufacturer=\"PackageX Developer\" UpgradeCode=\"00000000-0000-0000-0000-000000000000\">\n\
				\t\t<StandardDirectory Id=\"LocalAppDataFolder\">\n\
				\t\t\t<Directory Id=\"INSTALLFOLDER\" Name=\"{slug}\" />\n\
				\t\t</StandardDirectory>\n\
				\t</Package>\n\
				</Wix>\n",
				analysis.project_name, analysis.version,
			);
			fs::write(&wxs_path, wxs).map_err(|e| e.to_string())?;
			Ok(vec![wxs_path])
		}
		InstallerProviderKind::MasterPackager => {
			let mp_path = analysis.root_dir.join(format!("{slug}.mpdev.json"));
			let mp = serde_json::json!({
				"schema": "master-packager-project",
				"name": analysis.project_name,
				"version": analysis.version,
				"source_dir": analysis.recommended_source_dir,
				"recommended_exe": analysis.recommended_exe,
				"scope": "per-user",
			});
			fs::write(&mp_path, serde_json::to_vec_pretty(&mp).unwrap_or_default())
				.map_err(|e| e.to_string())?;
			Ok(vec![mp_path])
		}
	}
}

/// Scans project directory for installer/hook/setup scripts (`.s.px`, `.ps1`, `.sh`, `.bat`, `.py`, etc.)
/// and identifies cross-OS coverage gaps (e.g., Windows `.ps1` without a Linux/macOS `.sh` counterpart).
pub fn scan_project_scripts(root: &Path) -> (Vec<DetectedScript>, Vec<String>) {
	let mut scripts = Vec::new();
	for entry in WalkDir::new(root)
		.max_depth(4)
		.into_iter()
		.filter_entry(|e| {
			let n = e.file_name().to_string_lossy();
			!matches!(
				n.as_ref(),
				".git" | "target" | "node_modules" | ".px-build" | "dist-installers"
			)
		})
		.filter_map(Result::ok)
	{
		if !entry.file_type().is_file() {
			continue;
		}
		let path = entry.path();
		let fname = entry.file_name().to_string_lossy().to_string();
		let lower = fname.to_ascii_lowercase();

		let (ext, language, os_hint) = if lower.ends_with(".s.px") {
			("s.px", "PackageX WASM Hook", "cross-os")
		} else {
			let e = path
				.extension()
				.and_then(|x| x.to_str())
				.map(|s| s.to_ascii_lowercase())
				.unwrap_or_default();
			match e.as_str() {
				"ps1" => ("ps1", "PowerShell", "windows"),
				"psm1" => ("psm1", "PowerShell Module", "windows"),
				"bat" | "cmd" => ("bat", "Windows Batch", "windows"),
				"sh" | "bash" => ("sh", "POSIX Shell", "linux/macos"),
				"zsh" => ("zsh", "Zsh Shell", "macos/linux"),
				"command" => ("command", "macOS Command", "macos"),
				"py" => ("py", "Python", "cross-os"),
				"lua" => ("lua", "Lua", "cross-os"),
				"rb" => ("rb", "Ruby", "cross-os"),
				_ => continue,
			}
		};

		let stem = if ext == "s.px" {
			fname.strip_suffix(".s.px").unwrap_or(&fname).to_string()
		} else {
			path.file_stem()
				.map(|s| s.to_string_lossy().to_string())
				.unwrap_or_else(|| fname.clone())
		};

		let rel = path
			.strip_prefix(root)
			.unwrap_or(path)
			.to_string_lossy()
			.replace('\\', "/");
		let raw = fs::read_to_string(path).unwrap_or_default();
		let size_bytes = fs::metadata(path).map(|m| m.len()).unwrap_or(raw.len() as u64);
		let line_count = raw.lines().count();
		let preview = raw
			.lines()
			.take(6)
			.collect::<Vec<_>>()
			.join("\n");

		scripts.push(DetectedScript {
			relative_path: rel,
			abs_path: path.to_path_buf(),
			stem,
			extension: ext.to_string(),
			language: language.to_string(),
			target_os_hint: os_hint.to_string(),
			size_bytes,
			line_count,
			preview,
		});
	}

	scripts.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));

	// Flag cross-OS gaps when a Windows-only script (e.g. `.ps1`) has no `.sh` or `.s.px` counterpart.
	let mut gaps = Vec::new();
	let has_any_sh = scripts
		.iter()
		.any(|s| matches!(s.extension.as_str(), "sh" | "zsh" | "s.px"));
	let has_any_win = scripts
		.iter()
		.any(|s| matches!(s.extension.as_str(), "ps1" | "bat" | "s.px"));

	for sc in &scripts {
		if matches!(sc.extension.as_str(), "ps1" | "bat") && !has_any_sh {
			gaps.push(format!(
				"Script '{}' targets Windows only — configure/generate a '.sh' counterpart for Linux/macOS or convert to '.s.px' (WASM).",
				sc.relative_path
			));
		} else if matches!(sc.extension.as_str(), "sh" | "zsh") && !has_any_win {
			gaps.push(format!(
				"Script '{}' targets Linux/macOS only — configure/generate a '.ps1' counterpart for Windows or convert to '.s.px' (WASM).",
				sc.relative_path
			));
		}
	}

	(scripts, gaps)
}

/// Converts a Windows `.ps1` script into a POSIX `.sh` counterpart for Linux/macOS packaging.
pub fn translate_ps1_to_sh(ps1_src: &str, app_name: &str) -> String {
	let mut out = String::from("#!/usr/bin/env sh\n");
	out.push_str(&format!("# Auto-generated by PackageX Studio for {app_name}\n"));
	out.push_str("set -eu\n\n");

	for line in ps1_src.lines() {
		let t = line.trim();
		if t.is_empty() {
			out.push('\n');
			continue;
		}
		if t.starts_with('#') {
			out.push_str(t);
			out.push('\n');
			continue;
		}
		let low = t.to_ascii_lowercase();
		if let Some(rest) = t.strip_prefix("Write-Host").or_else(|| t.strip_prefix("Write-Output")) {
			let msg = rest.trim().trim_matches('"').trim_matches('\'');
			out.push_str(&format!("echo \"{msg}\"\n"));
		} else if low.contains("new-item") && low.contains("directory") {
			out.push_str("# Converted mkdir step from PowerShell New-Item:\n");
			out.push_str("mkdir -p \"${PACKX_INSTDIR:-$HOME/.local/share/app}\"\n");
		} else if low.contains("invoke-webrequest") || low.contains("iwr ") {
			out.push_str("# Converted download step from PowerShell Invoke-WebRequest:\n");
			out.push_str(&format!("# Original: {t}\n# curl -fsSL <URL> -o <OUT>\n"));
		} else if low.contains("$env:path") {
			out.push_str("# PATH update mapped to POSIX profile / $instdir$/bin\n");
			out.push_str("export PATH=\"${PACKX_INSTDIR:-$HOME/.local/share}/bin:$PATH\"\n");
		} else {
			out.push_str(&format!("# TODO(translate from .ps1): {t}\n"));
		}
	}
	out
}

/// Converts a POSIX `.sh` script into a Windows `.ps1` counterpart.
pub fn translate_sh_to_ps1(sh_src: &str, app_name: &str) -> String {
	let mut out = format!("# Auto-generated by PackageX Studio for {app_name}\n$ErrorActionPreference = \"Stop\"\n\n");
	for line in sh_src.lines() {
		let t = line.trim();
		if t.is_empty() || t.starts_with("#!") {
			continue;
		}
		if t.starts_with('#') {
			out.push_str(t);
			out.push('\n');
			continue;
		}
		if let Some(rest) = t.strip_prefix("echo ") {
			let msg = rest.trim().trim_matches('"').trim_matches('\'');
			out.push_str(&format!("Write-Host \"{msg}\"\n"));
		} else if t.starts_with("mkdir -p ") {
			let dir = t.trim_start_matches("mkdir -p ").trim();
			out.push_str(&format!("New-Item -ItemType Directory -Force -Path {dir} | Out-Null\n"));
		} else {
			out.push_str(&format!("# TODO(translate from .sh): {t}\n"));
		}
	}
	out
}

/// Converts an OS script (`.ps1` / `.sh` / downloaded script) into a sandboxed `.s.px` WASM hook.
pub fn translate_script_to_spx(src: &str, app_name: &str, source_label: &str) -> String {
	let mut body = String::from("def main():\n");
	body.push_str("\tos = packx.os.name()\n");
	body.push_str(&format!(
		"\tpackx.log.info(\"Running {app_name} setup from {source_label} on {{os}}\")\n"
	));
	body.push_str("\tpackx.ui.set_progress(65, \"Executing PackageX hook step\")\n");
	body.push_str("\tpackx.fs.ensure_dir(\"$instdir$/bin\")\n");

	let low = src.to_ascii_lowercase();
	if low.contains("path") || low.contains("export path") || low.contains("$env:path") {
		body.push_str("\tpackx.env.add_path(\"$instdir$/bin\")\n");
	}
	for line in src.lines().take(24) {
		let t = line.trim();
		if t.starts_with("Write-Host ") || t.starts_with("echo ") {
			let msg = t
				.trim_start_matches("Write-Host ")
				.trim_start_matches("echo ")
				.trim()
				.trim_matches('"')
				.trim_matches('\'')
				.replace('"', "'");
			if !msg.is_empty() {
				body.push_str(&format!("\tpackx.log.info(\"{msg}\")\n"));
			}
		}
	}
	body.push_str("\tpackx.ui.set_progress(100, \"Hook step complete\")\n");
	body
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn analyzes_git_rust_cache_scripts_and_nsis_project() {
		let tmp = std::env::temp_dir().join(format!("px-analyzer-test-{}", std::process::id()));
		let _ = fs::remove_dir_all(&tmp);
		fs::create_dir_all(tmp.join(".git/refs/heads")).unwrap();
		fs::create_dir_all(tmp.join("target/release")).unwrap();

		fs::write(tmp.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
		fs::write(
			tmp.join(".git/refs/heads/main"),
			"0123456789abcdef0123456789abcdef01234567\n",
		)
		.unwrap();
		fs::write(
			tmp.join(".git/config"),
			"[remote \"origin\"]\n\turl = https://github.com/example/demo.git\n",
		)
		.unwrap();
		fs::write(
			tmp.join("Cargo.toml"),
			"[package]\nname = \"demo-studio-app\"\nversion = \"0.4.2\"\n[dependencies]\ngpui = \"0.3.0\"\n",
		)
		.unwrap();
		fs::write(tmp.join("installer.nsi"), "Name \"Demo\"\n").unwrap();
		fs::write(tmp.join("install.ps1"), "Write-Host \"Hello Windows\"\n").unwrap();
		fs::write(tmp.join("target/release/dummy.txt"), "cached").unwrap();

		let mut stages = 0usize;
		let analysis = analyze_project_with_progress(&tmp, |_| stages += 1).unwrap();
		assert_eq!(stages, 6);
		assert!(analysis.git.is_git_repo);
		assert_eq!(analysis.git.branch.as_deref(), Some("main"));
		assert_eq!(analysis.git.commit_short.as_deref(), Some("01234567"));
		assert_eq!(analysis.tech_stack, TechStack::Rust);
		assert_eq!(analysis.project_name, "demo-studio-app");
		assert_eq!(analysis.version, "0.4.2");
		assert!(analysis.detected_frameworks.iter().any(|f| f == "GPUI"));
		assert!(analysis.cache_dirs.iter().any(|c| c.relative_path == "target/release"));
		assert!(analysis.scripts.iter().any(|s| s.relative_path == "install.ps1"));
		assert!(!analysis.script_gaps.is_empty());
		assert!(analysis
			.existing_installers
			.iter()
			.any(|i| i.provider == InstallerProviderKind::Nsis));

		let sh = translate_ps1_to_sh("Write-Host \"Hello\"", "demo");
		assert!(sh.contains("echo \"Hello\""));
		let spx = translate_script_to_spx("Write-Host \"Hi\"", "demo", "install.ps1");
		assert!(spx.contains("def main():"));

		let generated = scaffold_provider_config(&analysis, InstallerProviderKind::PackageX).unwrap();
		assert!(generated.iter().all(|p| p.is_file()));

		let _ = fs::remove_dir_all(&tmp);
	}
}
