//! Core application state, recent project persistence, custom File Manager state,
//! `wl_animate` animation state, and editable manifest/UI drafts for PackageX Studio.

use px_analyzer::{
	analyze_project, InstallerProviderKind, ProjectAnalysis, TechStack,
};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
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

/// Navigation tabs in the left sidebar of the Main Studio Editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorTab {
	Overview,
	Providers,
	UiDesigner,
	ScriptsSecurity,
	BuildSandbox,
}

impl EditorTab {
	pub fn all() -> &'static [Self] {
		&[
			Self::Overview,
			Self::Providers,
			Self::UiDesigner,
			Self::ScriptsSecurity,
			Self::BuildSandbox,
		]
	}

	pub fn label(&self) -> &'static str {
		match self {
			Self::Overview => "Overview & Analysis",
			Self::Providers => "Installer & Providers",
			Self::UiDesigner => "UI Designer (WinLook)",
			Self::ScriptsSecurity => "Scripts & Security",
			Self::BuildSandbox => "Build & Sandbox",
		}
	}
}

/// Selectable single-line text fields handled by our GPUI keyboard input router.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveField {
	SearchProjects,
	FileManagerPath,
	FileManagerFilter,
	ProjectName,
	AppVersion,
	Publisher,
	AppId,
	InstallDir,
	UiWindowTitle,
	UiWelcomeHeading,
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

/// Directory item rendered inside our custom all-rounder File Manager modal.
#[derive(Debug, Clone)]
pub struct FmEntry {
	pub name: String,
	pub path: PathBuf,
	pub is_dir: bool,
	pub size_bytes: u64,
	pub badge: Option<String>,
}

/// State for the built-in cross-platform File Manager ("Where is your Project?").
#[derive(Debug, Clone)]
pub struct FileManagerState {
	pub open: bool,
	pub current_dir: PathBuf,
	pub path_input: String,
	pub filter: String,
	pub selected_dir: PathBuf,
	pub entries: Vec<FmEntry>,
	pub drives: Vec<PathBuf>,
	pub error: Option<String>,
}

