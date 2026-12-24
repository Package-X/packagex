//! `px-studio` (`packx-studio`) — Multi-window GPUI desktop studio for PackageX:
//! - Window 1 (Main Studio): DaVinci Resolve-style Project Selector <-> 7-Tab Main Editor
//!   covering all of PackageX (Overview, Package & Targets, Steps & Download/Helper-EXE Pipeline,
//!   Scripts & Cross-OS Languages, Visual `.pxs` UI Editor + `wl_animate`, Security/Signing/Updater,
//!   Build/Inspect/Sandbox).
//! - Window 2 (File Manager): Standalone "Where is your Project?" File Manager with right-click menu.
//! - Window 3 (Analyzing): Standalone 6-stage live "Analysing Project Folder..." progress window.

mod analyzer_window;
mod editor;
mod editor_steps_scripts;
mod editor_ui_designer;
mod file_manager;
mod selector;
mod state;
mod text_edit;

use analyzer_window::{open_analyzing_window, AnalyzingWindow};
use file_manager::{open_file_manager_window, FileManagerWindow};
use gpui::{
	div, prelude::*, px, rgb, size, App, Bounds, Context, FocusHandle, Focusable, KeyDownEvent,
	SharedString, TitlebarOptions, Window, WindowBounds, WindowHandle, WindowOptions,
};
use gpui_platform::application;
use px_analyzer::{scaffold_provider_config, InstallerProviderKind, ProjectAnalysis};
use px_assembler::{assemble_target, BuildOptions};
use std::path::PathBuf;
use state::{
	card_from_analysis, default_home_dir, load_saved_projects, save_projects, ActiveField,
	EditorTab, LauncherTab, ProjectCardEntry, ProjectConfigDraft, StudioScreen, UiDesignerState,
};
use text_edit::{TextEditState, TextKeyOutcome};

/// Root GPUI view managing the Project Selector, Main Studio Editor, and child OS windows.
pub struct PackageXStudio {
	pub screen: StudioScreen,
	pub launcher_tab: LauncherTab,
	pub editor_tab: EditorTab,
	pub projects: Vec<ProjectCardEntry>,
	pub selected_project_idx: Option<usize>,
	pub selector_grid_view: bool,
	pub project_search: String,
	pub last_browse_dir: PathBuf,
	pub main_window: Option<WindowHandle<PackageXStudio>>,
	pub fm_window: Option<WindowHandle<FileManagerWindow>>,
	pub analyzer_window: Option<WindowHandle<AnalyzingWindow>>,
	pub current_analysis: Option<ProjectAnalysis>,
	pub config_draft: Option<ProjectConfigDraft>,
	pub ui_designer: Option<UiDesignerState>,
	pub last_built_artifact: Option<PathBuf>,
	pub build_logs: Vec<String>,
	pub banner_message: Option<String>,
	pub active_field: Option<ActiveField>,
	pub text_edit: TextEditState,
	pub focus_handle: FocusHandle,
}

impl Focusable for PackageXStudio {
	fn focus_handle(&self, _cx: &App) -> FocusHandle {
		self.focus_handle.clone()
	}
}

impl PackageXStudio {
	pub fn new(cx: &mut Context<Self>) -> Self {
		let projects = load_saved_projects();
		let selected_project_idx = if projects.is_empty() { None } else { Some(0) };
		let initial_dir = std::env::current_dir().unwrap_or_else(|_| default_home_dir());

		Self {
			screen: StudioScreen::Selector,
			launcher_tab: LauncherTab::Local,
			editor_tab: EditorTab::Overview,
			projects,
			selected_project_idx,
			selector_grid_view: true,
			project_search: String::new(),
			last_browse_dir: initial_dir,
			main_window: None,
			fm_window: None,
			analyzer_window: None,
			current_analysis: None,
			config_draft: None,
			ui_designer: None,
			last_built_artifact: None,
			build_logs: vec!["PackageX Studio ready.".to_string()],
			banner_message: None,
			active_field: None,
			text_edit: TextEditState::default(),
			focus_handle: cx.focus_handle(),
		}
	}

	/// Focuses a Studio text field and initializes caret/selection (`select_all` on double-click).
	pub fn focus_field(
		&mut self,
		field: ActiveField,
		window: &mut Window,
		cx: &mut Context<Self>,
		select_all: bool,
	) {
		self.active_field = Some(field);
		let mut snapshot = String::new();
		self.with_field_mut(field, |s| snapshot = s.clone());
		if select_all {
			self.text_edit.select_all(&snapshot);
		} else {
			self.text_edit.focus_end(&snapshot);
		}
		window.focus(&self.focus_handle, cx);
		cx.notify();
	}

