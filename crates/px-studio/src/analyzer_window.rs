//! Dedicated native GPUI window displayed while analyzing a selected project folder
//! ("Analyzing..."), streaming real multi-stage progress from `px-analyzer` at 60fps via `wl_animate`.

use crate::PackageXStudio;
use gpui::{
	div, prelude::*, px, rgb, Bounds, Context, FontWeight, SharedString, WeakEntity, Window,
	WindowBounds, WindowHandle, WindowOptions,
};
use px_analyzer::{analyze_project_with_progress, AnalysisProgress, ProjectAnalysis};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};
use wl_animate::{Easing, FrameClock, Tween};

enum WorkerEvent {
	Progress(AnalysisProgress),
	Finished(Result<ProjectAnalysis, String>),
}

/// Separate OS window showing step-by-step folder analysis progress and live findings.
pub struct AnalyzingWindow {
	studio: WeakEntity<PackageXStudio>,
	main_window: Option<WindowHandle<PackageXStudio>>,
	folder_path: PathBuf,
	rx: Receiver<WorkerEvent>,
	current_stage: usize,
	stage_title: String,
	stage_detail: String,
	target_pct: f64,
	progress_tween: Tween<f64>,
	clock: FrameClock,
	started_at: Instant,
	completed_at: Option<Instant>,
	finished_analysis: Option<ProjectAnalysis>,
	error_msg: Option<String>,
	handed_off: bool,
}

impl AnalyzingWindow {
	pub fn new(
		studio: WeakEntity<PackageXStudio>,
		main_window: Option<WindowHandle<PackageXStudio>>,
		folder_path: PathBuf,
	) -> Self {
		let (tx, rx) = mpsc::channel();
		let scan_dir = folder_path.clone();

		std::thread::spawn(move || {
			let res = analyze_project_with_progress(&scan_dir, |prog| {
				let _ = tx.send(WorkerEvent::Progress(prog));
				// Brief yield so fast SSD scans still surface readable stage transitions in UI.
				std::thread::sleep(Duration::from_millis(65));
			});
			let _ = tx.send(WorkerEvent::Finished(res));
		});

		Self {
			studio,
			main_window,
			folder_path,
			rx,
			current_stage: 1,
			stage_title: "Preparing analyzer workspace...".to_string(),
			stage_detail: "Scanning project files...".to_string(),
			target_pct: 10.0,
			progress_tween: Tween::new(0.0, 12.0, Duration::from_millis(240), Easing::EaseOutCubic),
			clock: FrameClock::sixty_fps(),
			started_at: Instant::now(),
			completed_at: None,
			finished_analysis: None,
			error_msg: None,
			handed_off: false,
		}
	}

	fn poll_worker(&mut self) {
		while let Ok(ev) = self.rx.try_recv() {
			match ev {
				WorkerEvent::Progress(p) => {
					self.current_stage = p.stage_index;
					self.stage_title = p.stage_title;
					self.stage_detail = p.detail;
					let cur_val = self.progress_tween.value();
					self.target_pct = p.percent as f64;
					self.progress_tween = Tween::new(
						cur_val,
						self.target_pct,
						Duration::from_millis(220),
						Easing::EaseOutCubic,
					);
				}
				WorkerEvent::Finished(Ok(analysis)) => {
					let cur_val = self.progress_tween.value();
					self.current_stage = 6;
					self.stage_title = format!(
						"Complete: {} ({})",
						analysis.project_name,
						analysis.tech_stack.label()
					);
					self.stage_detail = format!(
						"{} cache(s) · {} binary(s) · {} script(s) · {} installer(s)",
						analysis.cache_dirs.len(),
						analysis.binaries.len(),
						analysis.scripts.len(),
						analysis.existing_installers.len()
					);
					self.target_pct = 100.0;
					self.progress_tween = Tween::new(
						cur_val,
						100.0,
						Duration::from_millis(220),
						Easing::EaseOutCubic,
					);
					self.finished_analysis = Some(analysis);
					self.completed_at = Some(Instant::now());
				}
				WorkerEvent::Finished(Err(err)) => {
					self.error_msg = Some(err);
					self.completed_at = Some(Instant::now());
				}
			}
		}

		let elapsed = self.started_at.elapsed();
		if let Some(frame) = self.clock.tick(elapsed) {
			self.progress_tween.advance(frame.delta);
		}
	}
}

impl Render for AnalyzingWindow {
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		self.poll_worker();

		// Hand off analysis and close this window once completion settle time elapses.
		if !self.handed_off {
			if let (Some(done_at), Some(analysis)) = (self.completed_at, self.finished_analysis.as_ref()) {
				if done_at.elapsed() >= Duration::from_millis(360) {
					self.handed_off = true;
					let cloned = analysis.clone();
					if let Some(studio) = self.studio.upgrade() {
						studio.update(cx, |s, cx| {
							s.finish_analyzing_project(cloned, cx);
						});
					}
					if let Some(main_win) = self.main_window {
						let _ = main_win.update(cx, |_, win, _| {
							win.activate_window();
						});
					}
					window.remove_window();
					return div().size_full().bg(rgb(0x16171e));
				}
			}
		}

		if self.error_msg.is_none() && !self.handed_off {
			cx.on_next_frame(window, |_, _, cx| {
				cx.notify();
			});
		}

