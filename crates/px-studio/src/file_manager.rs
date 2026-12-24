//! Standalone native GPUI Window for the "Where is your Project?" Custom All-Rounder File Manager.
//! Supports full right-click context menus (Open, Select & Analyze, New Folder, Rename,
//! Copy Path, Reveal in OS Explorer, Toggle Hidden Files) and QoL text editing (`Ctrl+A/C/X/V`).

use crate::state::{
	default_desktop_dir, default_documents_dir, default_downloads_dir, default_home_dir,
	FileManagerState, FmContextMenu, FmInlinePromptKind,
};
use crate::text_edit::{render_single_line_text, TextEditState, TextKeyOutcome};
use crate::PackageXStudio;
use gpui::{
	div, prelude::*, px, rgb, rgba, ClickEvent, ClipboardItem, Context, ElementId, FocusHandle,
	Focusable, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, SharedString, WeakEntity,
	Window, WindowHandle,
};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FmField {
	PathInput,
	FilterInput,
	InlinePrompt,
}

/// Separate OS window view for the Custom All-Rounder File Manager.
pub struct FileManagerWindow {
	studio: WeakEntity<PackageXStudio>,
	fm: FileManagerState,
	active_field: Option<FmField>,
	text_edit: TextEditState,
	focus_handle: FocusHandle,
}

impl Focusable for FileManagerWindow {
	fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
		self.focus_handle.clone()
	}
}

impl FileManagerWindow {
	pub fn new(
		studio: WeakEntity<PackageXStudio>,
		initial_dir: PathBuf,
		cx: &mut Context<Self>,
	) -> Self {
		Self {
			studio,
			fm: FileManagerState::new(initial_dir),
			active_field: Some(FmField::FilterInput),
			text_edit: TextEditState::default(),
			focus_handle: cx.focus_handle(),
		}
	}

	fn focus_field(&mut self, field: FmField, window: &mut Window, cx: &mut Context<Self>, select_all: bool) {
		self.active_field = Some(field);
		let text_len_val = match field {
			FmField::PathInput => self.fm.path_input.clone(),
			FmField::FilterInput => self.fm.filter.clone(),
			FmField::InlinePrompt => self
				.fm
				.inline_prompt
				.as_ref()
				.map(|(_, s)| s.clone())
				.unwrap_or_default(),
		};
		if select_all {
			self.text_edit.select_all(&text_len_val);
		} else {
			self.text_edit.focus_end(&text_len_val);
		}
		window.focus(&self.focus_handle, cx);
	}

	fn handle_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
		if event.keystroke.key == "escape" {
			if self.fm.context_menu.is_some() {
				self.fm.context_menu = None;
				cx.notify();
				return;
			}
			if self.fm.inline_prompt.is_some() {
				self.fm.inline_prompt = None;
				self.active_field = None;
				cx.notify();
				return;
			}
			if self.active_field.is_some() {
				self.active_field = None;
				cx.notify();
				return;
			}
			window.remove_window();
			return;
		}

		let Some(field) = self.active_field else {
			if event.keystroke.key == "backspace" {
				self.fm.go_up();
				cx.notify();
			}
			return;
		};

		let mut tmp_empty = String::new();
		let buf: &mut String = match field {
			FmField::PathInput => &mut self.fm.path_input,
			FmField::FilterInput => &mut self.fm.filter,
			FmField::InlinePrompt => self
				.fm
				.inline_prompt
				.as_mut()
				.map(|(_, s)| s)
				.unwrap_or(&mut tmp_empty),
		};