	/// Opens (or activates) the separate native GPUI File Manager OS window.
	pub fn open_file_manager(&mut self, cx: &mut Context<Self>) {
		let weak = cx.weak_entity();
		let start_dir = self
			.current_analysis
			.as_ref()
			.map(|a| a.root_dir.clone())
			.unwrap_or_else(|| self.last_browse_dir.clone());
		let existing = self.fm_window;
		open_file_manager_window(weak, start_dir, existing, cx);
	}

	/// Launches the separate native "Analysing..." GPUI window for `dir`.
	pub fn begin_analyzing_folder(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
		if !dir.is_dir() {
			self.banner_message = Some(format!("Folder does not exist: {}", dir.display()));
			cx.notify();
			return;
		}
		self.last_browse_dir = dir.clone();
		if let Some(prev) = self.analyzer_window.take() {
			let _ = prev.update(cx, |_, win, _| win.remove_window());
		}
		let weak = cx.weak_entity();
		let main_win = self.main_window;
		open_analyzing_window(weak, main_win, dir, cx);
	}

	/// Receives finished `ProjectAnalysis` from `AnalyzingWindow`, updates the launcher registry,
	/// and opens the 7-tab Main Studio Editor.
	pub fn finish_analyzing_project(&mut self, analysis: ProjectAnalysis, cx: &mut Context<Self>) {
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
				"Stack: {} | Caches: {} | Binaries: {} | Scripts: {} | Installers: {}",
				analysis.tech_stack.label(),
				analysis.cache_dirs.len(),
				analysis.binaries.len(),
				analysis.scripts.len(),
				analysis.existing_installers.len()
			),
		];
		for gap in &analysis.script_gaps {
			self.build_logs.push(format!("Script parity note: {gap}"));
		}
		self.current_analysis = Some(analysis);
		self.config_draft = Some(draft);
		self.ui_designer = Some(ui);
		self.screen = StudioScreen::Editor;
		self.active_field = None;
		self.analyzer_window = None;
		cx.notify();
	}

	/// Returns from Part 2 Editor back to Part 1 DaVinci-style Project Selector.
	pub fn return_to_selector(&mut self) {
		self.screen = StudioScreen::Selector;
		self.active_field = None;
		self.banner_message = None;
	}

	/// Saves or generates configuration files for the active installer provider (`app.px`, `wizard.pxs`, `.nsi`, etc.).
	pub fn save_active_provider_config(&mut self) {
		let (Some(analysis), Some(draft)) = (&self.current_analysis, &self.config_draft) else {
			return;
		};
		let res = match draft.selected_provider {
			InstallerProviderKind::PackageX => draft.save_app_px(analysis).map(|p| {
				let mut out = vec![p];
				if let Some(ui) = &self.ui_designer {
					if let Ok(pxs) = ui.save_wizard_pxs(&analysis.root_dir) {
						out.push(pxs);
					}
				}
				out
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
				self.build_logs.push(format!("Saved provider config: {joined}"));
				if let Ok(updated) = px_analyzer::analyze_project(&analysis.root_dir) {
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

	/// Runs `px_spec::parse_file` + `px_spec::lint` + `.pxs` validation on `app.px`.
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

	/// Builds all configured installer targets via `px_assembler` (or writes external provider files).
	pub fn run_build_installer(&mut self) {
		let (Some(analysis), Some(draft)) = (self.current_analysis.clone(), self.config_draft.clone()) else {
			return;
		};
		self.save_active_provider_config();
		if draft.selected_provider != InstallerProviderKind::PackageX {
			self.build_logs.push(format!(
				"Provider '{}' configuration saved in {}.",
				draft.selected_provider.label(),
				analysis.root_dir.display()
			));
			return;
		}

		let px_path = analysis.root_dir.join("app.px");
		let manifest = match px_spec::parse_file(&px_path) {
			Ok(m) => m,
			Err(e) => {
				self.build_logs.push(format!("Parse app.px failed: {e}"));
				return;
			}
		};
		let stub_path = resolve_stub_binary();
		let out_dir = analysis.root_dir.join("dist-installers");
		let opts = BuildOptions::default();

		for target in &draft.targets {
			match assemble_target(target, &px_path, &manifest, &stub_path, &out_dir, &opts) {
				Ok(art) => {
					self.last_built_artifact = Some(art.output_path.clone());
					self.build_logs.push(format!(
						"Built [{}]: {} (SHA-256: {})",
						art.target_name,
						art.output_path.display(),
						art.installer_sha256
					));
					self.banner_message = Some(format!("Built {}", art.output_path.display()));
				}
				Err(e) => {
					self.build_logs.push(format!("Build [{target}] failed: {e}"));
					self.banner_message = Some(format!("Build [{target}] failed: {e}"));
				}
			}
		}
	}

	/// Runs `-packagex-detail` equivalent inspection on the most recently built installer binary.
	pub fn run_inspect_built_installer(&mut self) {
		let Some(ref art_path) = self.last_built_artifact else {
			self.build_logs.push("No built installer artifact yet — run Build Targets first.".to_string());
			return;
		};
		let packx_bin = resolve_sibling_bin("packx");
		match std::process::Command::new(&packx_bin)
			.arg("inspect")
			.arg(art_path)
			.output()
		{
			Ok(out) => {
				for line in String::from_utf8_lossy(&out.stdout)
					.lines()
					.chain(String::from_utf8_lossy(&out.stderr).lines())
				{
					self.build_logs.push(line.to_string());
				}
			}
			Err(e) => {
				self.build_logs.push(format!("Inspect failed ({}): {e}", packx_bin.display()));
			}
		}
	}

	/// Runs a Desktop sandboxed install test via `packx test`.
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

	/// Routes full QoL keyboard input (`Ctrl+A/C/X/V`, selection, word jumps, multiline) to active field.
	fn handle_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
		let Some(field) = self.active_field else {
			return;
		};
		let multiline = field == ActiveField::ScriptEditorContent;
		let mut edit_state = self.text_edit.clone();
		let mut outcome = TextKeyOutcome::Unhandled;

		self.with_field_mut(field, |text| {
			outcome = edit_state.handle_key_event(event, text, multiline, cx);
		});
		self.text_edit = edit_state;

		match outcome {
			TextKeyOutcome::Escape => {
				self.active_field = None;
				cx.notify();
			}
			TextKeyOutcome::Submit => {
				if !multiline {
					self.active_field = None;
				}
				cx.notify();
			}
			TextKeyOutcome::Edited => {
				if matches!(
					field,
					ActiveField::UiWidgetText | ActiveField::UiWidgetLabel | ActiveField::UiWidgetBind
				) {
					if let Some(u) = &mut self.ui_designer {
						u.sync_selected_widget_props();
					}
				}
				cx.notify();
			}
			TextKeyOutcome::CursorMoved => {
				cx.notify();
			}
			TextKeyOutcome::Unhandled => {}
		}
	}

	fn with_field_mut<F: FnOnce(&mut String)>(&mut self, field: ActiveField, f: F) {
		match field {
			ActiveField::SearchProjects => f(&mut self.project_search),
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
			ActiveField::TemplateName => {
				if let Some(d) = &mut self.config_draft {
					f(&mut d.template);
				}
			}
			ActiveField::AppExe => {
				if let Some(d) = &mut self.config_draft {
					f(&mut d.app_exe);
				}
			}
			ActiveField::BinExports => {
				if let Some(d) = &mut self.config_draft {
					f(&mut d.bin_exports);
				}
			}
			ActiveField::InstallDir => {
				if let Some(d) = &mut self.config_draft {
					f(&mut d.install_dir);
				}
			}
			ActiveField::AddToPath => {
				if let Some(d) = &mut self.config_draft {
					f(&mut d.add_to_path);
				}
			}
			ActiveField::StepId => with_selected_step_mut(self, |s| f(&mut s.id)),
			ActiveField::StepLabel => with_selected_step_mut(self, |s| f(&mut s.label)),
			ActiveField::StepSource => with_selected_step_mut(self, |s| f(&mut s.source)),
			ActiveField::StepTarget => with_selected_step_mut(self, |s| f(&mut s.target)),
			ActiveField::StepEntry => with_selected_step_mut(self, |s| f(&mut s.entry)),
			ActiveField::StepUiState => with_selected_step_mut(self, |s| f(&mut s.ui_state)),
			ActiveField::StepBefore => with_selected_step_mut(self, |s| f(&mut s.before)),
			ActiveField::StepAfter => with_selected_step_mut(self, |s| f(&mut s.after)),
			ActiveField::StepCheckCmd => with_selected_step_mut(self, |s| f(&mut s.check_cmd)),
			ActiveField::StepMinVersion => with_selected_step_mut(self, |s| f(&mut s.min_version)),
			ActiveField::StepDownloadUrl => with_selected_step_mut(self, |s| f(&mut s.on_missing_url)),
			ActiveField::StepDownloadSha256 => with_selected_step_mut(self, |s| f(&mut s.on_missing_sha256)),
			ActiveField::DownloadStepId => {
				if let Some(d) = &mut self.config_draft {
					f(&mut d.download_step_id);
				}
			}
			ActiveField::DownloadStepUrl => {
				if let Some(d) = &mut self.config_draft {
					f(&mut d.download_step_url);
				}
			}
			ActiveField::DownloadStepSha256 => {
				if let Some(d) = &mut self.config_draft {
					f(&mut d.download_step_sha256);
				}
			}
			ActiveField::ScriptWinExt => {
				if let Some(d) = &mut self.config_draft {
					f(&mut d.script_policy.windows_ext);
				}
			}
			ActiveField::ScriptLinuxExt => {
				if let Some(d) = &mut self.config_draft {
					f(&mut d.script_policy.linux_ext);
				}
			}
			ActiveField::ScriptMacExt => {
				if let Some(d) = &mut self.config_draft {
					f(&mut d.script_policy.macos_ext);
				}
			}
			ActiveField::ScriptCustomExt => {
				if let Some(d) = &mut self.config_draft {
					f(&mut d.script_policy.custom_ext);
				}
			}
			ActiveField::ScriptEditorContent => {
				if let Some(d) = &mut self.config_draft {
					f(&mut d.script_editor_content);
				}
			}
			ActiveField::UiWindowTitle => {
				if let Some(u) = &mut self.ui_designer {
					f(&mut u.window_title);
				}
			}
			ActiveField::UiWindowWidth => {
				if let Some(u) = &mut self.ui_designer {
					f(&mut u.window_width);
				}
			}
			ActiveField::UiWindowHeight => {
				if let Some(u) = &mut self.ui_designer {
					f(&mut u.window_height);
				}
			}
			ActiveField::UiNewScreenName => {
				if let Some(u) = &mut self.ui_designer {
					f(&mut u.new_screen_name);
				}
			}
			ActiveField::UiWidgetText => {
				if let Some(u) = &mut self.ui_designer {
					f(&mut u.widget_text_buf);
				}
			}
			ActiveField::UiWidgetLabel => {
				if let Some(u) = &mut self.ui_designer {
					f(&mut u.widget_label_buf);
				}
			}
			ActiveField::UiWidgetBind => {
				if let Some(u) = &mut self.ui_designer {
					f(&mut u.widget_bind_buf);
				}
			}
			ActiveField::SecurityRecoveryContact => {
				if let Some(d) = &mut self.config_draft {
					f(&mut d.recovery_contact);
				}
			}
			ActiveField::SecurityRecoveryPubkey => {
				if let Some(d) = &mut self.config_draft {
					f(&mut d.recovery_pubkey);
				}
			}
			ActiveField::UpdaterFeedUrl => {
				if let Some(d) = &mut self.config_draft {
					f(&mut d.updater_feed_url);
				}
			}
			ActiveField::UpdaterVersionPath => {
				if let Some(d) = &mut self.config_draft {
					f(&mut d.updater_version_path);
				}
			}
			ActiveField::UpdaterDownloadUrlPath => {
				if let Some(d) = &mut self.config_draft {
					f(&mut d.updater_download_url_path);
				}
			}
			ActiveField::UpdaterSha256Path => {
				if let Some(d) = &mut self.config_draft {
					f(&mut d.updater_sha256_path);
				}
			}
		}
	}
}

fn with_selected_step_mut<F: FnOnce(&mut state::EditableStep)>(studio: &mut PackageXStudio, f: F) {
	if let Some(d) = &mut studio.config_draft {
		if let Some(step) = d.steps.get_mut(d.selected_step_idx) {
			f(step);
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
	}
}

pub(crate) fn resolve_sibling_bin(base: &str) -> PathBuf {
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

pub(crate) fn resolve_stub_binary() -> PathBuf {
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
		let bounds = Bounds::centered(None, size(px(1260.0), px(790.0)), cx);
		let task = cx.open_window(
			WindowOptions {
				window_bounds: Some(WindowBounds::Windowed(bounds)),
				titlebar: Some(TitlebarOptions {
					title: Some(SharedString::from("PackageX Studio 2.4")),
					..Default::default()
				}),
				..Default::default()
			},
			move |_, cx| cx.new(|cx| PackageXStudio::new(cx)),
		);

		cx.spawn(async move |cx| {
			if let Ok(handle) = task.await {
				let _ = handle.update(cx, |studio, _, cx| {
					studio.main_window = Some(handle);
					if let Some(path) = initial_project {
						studio.begin_analyzing_folder(path, cx);
					}
				});
			}
		})
		.detach();
		cx.activate(true);
	});
}
