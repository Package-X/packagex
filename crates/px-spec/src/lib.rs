//! `px-spec` — `.px` TOML manifest parser, OS-namespaced step resolver,
//! cross-OS token expander, and `packx check` pre-build linter.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::Path;

/// Supported target operating systems for step resolution and token expansion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TargetOs {
	Windows,
	MacOs,
	Linux,
}

impl TargetOs {
	/// Detects the current host OS at compile/run time.
	pub fn current() -> Self {
		if cfg!(target_os = "windows") {
			Self::Windows
		} else if cfg!(target_os = "macos") {
			Self::MacOs
		} else {
			Self::Linux
		}
	}

	/// Returns the canonical lowercase name used in `.px` and `-packagex-detail`.
	pub fn as_str(&self) -> &'static str {
		match self {
			Self::Windows => "windows",
			Self::MacOs => "macos",
			Self::Linux => "linux",
		}
	}
}

impl fmt::Display for TargetOs {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(self.as_str())
	}
}

/// Installation scope policy (`[package].scope`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum InstallScope {
	#[default]
	User,
	Machine,
	Choice,
}

/// Elevation policy (`[package].elevate`) — accepts `true`, `false`, or `"auto"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ElevatePolicy {
	Bool(bool),
	Mode(ElevateMode),
}

/// String mode variant for `[package].elevate`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ElevateMode {
	Auto,
}

impl Default for ElevatePolicy {
	fn default() -> Self {
		Self::Bool(false)
	}
}

impl ElevatePolicy {
	/// Returns true when elevation is explicitly forbidden (`elevate = false`).
	pub fn is_forbidden(&self) -> bool {
		matches!(self, Self::Bool(false))
	}

	/// Returns a human-readable string for `-packagex-detail`.
	pub fn display_str(&self) -> &'static str {
		match self {
			Self::Bool(true) => "true",
			Self::Bool(false) => "false",
			Self::Mode(ElevateMode::Auto) => "auto",
		}
	}
}

/// Top-level `.px` manifest structure.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PxManifest {
	pub package: PackageSection,
	#[serde(default)]
	pub assembly: AssemblySection,
	#[serde(default)]
	pub security: SecuritySection,
	#[serde(default)]
	pub ui: UiSection,
	#[serde(default)]
	pub updater: Option<UpdaterSection>,
	#[serde(default)]
	pub signing: Option<SigningSection>,
	#[serde(default)]
	pub electron: Option<ElectronSection>,
}

/// `[package]` metadata and target/scope policy.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackageSection {
	pub name: String,
	pub version: String,
	#[serde(default = "default_engine")]
	pub engine: String,
	#[serde(default)]
	pub publisher: String,
	#[serde(default)]
	pub app_id: String,
	#[serde(default = "default_template")]
	pub template: String,
	#[serde(default)]
	pub scope: InstallScope,
	#[serde(default)]
	pub scope_default: Option<InstallScope>,
	#[serde(default)]
	pub elevate: ElevatePolicy,
	#[serde(default)]
	pub targets: Vec<String>,
	#[serde(default)]
	pub app_exe: Option<String>,
	#[serde(default)]
	pub bin_exports: Vec<String>,
}

fn default_engine() -> String {
	"2.4".to_string()
}

fn default_template() -> String {
	"desktop-app".to_string()
}

/// `[assembly]` build configuration and OS-namespaced step lists.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AssemblySection {
	#[serde(default = "default_install_dir")]
	pub install_dir: String,
	#[serde(default = "default_true")]
	pub allow_user_dir_override: bool,
	#[serde(default)]
	pub add_to_path: Vec<String>,
	#[serde(default = "default_compression")]
	pub compression: String,
	#[serde(default = "default_compression_level")]
	pub compression_level: i32,
	#[serde(default = "default_true")]
	pub reproducible: bool,
	#[serde(default = "default_sbom")]
	pub generate_sbom: String,
	#[serde(default)]
	pub steps: Vec<AssemblyStep>,
	#[serde(default)]
	pub windows: Option<OsStepsContainer>,
	#[serde(default)]
	pub macos: Option<OsStepsContainer>,
	#[serde(default)]
	pub linux: Option<OsStepsContainer>,
}