		let pct = self.progress_tween.value().clamp(0.0, 100.0) as f32;
		let stages = [
			"Inspecting Git repository (.git)",
			"Detecting language stack & frameworks",
			"Scanning build & cache directories",
			"Inspecting compiled binaries (goblin PE/ELF/Mach-O)",
			"Scanning scripts & cross-OS script parity",
			"Detecting installer configs & host provider tools",
		];

		div()
			.size_full()
			.bg(rgb(0x16171e))
			.text_color(rgb(0xe8eaf0))
			.p_5()
			.flex()
			.flex_col()
			.justify_between()
			.child(
				div()
					.flex()
					.flex_col()
					.gap_3()
					.child(
						div()
							.flex()
							.items_center()
							.justify_between()
							.child(
								div()
									.flex()
									.items_center()
									.gap_2()
									.child(
										div()
											.px_2()
											.py_1()
											.rounded_sm()
											.bg(rgb(0xe05a47))
											.text_xs()
											.font_weight(FontWeight::BOLD)
											.text_color(rgb(0xffffff))
											.child("PX"),
									)
									.child(
										div()
											.text_base()
											.font_weight(FontWeight::SEMIBOLD)
											.child("Analysing Project Folder..."),
									),
							)
							.child(
								div()
									.text_xs()
									.font_weight(FontWeight::BOLD)
									.text_color(rgb(0xe05a47))
									.child(format!("{pct:.0}%")),
							),
					)
					.child(
						div()
							.px_3()
							.py_2()
							.rounded_sm()
							.bg(rgb(0x111218))
							.border_1()
							.border_color(rgb(0x272a36))
							.text_xs()
							.text_color(rgb(0x9ca3b8))
							.child(self.folder_path.display().to_string()),
					)
					// Animated wl_animate progress track
					.child(
						div()
							.w_full()
							.h(px(10.0))
							.rounded_full()
							.bg(rgb(0x242734))
							.overflow_hidden()
							.child(
								div()
									.h_full()
									.w(px(4.9 * pct))
									.rounded_full()
									.bg(rgb(0xe05a47)),
							),
					)
					.child(
						div()
							.flex()
							.flex_col()
							.gap_1()
							.child(
								div()
									.text_xs()
									.font_weight(FontWeight::SEMIBOLD)
									.text_color(rgb(0xf2f4f8))
									.child(self.stage_title.clone()),
							)
							.child(
								div()
									.text_xs()
									.text_color(rgb(0x8c92a4))
									.child(self.stage_detail.clone()),
							),
					)
					// Stage checklist
					.child(
						div()
							.p_3()
							.rounded_md()
							.bg(rgb(0x1c1e27))
							.border_1()
							.border_color(rgb(0x282b38))
							.flex()
							.flex_col()
							.gap_1()
							.children(stages.into_iter().enumerate().map(|(i, label)| {
								let step_num = i + 1;
								let done = self.finished_analysis.is_some() || step_num < self.current_stage;
								let active = self.finished_analysis.is_none() && step_num == self.current_stage;
								let icon = if done { "✓" } else if active { "●" } else { "○" };
								let fg = if done {
									rgb(0x9be29b)
								} else if active {
									rgb(0xf5a97f)
								} else {
									rgb(0x6e7487)
								};
								div()
									.flex()
									.items_center()
									.gap_2()
									.text_xs()
									.text_color(fg)
									.child(icon)
									.child(label)
							})),
					),
			)
			.when_some(self.error_msg.clone(), |el, err| {
				el.child(
					div()
						.p_3()
						.rounded_sm()
						.bg(rgb(0x3a1f24))
						.border_1()
						.border_color(rgb(0xe05a47))
						.flex()
						.items_center()
						.justify_between()
						.gap_2()
						.child(div().text_xs().text_color(rgb(0xf5a6a6)).child(err))
						.child(
							div()
								.id("an-close-err")
								.px_3()
								.py_1()
								.rounded_sm()
								.bg(rgb(0xe05a47))
								.cursor_pointer()
								.text_xs()
								.text_color(rgb(0xffffff))
								.on_click(|_, window, _| window.remove_window())
								.child("Close"),
						),
				)
			})
	}
}

/// Spawns a dedicated centered GPUI window that runs folder analysis and opens the Studio editor.
pub fn open_analyzing_window(
	studio_entity: WeakEntity<PackageXStudio>,
	main_window: Option<WindowHandle<PackageXStudio>>,
	folder_path: PathBuf,
	cx: &mut gpui::App,
) {
	let bounds = Bounds::centered(None, gpui::size(px(540.0), px(390.0)), cx);
	let studio_for_view = studio_entity.clone();
	let task = cx.open_window(
		WindowOptions {
			window_bounds: Some(WindowBounds::Windowed(bounds)),
			titlebar: Some(gpui::TitlebarOptions {
				title: Some(SharedString::from("Analysing Project Folder — PackageX Studio")),
				..Default::default()
			}),
			focus: true,
			..Default::default()
		},
		move |_, cx| {
			cx.new(|_| AnalyzingWindow::new(studio_for_view.clone(), main_window, folder_path.clone()))
		},
	);

	cx.spawn(async move |cx| {
		if let Ok(handle) = task.await {
			if let Some(studio) = studio_entity.upgrade() {
				let _ = studio.update(cx, |s, _| {
					s.analyzer_window = Some(handle);
				});
			}
		}
	})
	.detach();
}
