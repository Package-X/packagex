//! Custom all-rounder File Manager modal ("Where is your Project?") rendered purely in GPUI
//! so folder selection and project discovery behave identically across Windows, Linux, and macOS.

use crate::state::{default_desktop_dir, default_documents_dir, default_downloads_dir, default_home_dir, ActiveField};
use crate::PackageXStudio;
use gpui::{
	div, prelude::*, px, rgb, rgba, ClickEvent, Context, ElementId, FontWeight, SharedString,
	Window,
};

impl PackageXStudio {
	/// Renders the "Where is your Project?" custom File Manager modal overlay when open.
	pub fn render_file_manager_modal(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let current_dir_str = self.file_manager.current_dir.display().to_string();
		let selected_str = self.file_manager.selected_dir.display().to_string();
		let path_input = self.file_manager.path_input.clone();
		let filter_val = self.file_manager.filter.clone();
		let err_opt = self.file_manager.error.clone();
		let drives = self.file_manager.drives.clone();
		let entries = self.file_manager.entries.clone();
		let path_focused = self.active_field == Some(ActiveField::FileManagerPath);
		let filter_focused = self.active_field == Some(ActiveField::FileManagerFilter);

		// Build breadcrumb segments for quick parent navigation.
		let mut crumbs: Vec<(String, std::path::PathBuf)> = Vec::new();
		let mut cursor = self.file_manager.current_dir.clone();
		loop {
			let label = cursor
				.file_name()
				.map(|n| n.to_string_lossy().to_string())
				.filter(|s| !s.is_empty())
				.unwrap_or_else(|| cursor.display().to_string());
			crumbs.push((label, cursor.clone()));
			let Some(p) = cursor.parent() else { break };
			if p == cursor {
				break;
			}
			cursor = p.to_path_buf();
		}
		crumbs.reverse();

		div()
			.id("fm-backdrop")
			.absolute()
			.inset_0()
			.bg(rgba(0x090a0dd8))
			.flex()
			.items_center()
			.justify_center()
			.on_click(cx.listener(|this, _, _, cx| {
				this.file_manager.open = false;
				cx.notify();
			}))
			.child(
				div()
					.id("fm-modal")
					.w(px(900.0))
					.h(px(560.0))
					.bg(rgb(0x1a1b22))
					.border_1()
					.border_color(rgb(0x323544))
					.rounded_lg()
					.shadow_lg()
					.flex()
					.flex_col()
					.overflow_hidden()
					.on_click(|_, _, cx| cx.stop_propagation())
					// Header bar: "Where is your Project?"
					.child(
						div()
							.h(px(48.0))
							.px_4()
							.bg(rgb(0x14151b))
							.border_b_1()
							.border_color(rgb(0x282b36))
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
											.text_color(rgb(0xffffff))
											.text_xs()
											.font_weight(FontWeight::BOLD)
											.child("+"),
									)
									.child(
										div()
											.text_base()
											.font_weight(FontWeight::SEMIBOLD)
											.text_color(rgb(0xf2f4f8))
											.child("Where is your Project?"),
									)
									.child(
										div()
											.text_xs()
											.text_color(rgb(0x8c92a4))
											.child("Custom All-Rounder File Manager"),
									),
							)
							.child(
								div()
									.id("fm-close-btn")
									.px_3()
									.py_1()
									.rounded_sm()
									.bg(rgb(0x242733))
									.hover(|s| s.bg(rgb(0x323646)))
									.cursor_pointer()
									.text_xs()
									.text_color(rgb(0xd0d4e0))
									.on_click(cx.listener(|this, _, _, cx| {
										this.file_manager.open = false;
										cx.notify();
									}))
									.child("Close"),
							),
					)
					// Path bar + Up + Filter
					.child(
						div()
							.px_4()
							.py_2()
							.bg(rgb(0x171820))
							.border_b_1()
							.border_color(rgb(0x262934))
							.flex()
							.items_center()
							.gap_2()
							.child(
								div()
									.id("fm-up-btn")
									.px_3()
									.py_1()
									.rounded_sm()
									.bg(rgb(0x242733))
									.hover(|s| s.bg(rgb(0x313545)))
									.cursor_pointer()
									.text_xs()
									.text_color(rgb(0xe0e3ec))
									.on_click(cx.listener(|this, _, _, cx| {
										this.file_manager.go_up();
										cx.notify();
									}))
									.child("↑ Up"),
							)
							.child(
								div()
									.id("fm-path-box")
									.flex_1()
									.px_3()
									.py_1()
									.rounded_sm()
									.bg(rgb(0x101116))
									.border_1()
									.border_color(if path_focused { rgb(0xe05a47) } else { rgb(0x2c303d) })
									.cursor_text()
									.text_xs()
									.text_color(rgb(0xdce0eb))
									.on_click(cx.listener(|this, _, window, cx| {
										this.active_field = Some(ActiveField::FileManagerPath);
										window.focus(&this.focus_handle, cx);
										cx.notify();
									}))
									.child(if path_input.is_empty() {
										current_dir_str.clone()
									} else if path_focused {
										format!("{path_input}|")
									} else {
										path_input
									}),
							)
							.child(
								div()
									.id("fm-go-btn")
									.px_3()
									.py_1()
									.rounded_sm()
									.bg(rgb(0x282c3a))
									.hover(|s| s.bg(rgb(0x363b4d)))
									.cursor_pointer()
									.text_xs()
									.text_color(rgb(0xe8ebf4))
									.on_click(cx.listener(|this, _, _, cx| {
										let target = std::path::PathBuf::from(this.file_manager.path_input.trim());
										this.file_manager.navigate_to(target);
										cx.notify();
									}))
									.child("Go"),
							)
							.child(
								div()
									.id("fm-filter-box")
									.w(px(190.0))
									.px_3()
									.py_1()
									.rounded_sm()
									.bg(rgb(0x101116))
									.border_1()
									.border_color(if filter_focused { rgb(0xe05a47) } else { rgb(0x2c303d) })
									.cursor_text()
									.text_xs()
									.text_color(if filter_val.is_empty() {
										rgb(0x6e7487)
									} else {
										rgb(0xdce0eb)
									})
									.on_click(cx.listener(|this, _, window, cx| {
										this.active_field = Some(ActiveField::FileManagerFilter);
										window.focus(&this.focus_handle, cx);
										cx.notify();
									}))
									.child(if filter_val.is_empty() {
										if filter_focused {
											"|".to_string()
										} else {
											"Filter folder...".to_string()
										}
									} else if filter_focused {
										format!("{filter_val}|")
									} else {
										filter_val
									}),
							),
					)
					// Clickable breadcrumbs
					.child(
						div()
							.px_4()
							.py_1()
							.bg(rgb(0x15161d))
							.border_b_1()
							.border_color(rgb(0x242732))
							.flex()
							.items_center()
							.gap_1()
							.overflow_hidden()
							.children(crumbs.into_iter().enumerate().map(|(idx, (label, path))| {
								let display = if idx == 0 { label } else { format!("/ {label}") };
								div()
									.id(ElementId::Name(SharedString::from(format!("crumb-{idx}"))))
									.px_1()
									.rounded_sm()
									.hover(|s| s.bg(rgb(0x262936)))
									.cursor_pointer()
									.text_xs()
									.text_color(rgb(0x9ca3b8))
									.on_click(cx.listener(move |this, _, _, cx| {
										this.file_manager.navigate_to(path.clone());
										cx.notify();
									}))
									.child(display)
							})),
					)
					// Body: Quick-places rail + Directory listing
					.child(
						div()
							.flex_1()
							.flex()
							.overflow_hidden()
							// Left quick places & drives
							.child(
								div()
									.w(px(195.0))
									.h_full()
									.bg(rgb(0x15161c))
									.border_r_1()
									.border_color(rgb(0x262934))
									.p_3()
									.flex()
									.flex_col()
									.gap_1()
									.child(
										div()
											.text_xs()
											.font_weight(FontWeight::BOLD)
											.text_color(rgb(0x7c8296))
											.pb_1()
											.child("PLACES"),
									)
									.child(self.fm_place_button("fm-home", "Home", default_home_dir(), cx))
									.child(self.fm_place_button("fm-desktop", "Desktop", default_desktop_dir(), cx))
									.child(self.fm_place_button("fm-downloads", "Downloads", default_downloads_dir(), cx))
									.child(self.fm_place_button("fm-documents", "Documents", default_documents_dir(), cx))
									.child(
										div()
											.pt_3()
											.pb_1()
											.text_xs()
											.font_weight(FontWeight::BOLD)
											.text_color(rgb(0x7c8296))
											.child("DRIVES / ROOTS"),
									)
									.children({
										let mut btns = Vec::with_capacity(drives.len());
										for (idx, drv) in drives.into_iter().enumerate() {
											let lbl = drv.display().to_string();
											btns.push(self.fm_place_button(&format!("fm-drv-{idx}"), &lbl, drv, cx));
										}
										btns
									}),
							)
							// Right scrollable entries list
							.child(
								div()
									.id("fm-entries-scroll")
									.flex_1()
									.h_full()
									.overflow_y_scroll()
									.p_3()
									.flex()
									.flex_col()
									.gap_1()
									.when_some(err_opt, |el, msg| {
										el.child(
											div()
												.p_2()
												.rounded_sm()
												.bg(rgb(0x3a1f24))
												.text_xs()
												.text_color(rgb(0xf5a6a6))
												.child(msg),
										)
									})
									.children(entries.into_iter().enumerate().map(|(idx, entry)| {
										let is_sel = self.file_manager.selected_dir == entry.path;
										let entry_path = entry.path.clone();
										let is_dir = entry.is_dir;
										let kind_tag = if is_dir { "DIR" } else { "FILE" };
										let size_txt = if is_dir {
											"Folder".to_string()
										} else {
											format_bytes(entry.size_bytes)
										};
										div()
											.id(ElementId::Name(SharedString::from(format!("fm-row-{idx}"))))
											.px_3()
											.py_1()
											.rounded_sm()
											.bg(if is_sel { rgb(0x2a2d3d) } else { rgb(0x1b1c24) })
											.border_1()
											.border_color(if is_sel { rgb(0xe05a47) } else { rgb(0x232632) })
											.hover(|s| s.bg(rgb(0x252836)))
											.cursor_pointer()
											.flex()
											.items_center()
											.justify_between()
											.on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
												let clicks = match ev {
													ClickEvent::Mouse(m) => m.down.click_count,
													_ => 1,
												};
												if is_dir {
													if clicks >= 2 {
														this.file_manager.navigate_to(entry_path.clone());
													} else {
														this.file_manager.selected_dir = entry_path.clone();
													}
												} else if let Some(parent) = entry_path.parent() {
													this.file_manager.selected_dir = parent.to_path_buf();
												}
												cx.notify();
											}))
											.child(
												div()
													.flex()
													.items_center()
													.gap_2()
													.child(
														div()
															.px_1()
															.rounded_sm()
															.bg(if is_dir { rgb(0x263248) } else { rgb(0x2a2a33) })
															.text_xs()
															.text_color(if is_dir { rgb(0x8ec5ff) } else { rgb(0xa3a9ba) })
															.child(kind_tag),
													)
													.child(
														div()
															.text_sm()
															.text_color(rgb(0xe8ebf4))
															.child(entry.name),
													)
													.when_some(entry.badge, |el, b| {
														el.child(
															div()
																.px_2()
																.rounded_sm()
																.bg(rgb(0x2b362b))
																.text_xs()
																.text_color(rgb(0x9be29b))
																.child(b),
														)
													}),
											)
											.child(
												div()
													.text_xs()
													.text_color(rgb(0x7c8296))
													.child(size_txt),
											)
									})),
							),
					)
					// Footer: Selected Folder + Cancel / Select This Folder
					.child(
						div()
							.h(px(54.0))
							.px_4()
							.bg(rgb(0x14151b))
							.border_t_1()
							.border_color(rgb(0x282b36))
							.flex()
							.items_center()
							.justify_between()
							.child(
								div()
									.text_xs()
									.text_color(rgb(0x9ca3b8))
									.child(format!("Selected Folder: {selected_str}")),
							)
							.child(
								div()
									.flex()
									.items_center()
									.gap_2()
									.child(
										div()
											.id("fm-cancel-btn")
											.px_4()
											.py_1()
											.rounded_md()
											.bg(rgb(0x242733))
											.hover(|s| s.bg(rgb(0x323646)))
											.cursor_pointer()
											.text_sm()
											.text_color(rgb(0xd4d8e4))
											.on_click(cx.listener(|this, _, _, cx| {
												this.file_manager.open = false;
												cx.notify();
											}))
											.child("Cancel"),
									)
									.child(
										div()
											.id("fm-select-btn")
											.px_4()
											.py_1()
											.rounded_md()
											.bg(rgb(0xe05a47))
											.hover(|s| s.bg(rgb(0xed6b58)))
											.cursor_pointer()
											.text_sm()
											.font_weight(FontWeight::SEMIBOLD)
											.text_color(rgb(0xffffff))
											.on_click(cx.listener(|this, _, _, cx| {
												let chosen = this.file_manager.selected_dir.clone();
												this.file_manager.open = false;
												this.open_project_folder(&chosen);
												cx.notify();
											}))
											.child("Select & Analyze Folder"),
									),
							),
					),
			)
	}

	fn fm_place_button(
		&self,
		id: &str,
		label: &str,
		target: std::path::PathBuf,
		cx: &mut Context<Self>,
	) -> impl IntoElement + use<> {
		let active = self.file_manager.current_dir == target;
		div()
			.id(ElementId::Name(SharedString::from(id.to_string())))
			.px_2()
			.py_1()
			.rounded_sm()
			.bg(if active { rgb(0x2a2d3d) } else { rgb(0x15161c) })
			.hover(|s| s.bg(rgb(0x222533)))
			.cursor_pointer()
			.text_xs()
			.text_color(rgb(0xd4d8e4))
			.on_click(cx.listener(move |this, _, _, cx| {
				this.file_manager.navigate_to(target.clone());
				cx.notify();
			}))
			.child(label.to_string())
	}
}

pub fn format_bytes(bytes: u64) -> String {
	if bytes >= 1024 * 1024 {
		format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
	} else if bytes >= 1024 {
		format!("{:.1} KB", bytes as f64 / 1024.0)
	} else {
		format!("{bytes} B")
	}
}