fn default_install_dir() -> String {
	"$appdata$/local/packagex/app/*".to_string()
}

fn default_true() -> bool {
	true
}

fn default_compression() -> String {
	"zstd".to_string()
}

fn default_compression_level() -> i32 {
	19
}

fn default_sbom() -> String {
	"none".to_string()
}

/// Container for `[[assembly.<os>.steps]]`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OsStepsContainer {
	#[serde(default)]
	pub steps: Vec<AssemblyStep>,
}

/// Execution phase for deterministic step ordering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum StepPhase {
	Pre = 0,
	#[default]
	Install = 1,
	Post = 2,
}

impl StepPhase {
	pub fn as_str(&self) -> &'static str {
		match self {
			Self::Pre => "pre",
			Self::Install => "install",
			Self::Post => "post",
		}
	}
}

/// Single step in `[[assembly.steps]]` or `[[assembly.<os>.steps]]`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssemblyStep {
	pub id: String,
	#[serde(default)]
	pub phase: StepPhase,
	#[serde(default)]
	pub label: String,
	#[serde(rename = "type")]
	pub step_type: String,
	#[serde(default)]
	pub source: Option<String>,
	#[serde(default)]
	pub target: Option<String>,
	#[serde(default)]
	pub entry: Option<String>,
	#[serde(default)]
	pub compile_mode: Option<String>,
	#[serde(default)]
	pub check_cmd: Option<String>,
	#[serde(default)]
	pub min_version: Option<String>,
	#[serde(default)]
	pub on_missing: Option<OnMissingAction>,
	#[serde(default)]
	pub weight: u32,
	#[serde(default)]
	pub ui_state: Option<String>,
	#[serde(default)]
	pub before: Option<String>,
	#[serde(default)]
	pub after: Option<String>,
}

/// Remote dependency bootstrapper configuration (`on_missing`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OnMissingAction {
	pub url: String,
	#[serde(default)]
	pub sha256: Option<String>,
	#[serde(default)]
	pub run_as: Option<String>,
	#[serde(default)]
	pub args: Vec<String>,
	#[serde(default)]
	pub allow_insecure_http: bool,
}

/// `[security]` configuration for AEAD password sealing and recovery slots.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SecuritySection {
	#[serde(default = "default_none")]
	pub encryption: String,
	#[serde(default = "default_none")]
	pub recovery: String,
	#[serde(default)]
	pub recovery_pubkey: String,
	#[serde(default)]
	pub recovery_contact: String,
}

fn default_none() -> String {
	"none".to_string()
}

/// `[ui]` configuration for `.pxs` or HTML mode.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UiSection {
	#[serde(default = "default_ui_mode")]
	pub mode: String,
	#[serde(default)]
	pub entry: String,
	#[serde(default = "default_theme")]
	pub theme: String,
	#[serde(default = "default_winlook_backend")]
	pub winlook_backend: String,
	#[serde(default = "default_tui")]
	pub headless_fallback: String,
	#[serde(default = "default_window_size")]
	pub window_size: [u32; 2],
}

fn default_ui_mode() -> String {
	"schema".to_string()
}

fn default_theme() -> String {
	"winlook.dark".to_string()
}

fn default_winlook_backend() -> String {
	"win10".to_string()
}

fn default_tui() -> String {
	"tui".to_string()
}

fn default_window_size() -> [u32; 2] {
	[680, 460]
}

/// `[updater]` configuration.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpdaterSection {
	#[serde(default)]
	pub enabled: bool,
	#[serde(default)]
	pub feed_url: String,
	#[serde(default)]
	pub version_path: String,
	#[serde(default)]
	pub version_regex: String,
	#[serde(default)]
	pub priority_path: String,
	#[serde(default)]
	pub download_url_path: String,
	#[serde(default)]
	pub sha256_path: String,
	#[serde(default)]
	pub delta_patching: String,
	#[serde(default)]
	pub launcher: String,
	#[serde(default = "default_interval")]
	pub check_interval_hours: u32,
}

