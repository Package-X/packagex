//! `px-studio` (`packx-studio`) — Two-part GPUI desktop studio for PackageX:
//! Part 1: DaVinci Resolve-style Project Selector + "Where is your Project?" Custom File Manager.
//! Part 2: Main Studio Editor with Left Sidebar (Project Name at top + separate tabs beneath),
//! deep `px-analyzer` inspection, external installer provider support, and WinLook `wl_animate` UI designer.

mod editor;
mod file_manager;
mod selector;
mod state;

use gpui::{
	div, prelude::*, px, rgb, size, App, Bounds, Context, FocusHandle, Focusable, KeyDownEvent,
	Window, WindowBounds, WindowOptions,
};
use gpui_platform::application;
use px_analyzer::{
	analyze_project, scaffold_provider_config, InstallerProviderKind, ProjectAnalysis,
};
use px_assembler::{assemble_target, BuildOptions};
use std::path::{Path, PathBuf};
use state::{
	card_from_analysis, default_home_dir, load_saved_projects, save_projects, ActiveField,
	EditorTab, FileManagerState, LauncherTab, ProjectCardEntry, ProjectConfigDraft, StudioScreen,
	UiDesignerState,
};

/// Root GPUI view managing both the DaVinci-style Project Selector and Main Studio Editor.
pub struct PackageXStudio {
	pub screen: StudioScreen,
	pub launcher_tab: LauncherTab,
	pub editor_tab: EditorTab,
	pub projects: Vec<ProjectCardEntry>,
	pub selected_project_idx: Option<usize>,
	pub selector_grid_view: bool,
	pub project_search: String,
	pub file_manager: FileManagerState,
	pub current_analysis: Option<ProjectAnalysis>,
	pub config_draft: Option<ProjectConfigDraft>,
	pub ui_designer: Option<UiDesignerState>,
	pub build_logs: Vec<String>,
	pub banner_message: Option<String>,
	pub active_field: Option<ActiveField>,
	pub focus_handle: FocusHandle,
}

impl Focusable for PackageXStudio {
	fn focus_handle(&self, _cx: &App) -> FocusHandle {
		self.focus_handle.clone()
	}
}

impl PackageXStudio {
	pub fn new(initial_project: Option<PathBuf>, cx: &mut Context<Self>) -> Self {
		let projects = load_saved_projects();
		let selected_project_idx = if projects.is_empty() { None } else { Some(0) };
		let initial_dir = std::env::current_dir().unwrap_or_else(|_| default_home_dir());

		let mut studio = Self {
			screen: StudioScreen::Selector,
			launcher_tab: LauncherTab::Local,
			editor_tab: EditorTab::Overview,
			projects,
			selected_project_idx,
			selector_grid_view: true,
			project_search: String::new(),
			file_manager: FileManagerState::new(initial_dir),
			current_analysis: None,
			config_draft: None,
			ui_designer: None,
			build_logs: vec!["PackageX Studio ready.".to_string()],
			banner_message: None,
			active_field: None,
			focus_handle: cx.focus_handle(),
		};

		if let Some(path) = initial_project {
			studio.open_project_folder(&path);
		}
		studio
	}

	/// Opens the custom all-rounder File Manager ("Where is your Project?").
	pub fn open_file_manager(&mut self) {
		self.file_manager.refresh();
		self.file_manager.open = true;
		self.active_field = Some(ActiveField::FileManagerFilter);
	}