		let outcome = self.text_edit.handle_key_event(event, buf, false, cx);
		match outcome {
			TextKeyOutcome::Submit => {
				match field {
					FmField::PathInput => {
						let target = PathBuf::from(self.fm.path_input.trim());
						self.fm.navigate_to(target);
					}
					FmField::InlinePrompt => {
						self.commit_inline_prompt();
					}
					FmField::FilterInput => {}
				}
				self.active_field = None;
				cx.notify();
			}
			TextKeyOutcome::Edited => {
				if field == FmField::FilterInput {
					self.fm.refresh();
				}
				cx.notify();
			}
			TextKeyOutcome::CursorMoved => {
				cx.notify();
			}
			TextKeyOutcome::Escape | TextKeyOutcome::Unhandled => {}
		}
	}

	fn commit_inline_prompt(&mut self) {
		let Some((kind, raw_name)) = self.fm.inline_prompt.take() else {
			return;
		};
		let name = raw_name.trim();
		if name.is_empty() {
			return;
		}
		match kind {
			FmInlinePromptKind::NewFolder => {
				let target = self.fm.current_dir.join(name);
				match fs::create_dir_all(&target) {
					Ok(()) => {
						self.fm.selected_dir = target.clone();
						self.fm.selected_item = Some(target);
						self.fm.status = Some(format!("Created folder '{name}'"));
						self.fm.refresh();
					}
					Err(e) => {
						self.fm.error = Some(format!("New folder failed: {e}"));
					}
				}
			}
			FmInlinePromptKind::Rename(old_path) => {
				if let Some(parent) = old_path.parent() {
					let new_path = parent.join(name);
					match fs::rename(&old_path, &new_path) {
						Ok(()) => {
							if new_path.is_dir() {
								self.fm.selected_dir = new_path.clone();
							}
							self.fm.selected_item = Some(new_path);
							self.fm.status = Some(format!("Renamed to '{name}'"));
							self.fm.refresh();
						}
						Err(e) => {
							self.fm.error = Some(format!("Rename failed: {e}"));
						}
					}
				}
			}
		}
	}

	fn trigger_select_and_analyze(&mut self, dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
		if let Some(studio) = self.studio.upgrade() {
			studio.update(cx, |s, cx| {
				s.begin_analyzing_folder(dir, cx);
			});
		}
		window.remove_window();
	}

	fn open_ctx_menu(&mut self, pos_x: f32, pos_y: f32, target_path: PathBuf, target_is_dir: bool) {
		self.fm.context_menu = Some(FmContextMenu {
			pos_x: pos_x.clamp(8.0, 680.0),
			pos_y: pos_y.clamp(48.0, 380.0),
			target_path,
			target_is_dir,
		});
	}

	fn fm_place_button(
		&self,
		id: &str,
		label: &str,
		target: PathBuf,
		cx: &mut Context<Self>,
	) -> impl IntoElement + use<> {
		let active = self.fm.current_dir == target;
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
				this.fm.navigate_to(target.clone());
				cx.notify();
			}))
			.child(label.to_string())
	}
}

impl Render for FileManagerWindow {
	fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let current_dir_str = self.fm.current_dir.display().to_string();
		let selected_str = self.fm.selected_dir.display().to_string();
		let path_input = self.fm.path_input.clone();
		let filter_val = self.fm.filter.clone();
		let err_opt = self.fm.error.clone();
		let status_opt = self.fm.status.clone();
		let drives = self.fm.drives.clone();
		let entries = self.fm.entries.clone();
		let path_focused = self.active_field == Some(FmField::PathInput);
		let filter_focused = self.active_field == Some(FmField::FilterInput);
		let prompt_focused = self.active_field == Some(FmField::InlinePrompt);
		let inline_prompt = self.fm.inline_prompt.clone();
		let ctx_menu = self.fm.context_menu.clone();
		let show_hidden = self.fm.show_hidden;