fn default_interval() -> u32 {
	24
}

/// `[signing]` configuration.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SigningSection {
	#[serde(default)]
	pub windows: Option<String>,
	#[serde(default)]
	pub macos_notarize: bool,
	#[serde(default)]
	pub linux_gpg: bool,
}

/// `[electron]` configuration.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ElectronSection {
	#[serde(default = "default_prompt")]
	pub optimization: String,
}

fn default_prompt() -> String {
	"prompt".to_string()
}

/// Result of `packx check` validation.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CheckReport {
	pub errors: Vec<String>,
	pub warnings: Vec<String>,
}

impl CheckReport {
	pub fn is_ok(&self) -> bool {
		self.errors.is_empty()
	}
}

/// Parses a `.px` manifest from a TOML string.
pub fn parse_str(toml_src: &str) -> Result<PxManifest, String> {
	toml::from_str::<PxManifest>(toml_src).map_err(|e| format!("Failed to parse .px TOML: {e}"))
}

/// Reads and parses a `.px` manifest file from disk.
pub fn parse_file(path: &Path) -> Result<PxManifest, String> {
	let content = std::fs::read_to_string(path)
		.map_err(|e| format!("Failed to read '{}': {e}", path.display()))?;
	parse_str(&content)
}

/// Resolves all steps applicable to `target_os`, ordered deterministically by
/// `phase` (`pre` -> `install` -> `post`) and `before`/`after` constraints.
pub fn resolve_steps(manifest: &PxManifest, target_os: TargetOs) -> Result<Vec<AssemblyStep>, String> {
	let mut combined: Vec<AssemblyStep> = manifest.assembly.steps.clone();
	let os_steps = match target_os {
		TargetOs::Windows => manifest.assembly.windows.as_ref().map(|c| &c.steps),
		TargetOs::MacOs => manifest.assembly.macos.as_ref().map(|c| &c.steps),
		TargetOs::Linux => manifest.assembly.linux.as_ref().map(|c| &c.steps),
	};
	if let Some(extra) = os_steps {
		combined.extend(extra.iter().cloned());
	}

	// Sort by phase first while preserving declaration order within the same phase.
	combined.sort_by_key(|s| s.phase as u8);

	// Apply simple topological `before`/`after` ordering within each phase.
	let mut by_id: HashMap<String, usize> = HashMap::new();
	for (idx, step) in combined.iter().enumerate() {
		if by_id.insert(step.id.clone(), idx).is_some() {
			return Err(format!("Duplicate step id '{}' for target {}", step.id, target_os));
		}
	}

	let n = combined.len();
	let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
	let mut indegree: Vec<usize> = vec![0; n];

	for (i, step) in combined.iter().enumerate() {
		if let Some(ref target_id) = step.before {
			if let Some(&j) = by_id.get(target_id) {
				adj[i].push(j);
				indegree[j] += 1;
			}
		}
		if let Some(ref target_id) = step.after {
			if let Some(&j) = by_id.get(target_id) {
				adj[j].push(i);
				indegree[i] += 1;
			}
		}
	}

	// Deterministic Kahn's algorithm prioritizing lower `(phase, original_index)`.
	let mut ready: Vec<usize> = (0..n).filter(|&i| indegree[i] == 0).collect();
	let mut ordered = Vec::with_capacity(n);
	while !ready.is_empty() {
		ready.sort_by_key(|&i| (combined[i].phase as u8, i));
		let u = ready.remove(0);
		ordered.push(combined[u].clone());
		for &v in &adj[u] {
			indegree[v] -= 1;
			if indegree[v] == 0 {
				ready.push(v);
			}
		}
	}

	if ordered.len() != n {
		return Err("Cycle detected in step `before`/`after` dependencies".to_string());
	}

	Ok(ordered)
}