	/// Analyzes a chosen folder via `px-analyzer`, persists it to the Launcher, and switches to Part 2 Editor.
	pub fn open_project_folder(&mut self, dir: &Path) {
		match analyze_project(dir) {
			Ok(analysis) => {
				let card = card_from_analysis(&analysis);
				if let Some(pos) = self
					.projects
					.iter()
					.position(|p| p.folder_path == analysis.root_dir)
				{
					self.projects[pos] = card;
					self.selected_project_idx = Some(pos);
				} else {
					self.projects.insert(0, card);
					self.selected_project_idx = Some(0);
				}
				save_projects(&self.projects);

				let draft = ProjectConfigDraft::from_analysis(&analysis);
				let ui = UiDesignerState::from_project(&analysis.root_dir, &draft.project_name);
				self.build_logs = vec![
					format!("Analyzed folder: {}", analysis.root_dir.display()),
					format!(
						"Stack: {} | Caches: {} | Binaries: {} | Existing Installers: {}",
						analysis.tech_stack.label(),
						analysis.cache_dirs.len(),
						analysis.binaries.len(),
						analysis.existing_installers.len()
					),
				];
				self.current_analysis = Some(analysis);
				self.config_draft = Some(draft);
				self.ui_designer = Some(ui);
				self.screen = StudioScreen::Editor;
				self.editor_tab = EditorTab::Overview;
				self.active_field = None;
			}
			Err(err) => {
				self.banner_message = Some(format!("Analysis failed: {err}"));
			}
		}
	}

	/// Returns from Part 2 Editor back to Part 1 DaVinci-style Project Selector.
	pub fn return_to_selector(&mut self) {
		self.screen = StudioScreen::Selector;
		self.active_field = None;
		self.banner_message = None;
	}

	/// Saves or generates configuration files for the active installer provider.
	pub fn save_active_provider_config(&mut self) {
		let (Some(analysis), Some(draft)) = (&self.current_analysis, &self.config_draft) else {
			return;
		};
		let res = match draft.selected_provider {
			InstallerProviderKind::PackageX => draft.save_app_px(analysis).map(|p| {
				let pxs = analysis.root_dir.join("wizard.pxs");
				if !pxs.exists() {
					if let Some(ui) = &self.ui_designer {
						let _ = ui.save_wizard_pxs(&analysis.root_dir);
					}
				}
				vec![p]
			}),
			other => scaffold_provider_config(analysis, other),
		};

		match res {
			Ok(paths) => {
				let joined = paths
					.iter()
					.map(|p| p.file_name().unwrap_or_default().to_string_lossy().to_string())
					.collect::<Vec<_>>()
					.join(", ");
				self.banner_message = Some(format!("Saved: {joined}"));
				self.build_logs.push(format!("Generated provider config: {joined}"));
				if let Ok(updated) = analyze_project(&analysis.root_dir) {
					let card = card_from_analysis(&updated);
					if let Some(pos) = self
						.projects
						.iter()
						.position(|p| p.folder_path == updated.root_dir)
					{
						self.projects[pos] = card;
						save_projects(&self.projects);
					}
					self.current_analysis = Some(updated);
				}
			}
			Err(e) => {
				self.banner_message = Some(format!("Save error: {e}"));
				self.build_logs.push(format!("Save error: {e}"));
			}
		}
	}

	/// Runs `px_spec::parse_file` + `px_spec::lint` on `app.px` and logs diagnostics.
	pub fn run_packx_check(&mut self) {
		let Some(analysis) = &self.current_analysis else {
			return;
		};
		let px_path = analysis.root_dir.join("app.px");
		if !px_path.is_file() {
			self.save_active_provider_config();
		}
		match px_spec::parse_file(&px_path) {
			Ok(manifest) => {
				let rep = px_spec::lint(&manifest);
				self.build_logs.push(format!(
					"check: {} v{} -> {} error(s), {} warning(s)",
					manifest.package.name,
					manifest.package.version,
					rep.errors.len(),
					rep.warnings.len()
				));
				for w in rep.warnings {
					self.build_logs.push(format!("  warning: {w}"));
				}
				for e in rep.errors {
					self.build_logs.push(format!("  error: {e}"));
				}
			}
			Err(e) => {
				self.build_logs.push(format!("check failed: {e}"));
			}
		}
	}