		// Build breadcrumb segments
		let mut crumbs: Vec<(String, PathBuf)> = Vec::new();
		let mut cursor = self.fm.current_dir.clone();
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
			.id("fm-win-root")
			.track_focus(&self.focus_handle)
			.relative()
			.size_full()
			.bg(rgb(0x1a1b22))
			.text_color(rgb(0xe8eaf0))
			.flex()
			.flex_col()
			.overflow_hidden()
			.on_key_down(cx.listener(|this, ev, window, cx| {
				this.handle_key_down(ev, window, cx);
			}))
			.on_click(cx.listener(|this, _, _, cx| {
				if this.fm.context_menu.is_some() {
					this.fm.context_menu = None;
					cx.notify();
				}
			}))
			// Header bar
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
									.child("Right-click any item or background for File Manager actions"),
							),
					)
					.child(
						div()
							.flex()
							.items_center()
							.gap_2()
							.child(
								div()
									.id("fm-new-folder-top")
									.px_3()
									.py_1()
									.rounded_sm()
									.bg(rgb(0x242733))
									.hover(|s| s.bg(rgb(0x323646)))
									.cursor_pointer()
									.text_xs()
									.text_color(rgb(0xdce0eb))
									.on_click(cx.listener(|this, _, window, cx| {
										this.fm.inline_prompt =
											Some((FmInlinePromptKind::NewFolder, "new-folder".to_string()));
										this.focus_field(FmField::InlinePrompt, window, cx, true);
										cx.notify();
									}))
									.child("+ New Folder"),
							)
							.child(
								div()
									.id("fm-hidden-top")
									.px_3()
									.py_1()
									.rounded_sm()
									.bg(if show_hidden { rgb(0x303b4e) } else { rgb(0x242733) })
									.hover(|s| s.bg(rgb(0x323646)))
									.cursor_pointer()
									.text_xs()
									.text_color(rgb(0xdce0eb))
									.on_click(cx.listener(|this, _, _, cx| {
										this.fm.show_hidden = !this.fm.show_hidden;
										this.fm.refresh();
										cx.notify();
									}))
									.child(if show_hidden { "Hidden: ON" } else { "Hidden: OFF" }),
							),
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
								this.fm.go_up();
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
							.on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
								let clicks = match ev {
									ClickEvent::Mouse(m) => m.down.click_count,
									_ => 1,
								};
								this.focus_field(FmField::PathInput, window, cx, clicks >= 2);
								cx.notify();
							}))
							.child(render_single_line_text(
								&path_input,
								&current_dir_str,
								&self.text_edit,
								path_focused,
								0xdce0eb,
								0x6e7487,
							)),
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
								let target = PathBuf::from(this.fm.path_input.trim());
								this.fm.navigate_to(target);
								cx.notify();
							}))
							.child("Go"),
					)
					.child(
						div()
							.id("fm-filter-box")
							.w(px(210.0))
							.px_3()
							.py_1()
							.rounded_sm()
							.bg(rgb(0x101116))
							.border_1()
							.border_color(if filter_focused { rgb(0xe05a47) } else { rgb(0x2c303d) })
							.cursor_text()
							.text_xs()
							.on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
								let clicks = match ev {
									ClickEvent::Mouse(m) => m.down.click_count,
									_ => 1,
								};
								this.focus_field(FmField::FilterInput, window, cx, clicks >= 2);
								cx.notify();
							}))
							.child(render_single_line_text(
								&filter_val,
								"Filter folder...",
								&self.text_edit,
								filter_focused,
								0xdce0eb,
								0x6e7487,
							)),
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
								this.fm.navigate_to(path.clone());
								cx.notify();
							}))
							.child(display)
					})),
			)
			// Inline prompt banner for New Folder / Rename
			.when_some(inline_prompt, |el, (kind, val)| {
				let title = match kind {
					FmInlinePromptKind::NewFolder => "New Subfolder Name:",
					FmInlinePromptKind::Rename(_) => "Rename Item To:",
				};
				el.child(
					div()
						.px_4()
						.py_2()
						.bg(rgb(0x222634))
						.border_b_1()
						.border_color(rgb(0x3a4056))
						.flex()
						.items_center()
						.gap_2()
						.child(div().text_xs().font_weight(FontWeight::SEMIBOLD).child(title))
						.child(
							div()
								.id("fm-inline-input")
								.flex_1()
								.px_3()
								.py_1()
								.rounded_sm()
								.bg(rgb(0x111218))
								.border_1()
								.border_color(if prompt_focused { rgb(0xe05a47) } else { rgb(0x33384a) })
								.text_xs()
								.on_click(cx.listener(|this, _, window, cx| {
									this.focus_field(FmField::InlinePrompt, window, cx, false);
									cx.notify();
								}))
								.child(render_single_line_text(
									&val,
									"Enter name...",
									&self.text_edit,
									prompt_focused,
									0xffffff,
									0x6e7487,
								)),
						)
						.child(
							div()
								.id("fm-inline-ok")
								.px_3()
								.py_1()
								.rounded_sm()
								.bg(rgb(0xe05a47))
								.cursor_pointer()
								.text_xs()
								.text_color(rgb(0xffffff))
								.on_click(cx.listener(|this, _, _, cx| {
									this.commit_inline_prompt();
									cx.notify();
								}))
								.child("Create / Apply"),
						)
						.child(
							div()
								.id("fm-inline-cancel")
								.px_3()
								.py_1()
								.rounded_sm()
								.bg(rgb(0x2a2e3d))
								.cursor_pointer()
								.text_xs()
								.on_click(cx.listener(|this, _, _, cx| {
									this.fm.inline_prompt = None;
									cx.notify();
								}))
								.child("Cancel"),
						),
				)
			})
			// Body: Quick places + Directory list
			.child(
				div()
					.flex_1()
					.flex()
					.overflow_hidden()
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
							.on_mouse_down(
								MouseButton::Right,
								cx.listener(|this, ev: &MouseDownEvent, _, cx| {
									let cur = this.fm.current_dir.clone();
									let px_x: f32 = ev.position.x.into();
									let px_y: f32 = ev.position.y.into();
									this.open_ctx_menu(px_x, px_y, cur, true);
									cx.notify();
								}),
							)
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
								let is_sel = self.fm.selected_item.as_ref() == Some(&entry.path)
									|| self.fm.selected_dir == entry.path;
								let entry_path = entry.path.clone();
								let entry_path_r = entry.path.clone();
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
										this.fm.context_menu = None;
										let clicks = match ev {
											ClickEvent::Mouse(m) => m.down.click_count,
											_ => 1,
										};
										this.fm.selected_item = Some(entry_path.clone());
										if is_dir {
											if clicks >= 2 {
												this.fm.navigate_to(entry_path.clone());
											} else {
												this.fm.selected_dir = entry_path.clone();
											}
										} else if let Some(parent) = entry_path.parent() {
											this.fm.selected_dir = parent.to_path_buf();
										}
										cx.notify();
									}))
									.on_mouse_down(
										MouseButton::Right,
										cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
											cx.stop_propagation();
											this.fm.selected_item = Some(entry_path_r.clone());
											if is_dir {
												this.fm.selected_dir = entry_path_r.clone();
											}
											let px_x: f32 = ev.position.x.into();
											let px_y: f32 = ev.position.y.into();
											this.open_ctx_menu(px_x, px_y, entry_path_r.clone(), is_dir);
											cx.notify();
										}),
									)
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
			// Footer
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
							.flex()
							.items_center()
							.gap_3()
							.child(
								div()
									.text_xs()
									.text_color(rgb(0x9ca3b8))
									.child(format!("Selected Folder: {selected_str}")),
							)
							.when_some(status_opt, |el, s| {
								el.child(div().text_xs().text_color(rgb(0x9be29b)).child(s))
							}),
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
									.on_click(|_, window, _| {
										window.remove_window();
									})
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
									.on_click(cx.listener(|this, _, window, cx| {
										let chosen = this.fm.selected_dir.clone();
										this.trigger_select_and_analyze(chosen, window, cx);
									}))
									.child("Select & Analyze Folder"),
							),
					),
			)
			// Right-click Floating Context Menu
			.when_some(ctx_menu, |el, menu| {
				let target_for_open = menu.target_path.clone();
				let target_for_analyze = if menu.target_is_dir {
					menu.target_path.clone()
				} else {
					menu.target_path
						.parent()
						.map(|p| p.to_path_buf())
						.unwrap_or_else(|| this_dir_fallback(&menu.target_path))
				};
				let target_for_copy = menu.target_path.clone();
				let target_for_explorer = menu.target_path.clone();
				let target_for_rename = menu.target_path.clone();
				let is_cur_bg = menu.target_path == self.fm.current_dir;

				el.child(
					div()
						.id("fm-ctx-overlay")
						.absolute()
						.inset_0()
						.bg(rgba(0x00000001))
						.on_click(cx.listener(|this, _, _, cx| {
							this.fm.context_menu = None;
							cx.notify();
						}))
						.child(
							div()
								.id("fm-ctx-menu")
								.absolute()
								.left(px(menu.pos_x))
								.top(px(menu.pos_y))
								.w(px(230.0))
								.p_1()
								.rounded_md()
								.bg(rgb(0x21232e))
								.border_1()
								.border_color(rgb(0x3a3f54))
								.shadow_lg()
								.flex()
								.flex_col()
								.gap_1()
								.on_click(|_, _, cx| cx.stop_propagation())
								.when(menu.target_is_dir && !is_cur_bg, |m| {
									m.child(ctx_item("ctx-open", "Open Folder", cx.listener(move |this, _, _, cx| {
										this.fm.navigate_to(target_for_open.clone());
										cx.notify();
									})))
								})
								.child(ctx_item(
									"ctx-analyze",
									"Select & Analyze Project",
									cx.listener(move |this, _, window, cx| {
										this.fm.context_menu = None;
										this.trigger_select_and_analyze(target_for_analyze.clone(), window, cx);
									}),
								))
								.child(ctx_item(
									"ctx-new-folder",
									"New Subfolder...",
									cx.listener(|this, _, window, cx| {
										this.fm.context_menu = None;
										this.fm.inline_prompt =
											Some((FmInlinePromptKind::NewFolder, "new-folder".to_string()));
										this.focus_field(FmField::InlinePrompt, window, cx, true);
										cx.notify();
									}),
								))
								.when(!is_cur_bg, |m| {
									let initial_name = target_for_rename
										.file_name()
										.map(|n| n.to_string_lossy().to_string())
										.unwrap_or_default();
									m.child(ctx_item(
										"ctx-rename",
										"Rename...",
										cx.listener(move |this, _, window, cx| {
											this.fm.context_menu = None;
											this.fm.inline_prompt = Some((
												FmInlinePromptKind::Rename(target_for_rename.clone()),
												initial_name.clone(),
											));
											this.focus_field(FmField::InlinePrompt, window, cx, true);
											cx.notify();
										}),
									))
								})
								.child(ctx_item(
									"ctx-copy-path",
									"Copy Full Path",
									cx.listener(move |this, _, _, cx| {
										cx.write_to_clipboard(ClipboardItem::new_string(
											target_for_copy.display().to_string(),
										));
										this.fm.status = Some("Copied path to clipboard.".to_string());
										this.fm.context_menu = None;
										cx.notify();
									}),
								))
								.child(ctx_item(
									"ctx-explorer",
									"Open in OS File Explorer",
									cx.listener(move |this, _, _, cx| {
										open_in_os_explorer(&target_for_explorer);
										this.fm.context_menu = None;
										cx.notify();
									}),
								))
								.child(ctx_item(
									"ctx-toggle-hidden",
									if show_hidden { "Hide Dotfiles" } else { "Show Hidden Files" },
									cx.listener(|this, _, _, cx| {
										this.fm.show_hidden = !this.fm.show_hidden;
										this.fm.context_menu = None;
										this.fm.refresh();
										cx.notify();
									}),
								)),
						),
				)
			})
	}
}