/// Validates a `.px` manifest against PackageX architectural & security invariants.
pub fn lint(manifest: &PxManifest) -> CheckReport {
	let mut report = CheckReport::default();

	if manifest.package.name.trim().is_empty() {
		report.errors.push("[package].name must not be empty".to_string());
	}
	if semver::Version::parse(&manifest.package.version).is_err() {
		report.errors.push(format!(
			"[package].version '{}' is not valid SemVer",
			manifest.package.version
		));
	}
	if manifest.package.app_id.trim().is_empty() {
		report.warnings.push("[package].app_id is empty; white-label uninstallers rely on a stable app_id".to_string());
	}

	// Scope & scope_default validation
	if manifest.package.scope == InstallScope::Choice && manifest.package.scope_default.is_none() {
		report.errors.push("[package].scope_default is required when scope = \"choice\"".to_string());
	}
	if manifest.package.scope != InstallScope::Choice && manifest.package.scope_default.is_some() {
		report.errors.push("[package].scope_default is only valid when scope = \"choice\"".to_string());
	}
	if matches!(manifest.package.scope_default, Some(InstallScope::Choice)) {
		report.errors.push("[package].scope_default must be \"user\" or \"machine\", not \"choice\"".to_string());
	}

	// Elevation & scope/template consistency
	if manifest.package.elevate.is_forbidden() {
		if manifest.package.template == "system-service" {
			report.errors.push("template = \"system-service\" requires elevate = true or \"auto\" (elevate = false is forbidden)".to_string());
		}
		if manifest.package.scope == InstallScope::Machine {
			report.errors.push("scope = \"machine\" with elevate = false is invalid for privileged machine writes".to_string());
		}
	}

	// Cross-OS general step hygiene: forbid OS-specific scripts/types in `[[assembly.steps]]`
	let forbidden_general_types: HashSet<&str> = ["powershell", "registry", "ps1", "exe"].into_iter().collect();
	for step in &manifest.assembly.steps {
		let ty = step.step_type.to_lowercase();
		if forbidden_general_types.contains(ty.as_str()) {
			report.errors.push(format!(
				"Step '{}' uses OS-specific type '{}' in [[assembly.steps]]; move it to [[assembly.windows.steps]]",
				step.id, step.step_type
			));
		}
		if let Some(ref entry) = step.entry {
			let lower = entry.to_lowercase();
			if lower.ends_with(".ps1") || lower.ends_with(".exe") || lower.ends_with(".bat") {
				report.errors.push(format!(
					"Step '{}' references OS-specific entry '{}' in [[assembly.steps]]; move it to [[assembly.<os>.steps]]",
					step.id, entry
				));
			}
		}
	}

	// Reproducibility & SHA-256 pinning checks
	let all_steps = manifest
		.assembly
		.steps
		.iter()
		.chain(manifest.assembly.windows.iter().flat_map(|c| c.steps.iter()))
		.chain(manifest.assembly.macos.iter().flat_map(|c| c.steps.iter()))
		.chain(manifest.assembly.linux.iter().flat_map(|c| c.steps.iter()));

	for step in all_steps {
		if let Some(ref on_missing) = step.on_missing {
			if !on_missing.url.starts_with("https://") && !on_missing.allow_insecure_http {
				report.errors.push(format!(
					"Step '{}' on_missing URL '{}' must use https:// (or set allow_insecure_http = true)",
					step.id, on_missing.url
				));
			}
			if manifest.assembly.reproducible {
				match &on_missing.sha256 {
					Some(hash) if hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit()) => {}
					_ => {
						report.errors.push(format!(
							"Step '{}' on_missing requires a valid 64-char hex `sha256` pin when reproducible = true",
							step.id
						));
					}
				}
			}
		}
	}

	if manifest.assembly.reproducible && manifest.security.encryption == "password" {
		report.warnings.push(
			"[security].encryption = \"password\" uses random salts/nonces and disables bit-for-bit reproducibility".to_string(),
		);
	}

	// Verify step graph has no cycles or duplicate IDs for each target OS
	for os in [TargetOs::Windows, TargetOs::MacOs, TargetOs::Linux] {
		if let Err(err) = resolve_steps(manifest, os) {
			report.errors.push(err);
		}
	}

	report
}