	/// Builds the project installer via `px_assembler` (PackageX) or external provider CLI.
	pub fn run_build_installer(&mut self) {
		let (Some(analysis), Some(draft)) = (self.current_analysis.clone(), self.config_draft.clone()) else {
			return;
		};
		if draft.selected_provider != InstallerProviderKind::PackageX {
			self.save_active_provider_config();
			self.build_logs.push(format!(
				"Provider '{}' configuration ready in {}.",
				draft.selected_provider.label(),
				analysis.root_dir.display()
			));
			return;
		}

		let px_path = analysis.root_dir.join("app.px");
		if !px_path.is_file() {
			self.save_active_provider_config();
		}
		let manifest = match px_spec::parse_file(&px_path) {
			Ok(m) => m,
			Err(e) => {
				self.build_logs.push(format!("Parse app.px failed: {e}"));
				return;
			}
		};
		let stub_path = resolve_stub_binary();
		let out_dir = analysis.root_dir.join("dist-installers");
		let target = draft
			.targets
			.first()
			.cloned()
			.unwrap_or_else(|| "exe".to_string());
		let opts = BuildOptions::default();

		match assemble_target(&target, &px_path, &manifest, &stub_path, &out_dir, &opts) {
			Ok(art) => {
				self.build_logs.push(format!(
					"Built [{}]: {} (SHA-256: {})",
					art.target_name,
					art.output_path.display(),
					art.installer_sha256
				));
				self.banner_message = Some(format!("Built {}", art.output_path.display()));
			}
			Err(e) => {
				self.build_logs.push(format!("Build failed: {e}"));
				self.banner_message = Some(format!("Build failed: {e}"));
			}
		}
	}

	/// Runs a Desktop sandboxed install test via `packx test` (or sibling `packx` binary).
	pub fn run_sandbox_test(&mut self) {
		let Some(root_dir) = self.current_analysis.as_ref().map(|a| a.root_dir.clone()) else {
			return;
		};
		let px_path = root_dir.join("app.px");
		if !px_path.is_file() {
			self.save_active_provider_config();
		}
		let packx_bin = resolve_sibling_bin("packx");
		match std::process::Command::new(&packx_bin)
			.arg("test")
			.arg(&px_path)
			.current_dir(&root_dir)
			.output()
		{
			Ok(out) => {
				let stdout = String::from_utf8_lossy(&out.stdout);
				let stderr = String::from_utf8_lossy(&out.stderr);
				for line in stdout.lines().chain(stderr.lines()) {
					if !line.trim().is_empty() {
						self.build_logs.push(line.to_string());
					}
				}
				self.banner_message = Some(if out.status.success() {
					"Desktop sandbox test passed.".to_string()
				} else {
					"Sandbox test failed (see logs).".to_string()
				});
			}
			Err(e) => {
				self.build_logs.push(format!("Failed spawning '{}': {e}", packx_bin.display()));
			}
		}
	}

	/// Routes keyboard input to the currently focused Studio text field.
	fn handle_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
		let Some(field) = self.active_field else {
			return;
		};
		let key = event.keystroke.key.as_str();
		if key == "escape" {
			self.active_field = None;
			cx.notify();
			return;
		}
		if key == "enter" {
			if field == ActiveField::FileManagerPath {
				let target = PathBuf::from(self.file_manager.path_input.trim());
				self.file_manager.navigate_to(target);
			}
			self.active_field = None;
			cx.notify();
			return;
		}

		// Handle paste (Ctrl+V / Cmd+V)
		if (event.keystroke.modifiers.control || event.keystroke.modifiers.platform) && key == "v" {
			if let Some(clip) = cx.read_from_clipboard().and_then(|c| c.text()) {
				self.mutate_active_field(field, |s| s.push_str(&clip));
				if field == ActiveField::FileManagerFilter {
					self.file_manager.refresh();
				}
				cx.notify();
			}
			return;
		}