fn ctx_item<F>(
	id: &str,
	label: &str,
	on_click: F,
) -> impl IntoElement
where
	F: Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
{
	div()
		.id(ElementId::Name(SharedString::from(id.to_string())))
		.px_3()
		.py_1()
		.rounded_sm()
		.hover(|s| s.bg(rgb(0xe05a47)).text_color(rgb(0xffffff)))
		.cursor_pointer()
		.text_xs()
		.text_color(rgb(0xe2e5f0))
		.on_click(on_click)
		.child(label.to_string())
}

fn this_dir_fallback(p: &Path) -> PathBuf {
	p.to_path_buf()
}

fn open_in_os_explorer(path: &Path) {
	#[cfg(windows)]
	{
		if path.is_dir() {
			let _ = std::process::Command::new("explorer.exe").arg(path).spawn();
		} else {
			let _ = std::process::Command::new("explorer.exe")
				.arg(format!("/select,{}", path.display()))
				.spawn();
		}
	}
	#[cfg(target_os = "macos")]
	{
		let _ = std::process::Command::new("open").arg("-R").arg(path).spawn();
	}
	#[cfg(all(not(windows), not(target_os = "macos")))]
	{
		let target = if path.is_dir() {
			path
		} else {
			path.parent().unwrap_or(path)
		};
		let _ = std::process::Command::new("xdg-open").arg(target).spawn();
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

/// Opens (or activates) the standalone File Manager OS window.
pub fn open_file_manager_window(
	studio_entity: WeakEntity<PackageXStudio>,
	initial_dir: PathBuf,
	existing: Option<WindowHandle<FileManagerWindow>>,
	cx: &mut gpui::App,
) {
	if let Some(handle) = existing {
		if handle
			.update(cx, |_, window, _| {
				window.activate_window();
			})
			.is_ok()
		{
			return;
		}
	}

	let bounds = gpui::Bounds::centered(None, gpui::size(px(960.0), px(620.0)), cx);
	let studio_for_view = studio_entity.clone();
	let task = cx.open_window(
		gpui::WindowOptions {
			window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
			titlebar: Some(gpui::TitlebarOptions {
				title: Some(SharedString::from("Where is your Project? — PackageX File Manager")),
				..Default::default()
			}),
			focus: true,
			..Default::default()
		},
		move |_, cx| cx.new(|cx| FileManagerWindow::new(studio_for_view.clone(), initial_dir.clone(), cx)),
	);

	cx.spawn(async move |cx| {
		if let Ok(handle) = task.await {
			if let Some(studio) = studio_entity.upgrade() {
				let _ = studio.update(cx, |s, _| {
					s.fm_window = Some(handle);
				});
			}
		}
	})
	.detach();
}