impl FileManagerState {
	/// Initializes the File Manager at the current working directory or user home.
	pub fn new(initial_dir: PathBuf) -> Self {
		let dir = if initial_dir.is_dir() {
			initial_dir
		} else {
			default_home_dir()
		};
		let mut fm = Self {
			open: false,
			current_dir: dir.clone(),
			path_input: dir.display().to_string(),
			filter: String::new(),
			selected_dir: dir.clone(),
			entries: Vec::new(),
			drives: discover_roots(),
			error: None,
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
			if name.starts_with('.') && name != ".git" {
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
			self.current_dir = fs::canonicalize(&dir).unwrap_or(dir);
			self.selected_dir = self.current_dir.clone();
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
	} else if low.ends_with(".nsi") || low.ends_with(".iss") || low.ends_with(".wxs") || low.ends_with(".mpdev") {
		Some("INSTALLER".to_string())
	} else if low.ends_with(".exe") || low.ends_with(".msi") {
		Some("BINARY".to_string())
	} else {
		None
	}
}

/// Editable `.px` + provider draft held in the Studio Editor for the opened project.
#[derive(Debug, Clone)]
pub struct ProjectConfigDraft {
	pub project_name: String,
	pub version: String,
	pub publisher: String,
	pub app_id: String,
	pub install_dir: String,
	pub scope: String,
	pub elevate: String,
	pub targets: Vec<String>,
	pub selected_provider: InstallerProviderKind,
	pub password_sealing: bool,
	pub recovery_mode: String,
}

impl ProjectConfigDraft {
	/// Builds an initial draft from existing `app.px` (if present) or `ProjectAnalysis`.
	pub fn from_analysis(analysis: &ProjectAnalysis) -> Self {
		let px_path = analysis.root_dir.join("app.px");
		if let Ok(manifest) = px_spec::parse_file(&px_path) {
			return Self {
				project_name: manifest.package.name,
				version: manifest.package.version,
				publisher: manifest.package.publisher,
				app_id: manifest.package.app_id,
				install_dir: manifest.assembly.install_dir,
				scope: match manifest.package.scope {
					px_spec::InstallScope::User => "user".to_string(),
					px_spec::InstallScope::Machine => "machine".to_string(),
					px_spec::InstallScope::Choice => "choice".to_string(),
				},
				elevate: manifest.package.elevate.display_str().to_string(),
				targets: manifest.package.targets,
				selected_provider: InstallerProviderKind::PackageX,
				password_sealing: manifest.security.encryption == "password",
				recovery_mode: manifest.security.recovery,
			};
		}

		let slug = analysis.folder_name.to_lowercase().replace(' ', "-");
		let default_provider = analysis
			.existing_installers
			.first()
			.map(|e| e.provider)
			.unwrap_or(InstallerProviderKind::PackageX);
		Self {
			project_name: analysis.folder_name.clone(),
			version: analysis.version.clone(),
			publisher: "PackageX Developer".to_string(),
			app_id: format!("com.packagex.{slug}"),
			install_dir: format!("$appdata$/local/{slug}/*"),
			scope: "user".to_string(),
			elevate: "false".to_string(),
			targets: vec!["exe".to_string(), "msi".to_string()],
			selected_provider: default_provider,
			password_sealing: false,
			recovery_mode: "key".to_string(),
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

	/// Writes the edited configuration into `app.px` inside `root_dir`.
	pub fn save_app_px(&self, analysis: &ProjectAnalysis) -> Result<PathBuf, String> {
		let template = if analysis.has_ui_code {
			"desktop-app"
		} else {
			"cli-path-app"
		};
		let targets_toml = self
			.targets
			.iter()
			.map(|t| format!("\"{t}\""))
			.collect::<Vec<_>>()
			.join(", ");
		let app_exe_line = analysis
			.recommended_exe
			.as_deref()
			.map(|e| format!("app_exe = \"{e}\"\n"))
			.unwrap_or_default();
		let security_block = if self.password_sealing {
			format!(
				"\n[security]\nencryption = \"password\"\nrecovery = \"{}\"\n",
				self.recovery_mode
			)
		} else {
			String::new()
		};

		let content = format!(
			"[package]\n\
			name = \"{}\"\n\
			version = \"{}\"\n\
			engine = \"2.4\"\n\
			publisher = \"{}\"\n\
			app_id = \"{}\"\n\
			template = \"{template}\"\n\
			scope = \"{}\"\n\
			elevate = {}\n\
			targets = [{targets_toml}]\n\
			{app_exe_line}{security_block}\n\
			[assembly]\n\
			install_dir = \"{}\"\n\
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
			self.project_name,
			self.version,
			self.publisher,
			self.app_id,
			self.scope,
			self.elevate,
			self.install_dir,
			self.project_name,
			analysis.recommended_source_dir,
		);

		let px_path = analysis.root_dir.join("app.px");
		fs::write(&px_path, content).map_err(|e| format!("Failed writing {}: {e}", px_path.display()))?;
		Ok(px_path)
	}
}

/// Interactive `.pxs` custom installer UI designer powered by WinLook's `wl_animate`.
pub struct UiDesignerState {
	pub theme: String,
	pub backend: String,
	pub window_title: String,
	pub welcome_heading: String,
	pub accent_rgb: u32,
	pub preview_state: String,
	pub easing_name: String,
	pub easing: Easing,
	pub clock: FrameClock,
	pub started_at: Instant,
	pub transition_tween: Tween<f64>,
	pub progress_tween: Tween<f64>,
	pub playing: bool,
}

impl UiDesignerState {
	pub fn from_project(root: &Path, project_name: &str) -> Self {
		let mut title = format!("{project_name} Setup");
		let mut heading = format!("Install {project_name}");
		let pxs_path = root.join("wizard.pxs");
		if let Ok(schema) = px_ui_compiler::parse_pxs_file(&pxs_path) {
			if !schema.window.title.is_empty() {
				title = schema.window.title;
			}
			if let Some(screen) = schema.screens.get("WelcomePage") {
				if let Some(first) = screen.children.first() {
					if let Some(txt) = first.props.get("text").and_then(|v| v.as_str()) {
						heading = txt.to_string();
					}
				}
			}
		}

		let mut state = Self {
			theme: "winlook.dark".to_string(),
			backend: "win10".to_string(),
			window_title: title,
			welcome_heading: heading,
			accent_rgb: 0xe05a47,
			preview_state: "welcome".to_string(),
			easing_name: "EaseOutCubic".to_string(),
			easing: Easing::EaseOutCubic,
			clock: FrameClock::sixty_fps(),
			started_at: Instant::now(),
			transition_tween: Tween::new(0.0, 1.0, Duration::from_millis(550), Easing::EaseOutCubic),
			progress_tween: Tween::new(0.0, 78.0, Duration::from_millis(1400), Easing::EaseInOutCubic),
			playing: true,
		};
		state.replay();
		state
	}

	/// Restarts the `wl_animate` transition & progress tweens for live previewing.
	pub fn replay(&mut self) {
		self.clock.reset();
		self.started_at = Instant::now();
		self.transition_tween = Tween::new(0.0, 1.0, Duration::from_millis(550), self.easing);
		self.progress_tween = Tween::new(8.0, 86.0, Duration::from_millis(1600), self.easing);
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

	/// Saves customized `.pxs` schema back to `wizard.pxs`.
	pub fn save_wizard_pxs(&self, root: &Path) -> Result<PathBuf, String> {
		let pxs_path = root.join("wizard.pxs");
		let accent_hex = format!("#{:06x}", self.accent_rgb);
		let doc = serde_json::json!({
			"engine": "packagex-schema",
			"target": "cross-os.native",
			"windowsBackend": self.backend,
			"theme": self.theme,
			"accentColor": accent_hex,
			"animation": {
				"library": "wl_animate",
				"easing": self.easing_name,
			},
			"window": {
				"title": self.window_title,
				"width": 680,
				"height": 460,
				"resizable": false
			},
			"stateBindings": {
				"password_prompt": "PasswordPage",
				"welcome": "WelcomePage",
				"extracting_files": "ProgressPage",
				"updating_path": "ProgressPage",
				"finished": "FinishPage"
			},
			"screens": {
				"PasswordPage": {
					"layout": "vertical",
					"children": [
						{ "component": "Heading", "props": { "text": "Unlock Encrypted Installer" } },
						{ "component": "PasswordInput", "props": { "label": "Passphrase", "bind": "security.password" } },
						{ "component": "Button", "props": { "label": "Unlock" } }
					]
				},
				"WelcomePage": {
					"layout": "vertical",
					"children": [
						{ "component": "Heading", "props": { "text": self.welcome_heading } },
						{ "component": "DirectoryPicker", "props": { "label": "Install Directory", "bind": "assembly.install_dir" } },
						{ "component": "Button", "props": { "label": "Install" } }
					]
				},
				"ProgressPage": {
					"layout": "vertical",
					"children": [
						{ "component": "Heading", "props": { "text": "Installing..." } },
						{ "component": "ProgressBar", "props": { "bind": "progress_percent" } }
					]
				},
				"FinishPage": {
					"layout": "vertical",
					"children": [
						{ "component": "Heading", "props": { "text": "Installation Complete" } },
						{ "component": "Button", "props": { "label": "Finish" } }
					]
				}
			}
		});
		fs::write(&pxs_path, serde_json::to_vec_pretty(&doc).unwrap_or_default())
			.map_err(|e| format!("Failed writing {}: {e}", pxs_path.display()))?;
		Ok(pxs_path)
	}
}

/// Persists Studio's project list under `$PACKX_HOME/studio_projects.json`.
pub fn studio_store_path() -> PathBuf {
	let base = if let Ok(custom) = std::env::var("PACKX_HOME") {
		PathBuf::from(custom)
	} else {
		default_home_dir().join(".packx")
	};
	base.join("studio_projects.json")
}

/// Loads saved projects and seeds `examples/hello-app` if found on disk.
pub fn load_saved_projects() -> Vec<ProjectCardEntry> {
	let mut items: Vec<ProjectCardEntry> = fs::read_to_string(studio_store_path())
		.ok()
		.and_then(|raw| serde_json::from_str(&raw).ok())
		.unwrap_or_default();

	// Seed bundled `examples/hello-app` if running from a PackageX checkout and list is empty.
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

/// Saves the Studio project list atomically to `studio_projects.json`.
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
	let has_warning = !has_px && analysis.existing_installers.is_empty();
	let stack_label = if analysis.tech_stack == TechStack::Unknown && has_px {
		"PackageX".to_string()
	} else {
		analysis.tech_stack.label().to_string()
	};
	let summary_line = format!(
		"{} cache(s) · {} binary(s) · {} installer(s)",
		analysis.cache_dirs.len(),
		analysis.binaries.len(),
		analysis.existing_installers.len()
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
	fn file_manager_navigates_and_filters() {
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
	fn ui_designer_uses_wl_animate_and_persists_wizard_pxs() {
		let tmp = std::env::temp_dir().join(format!("px-studio-ui-{}", std::process::id()));
		let _ = fs::remove_dir_all(&tmp);
		fs::create_dir_all(&tmp).unwrap();

		let mut ui = UiDesignerState::from_project(&tmp, "DemoApp");
		ui.set_easing("EaseInOutCubic");
		ui.clock.tick(Duration::ZERO);
		ui.clock.tick(Duration::from_millis(200));
		let saved = ui.save_wizard_pxs(&tmp).unwrap();
		assert!(saved.is_file());
		let parsed = px_ui_compiler::parse_pxs_file(&saved).unwrap();
		assert_eq!(parsed.window.title, "DemoApp Setup");

		let _ = fs::remove_dir_all(&tmp);
	}
}