		if key == "backspace" {
			self.mutate_active_field(field, |s| {
				s.pop();
			});
			if field == ActiveField::FileManagerFilter {
				self.file_manager.refresh();
			}
			cx.notify();
			return;
		}

		if let Some(ref ch) = event.keystroke.key_char {
			if !event.keystroke.modifiers.control && !event.keystroke.modifiers.platform {
				self.mutate_active_field(field, |s| s.push_str(ch));
				if field == ActiveField::FileManagerFilter {
					self.file_manager.refresh();
				}
				cx.notify();
			}
		}
	}

	fn mutate_active_field<F: FnOnce(&mut String)>(&mut self, field: ActiveField, f: F) {
		match field {
			ActiveField::SearchProjects => f(&mut self.project_search),
			ActiveField::FileManagerPath => f(&mut self.file_manager.path_input),
			ActiveField::FileManagerFilter => f(&mut self.file_manager.filter),
			ActiveField::ProjectName => {
				if let Some(d) = &mut self.config_draft {
					f(&mut d.project_name);
				}
			}
			ActiveField::AppVersion => {
				if let Some(d) = &mut self.config_draft {
					f(&mut d.version);
				}
			}
			ActiveField::Publisher => {
				if let Some(d) = &mut self.config_draft {
					f(&mut d.publisher);
				}
			}
			ActiveField::AppId => {
				if let Some(d) = &mut self.config_draft {
					f(&mut d.app_id);
				}
			}
			ActiveField::InstallDir => {
				if let Some(d) = &mut self.config_draft {
					f(&mut d.install_dir);
				}
			}
			ActiveField::UiWindowTitle => {
				if let Some(u) = &mut self.ui_designer {
					f(&mut u.window_title);
				}
			}
			ActiveField::UiWelcomeHeading => {
				if let Some(u) = &mut self.ui_designer {
					f(&mut u.welcome_heading);
				}
			}
		}
	}
}

impl Render for PackageXStudio {
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let content = match self.screen {
			StudioScreen::Selector => self.render_project_selector(window, cx).into_any_element(),
			StudioScreen::Editor => self.render_studio_editor(window, cx).into_any_element(),
		};

		div()
			.id("studio-root")
			.track_focus(&self.focus_handle)
			.relative()
			.size_full()
			.bg(rgb(0x1b1c22))
			.on_key_down(cx.listener(|this, ev, window, cx| {
				this.handle_key_down(ev, window, cx);
			}))
			.child(content)
			.when(self.file_manager.open, |el| {
				el.child(self.render_file_manager_modal(window, cx))
			})
	}
}

fn resolve_sibling_bin(base: &str) -> PathBuf {
	let suffix = if cfg!(windows) { ".exe" } else { "" };
	let fname = format!("{base}{suffix}");
	if let Ok(cur) = std::env::current_exe() {
		if let Some(dir) = cur.parent() {
			let sib = dir.join(&fname);
			if sib.is_file() {
				return sib;
			}
		}
	}
	PathBuf::from(&fname)
}

fn resolve_stub_binary() -> PathBuf {
	let sib = resolve_sibling_bin("px-stub");
	if sib.is_file() {
		return sib;
	}
	let suffix = if cfg!(windows) { ".exe" } else { "" };
	PathBuf::from(format!("target/debug/px-stub{suffix}"))
}

fn main() {
	let initial_project = std::env::args().nth(1).map(PathBuf::from);
	application().run(move |cx: &mut App| {
		let bounds = Bounds::centered(None, size(px(1220.0), px(760.0)), cx);
		cx.open_window(
			WindowOptions {
				window_bounds: Some(WindowBounds::Windowed(bounds)),
				..Default::default()
			},
			move |_, cx| cx.new(|cx| PackageXStudio::new(initial_project.clone(), cx)),
		)
		.detach_and_log_err(cx);
		cx.activate(true);
	});
}