/// Expands PackageX cross-OS path tokens (`$appdata$`, `$localappdata$`, `$programfiles$`,
/// `$temp$`, `$desktop$`, `$instdir$`) for the given OS and environment.
pub fn expand_tokens(raw: &str, target_os: TargetOs, instdir: Option<&str>) -> String {
	let home = std::env::var("HOME")
		.or_else(|_| std::env::var("USERPROFILE"))
		.unwrap_or_else(|_| "/tmp".to_string());

	let (appdata, localappdata, programfiles, temp, desktop) = match target_os {
		TargetOs::Windows => (
			std::env::var("APPDATA").unwrap_or_else(|_| format!("{home}\\AppData\\Roaming")),
			std::env::var("LOCALAPPDATA").unwrap_or_else(|_| format!("{home}\\AppData\\Local")),
			std::env::var("ProgramFiles").unwrap_or_else(|_| "C:\\Program Files".to_string()),
			std::env::var("TEMP").unwrap_or_else(|_| format!("{home}\\AppData\\Local\\Temp")),
			format!("{home}\\Desktop"),
		),
		TargetOs::MacOs => (
			format!("{home}/Library/Application Support"),
			format!("{home}/Library/Application Support"),
			"/Applications".to_string(),
			std::env::var("TMPDIR").unwrap_or_else(|_| "/tmp".to_string()),
			format!("{home}/Desktop"),
		),
		TargetOs::Linux => (
			std::env::var("XDG_CONFIG_HOME").unwrap_or_else(|_| format!("{home}/.config")),
			std::env::var("XDG_DATA_HOME").unwrap_or_else(|_| format!("{home}/.local/share")),
			"/opt".to_string(),
			std::env::var("TMPDIR").unwrap_or_else(|_| "/tmp".to_string()),
			format!("{home}/Desktop"),
		),
	};

	let mut out = raw.to_string();
	// Handle `$appdata$/local/` compound convention cleanly across OSes.
	out = replace_ci(&out, "$appdata$/local/", &format!("{localappdata}/"));
	out = replace_ci(&out, "$appdata$", &appdata);
	out = replace_ci(&out, "$localappdata$", &localappdata);
	out = replace_ci(&out, "$programfiles$", &programfiles);
	out = replace_ci(&out, "$temp$", &temp);
	out = replace_ci(&out, "$desktop$", &desktop);
	if let Some(dir) = instdir {
		out = replace_ci(&out, "$instdir$", dir);
	}
	// Strip trailing `/*` isolated-root marker when resolving physical directory paths.
	if out.ends_with("/*") {
		out.truncate(out.len() - 2);
	}
	out
}

/// Case-insensitive substring replacement helper for `$token$` expansion.
fn replace_ci(input: &str, needle: &str, replacement: &str) -> String {
	let lower_in = input.to_lowercase();
	let lower_needle = needle.to_lowercase();
	let mut result = String::with_capacity(input.len());
	let mut idx = 0;
	while let Some(pos) = lower_in[idx..].find(&lower_needle) {
		result.push_str(&input[idx..idx + pos]);
		result.push_str(replacement);
		idx += pos + needle.len();
	}
	result.push_str(&input[idx..]);
	result
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn lint_catches_invalid_scope_and_general_ps1() {
		let toml = r#"
[package]
name = "BadApp"
version = "1.0.0"
scope = "choice"
elevate = false

[[assembly.steps]]
id = "bad"
type = "powershell"
entry = "hack.ps1"
"#;
		let m = parse_str(toml).expect("valid toml");
		let r = lint(&m);
		assert!(!r.is_ok());
		assert!(r.errors.iter().any(|e| e.contains("scope_default")));
		assert!(r.errors.iter().any(|e| e.contains("assembly.windows.steps")));
	}
}
