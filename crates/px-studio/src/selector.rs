//! Part 1 of PackageX Studio: DaVinci Resolve-inspired Project Selector launcher.
//! Features top source tabs (`Local` / `Recent` / `Templates`), centered title,
//! search/sort/view controls, `16:9` project cards with coral selection borders,
//! warning badges, a `+` New Project card triggering "Where is your Project?",
//! and bottom `Export` / `Import` / `New Project` / `Open` actions.

use crate::state::{ActiveField, LauncherTab, ProjectCardEntry};
use crate::PackageXStudio;
use gpui::{
	div, prelude::*, px, rgb, ClickEvent, Context, ElementId, FontWeight, SharedString, Window,
};

impl PackageXStudio {
	/// Renders the DaVinci Resolve-style Project Selector screen (Part 1).
	pub fn render_project_selector(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let query = self.project_search.trim().to_ascii_lowercase();
		let filtered: Vec<(usize, ProjectCardEntry)> = self
			.projects
			.iter()
			.enumerate()
			.filter(|(_, p)| {
				let tab_ok = match self.launcher_tab {
					LauncherTab::Local => true,
					LauncherTab::Recent => p.has_px_manifest || p.folder_path.exists(),
					LauncherTab::Templates => p.has_px_manifest,
				};
				if !tab_ok {
					return false;
				}
				if query.is_empty() {
					true
				} else {
					p.project_name.to_ascii_lowercase().contains(&query)
						|| p.tech_stack.to_ascii_lowercase().contains(&query)
						|| p.folder_path.display().to_string().to_ascii_lowercase().contains(&query)
				}
			})
			.map(|(i, p)| (i, p.clone()))
			.collect();

		let search_focused = self.active_field == Some(ActiveField::SearchProjects);
		let selected_idx = self.selected_project_idx;
		let can_open = selected_idx.is_some_and(|i| i < self.projects.len());
		let grid_mode = self.selector_grid_view;

		div()
			.flex()
			.flex_col()
			.size_full()
			.bg(rgb(0x1e1f26))
			.text_color(rgb(0xe8eaf0))
			// Top header bar (matches DaVinci Resolve 18.6 launcher bar)
			.child(
				div()
					.h(px(44.0))
					.px_4()
					.bg(rgb(0x14151a))
					.border_b_1()
					.border_color(rgb(0x272933))
					.flex()
					.items_center()
					.justify_between()
					// Top-left tabs: Local | Recent | Templates
					.child(
						div()
							.flex()
							.items_center()
							.gap_4()
							.child(self.launcher_tab_btn("tab-local", "Local", LauncherTab::Local, cx))
							.child(self.launcher_tab_btn("tab-recent", "Recent", LauncherTab::Recent, cx))
							.child(self.launcher_tab_btn("tab-templates", "Templates", LauncherTab::Templates, cx)),
					)
					// Centered Studio title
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
									.text_sm()
									.font_weight(FontWeight::SEMIBOLD)
									.text_color(rgb(0xeff1f7))
									.child("PackageX Studio 2.4"),
							),
					)
					// Right status summary
					.child(
						div()
							.text_xs()
							.text_color(rgb(0x888ea2))
							.child(format!("{} project(s)", self.projects.len())),
					),
			)
			// Sub-toolbar: Projects label + New Project + Grid/List + Search
			.child(
				div()
					.h(px(42.0))
					.px_5()
					.bg(rgb(0x1a1b21))
					.border_b_1()
					.border_color(rgb(0x272933))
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
									.text_sm()
									.font_weight(FontWeight::MEDIUM)
									.text_color(rgb(0xc8cddb))
									.child("Projects"),
							),
					)
					.child(
						div()
							.flex()
							.items_center()
							.gap_2()
							.child(
								div()
									.id("sel-plus-top")
									.px_3()
									.py_1()
									.rounded_sm()
									.bg(rgb(0x252834))
									.hover(|s| s.bg(rgb(0x323646)))
									.cursor_pointer()
									.text_xs()
									.text_color(rgb(0xe8ebf4))
									.on_click(cx.listener(|this, _, _, cx| {
										this.open_file_manager();
										cx.notify();
									}))
									.child("+ Pick Folder"),
							)
							.child(
								div()
									.id("sel-view-toggle")
									.px_2()
									.py_1()
									.rounded_sm()
									.bg(rgb(0x252834))
									.hover(|s| s.bg(rgb(0x323646)))
									.cursor_pointer()
									.text_xs()
									.text_color(rgb(0xb8bfd0))
									.on_click(cx.listener(|this, _, _, cx| {
										this.selector_grid_view = !this.selector_grid_view;
										cx.notify();
									}))
									.child(if grid_mode { "Grid" } else { "List" }),
							)
							.child(
								div()
									.id("sel-search-box")
									.w(px(200.0))
									.px_3()
									.py_1()
									.rounded_sm()
									.bg(rgb(0x13141a))
									.border_1()
									.border_color(if search_focused { rgb(0xe05a47) } else { rgb(0x2c303e) })
									.cursor_text()
									.text_xs()
									.text_color(if self.project_search.is_empty() {
										rgb(0x6e7487)
									} else {
										rgb(0xe6e9f2)
									})
									.on_click(cx.listener(|this, _, window, cx| {
										this.active_field = Some(ActiveField::SearchProjects);
										window.focus(&this.focus_handle, cx);
										cx.notify();
									}))
									.child(if self.project_search.is_empty() {
										if search_focused {
											"|".to_string()
										} else {
											"Search projects...".to_string()
										}
									} else if search_focused {
										format!("{}|", self.project_search)
									} else {
										self.project_search.clone()
									}),
							),
					),
			)
			// Main project gallery area
			.child(
				div()
					.id("selector-scroll")
					.flex_1()
					.overflow_y_scroll()
					.p_6()
					.child(if grid_mode {
						div()
							.flex()
							.flex_wrap()
							.gap_6()
							// Always-available "+" Add / Select Project Card
							.child(
								div()
									.id("card-add-project")
									.w(px(220.0))
									.flex()
									.flex_col()
									.items_center()
									.gap_2()
									.cursor_pointer()
									.on_click(cx.listener(|this, _, _, cx| {
										this.open_file_manager();
										cx.notify();
									}))
									.child(
										div()
											.w(px(220.0))
											.h(px(124.0))
											.rounded_md()
											.bg(rgb(0x252730))
											.border_1()
											.border_dashed()
											.border_color(rgb(0x4b5166))
											.hover(|s| s.border_color(rgb(0xe05a47)).bg(rgb(0x2b2e3a)))
											.flex()
											.flex_col()
											.items_center()
											.justify_center()
											.gap_1()
											.child(
												div()
													.text_xl()
													.font_weight(FontWeight::BOLD)
													.text_color(rgb(0xe05a47))
													.child("+"),
											)
											.child(
												div()
													.text_xs()
													.text_color(rgb(0x9ca3b8))
													.child("Where is your Project?"),
											),
									)
									.child(
										div()
											.text_xs()
											.text_color(rgb(0xd4d8e4))
											.child("New / Open Folder"),
									),
							)
							.children(filtered.into_iter().map(|(idx, card)| {
								let is_selected = selected_idx == Some(idx);
								let folder = card.folder_path.clone();
								let title_color = if is_selected { rgb(0xe05a47) } else { rgb(0xd0d4e0) };
								div()
									.id(ElementId::Name(SharedString::from(format!("proj-card-{idx}"))))
									.w(px(220.0))
									.flex()
									.flex_col()
									.items_center()
									.gap_2()
									.cursor_pointer()
									.on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
										let clicks = match ev {
											ClickEvent::Mouse(m) => m.down.click_count,
											_ => 1,
										};
										this.selected_project_idx = Some(idx);
										if clicks >= 2 {
											this.open_project_folder(&folder);
										}
										cx.notify();
									}))
									.child(
										div()
											.relative()
											.w(px(220.0))
											.h(px(124.0))
											.rounded_md()
											.bg(rgb(0x32343d))
											.border_2()
											.border_color(if is_selected { rgb(0xe05a47) } else { rgb(0x414452) })
											.hover(|s| s.border_color(rgb(0xe05a47)))
											.p_3()
											.flex()
											.flex_col()
											.justify_between()
											.child(
												div()
													.flex()
													.items_center()
													.justify_between()
													.child(
														div()
															.px_2()
															.py_1()
															.rounded_sm()
															.bg(if is_selected { rgb(0xe05a47) } else { rgb(0x23252d) })
															.text_xs()
															.font_weight(FontWeight::BOLD)
															.text_color(rgb(0xffffff))
															.child(if is_selected { "✓" } else { "PX" }),
													)
													.child(
														div()
															.px_2()
															.py_1()
															.rounded_sm()
															.bg(rgb(0x23252d))
															.text_xs()
															.text_color(rgb(0x9ea5b8))
															.child(card.tech_stack.clone()),
													),
											)
											.child(
												div()
													.flex()
													.items_center()
													.justify_between()
													.child(
														div()
															.text_xs()
															.text_color(rgb(0xaeb4c6))
															.child(card.summary_line.clone()),
													)
													.when(card.has_warning, |el| {
														el.child(
															div()
																.px_1()
																.rounded_sm()
																.bg(rgb(0xd49b24))
																.text_xs()
																.font_weight(FontWeight::BOLD)
																.text_color(rgb(0x14151a))
																.child("!"),
														)
													}),
											),
									)
									.child(
										div()
											.text_xs()
											.font_weight(if is_selected {
												FontWeight::SEMIBOLD
											} else {
												FontWeight::NORMAL
											})
											.text_color(title_color)
											.child(card.project_name.clone()),
									)
							}))
					} else {
						div()
							.flex()
							.flex_col()
							.gap_2()
							.children(filtered.into_iter().map(|(idx, card)| {
								let is_selected = selected_idx == Some(idx);
								let folder = card.folder_path.clone();
								div()
									.id(ElementId::Name(SharedString::from(format!("proj-row-{idx}"))))
									.px_4()
									.py_2()
									.rounded_md()
									.bg(rgb(0x262832))
									.border_1()
									.border_color(if is_selected { rgb(0xe05a47) } else { rgb(0x353846) })
									.cursor_pointer()
									.flex()
									.items_center()
									.justify_between()
									.on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
										let clicks = match ev {
											ClickEvent::Mouse(m) => m.down.click_count,
											_ => 1,
										};
										this.selected_project_idx = Some(idx);
										if clicks >= 2 {
											this.open_project_folder(&folder);
										}
										cx.notify();
									}))
									.child(
										div()
											.flex()
											.items_center()
											.gap_3()
											.child(
												div()
													.text_sm()
													.font_weight(FontWeight::SEMIBOLD)
													.text_color(if is_selected { rgb(0xe05a47) } else { rgb(0xe8ebf4) })
													.child(card.project_name),
											)
											.child(
												div()
													.text_xs()
													.text_color(rgb(0x888ea2))
													.child(card.folder_path.display().to_string()),
											),
									)
									.child(
										div()
											.text_xs()
											.text_color(rgb(0xa3a9ba))
											.child(format!("{} · {}", card.tech_stack, card.summary_line)),
									)
							}))
					}),
			)
			// Bottom bar (matches DaVinci Resolve Export / Import / New Project / Open)
			.child(
				div()
					.h(px(54.0))
					.px_5()
					.bg(rgb(0x16171d))
					.border_t_1()
					.border_color(rgb(0x272933))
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
									.id("sel-import-btn")
									.px_4()
									.py_1()
									.rounded_full()
									.border_1()
									.border_color(rgb(0x3a3e4f))
									.hover(|s| s.bg(rgb(0x272a36)))
									.cursor_pointer()
									.text_xs()
									.text_color(rgb(0xd4d8e4))
									.on_click(cx.listener(|this, _, _, cx| {
										this.open_file_manager();
										cx.notify();
									}))
									.child("Import Folder"),
							)
							.when_some(self.banner_message.clone(), |el, msg| {
								el.child(
									div()
										.text_xs()
										.text_color(rgb(0x9be29b))
										.child(msg),
								)
							}),
					)
					.child(
						div()
							.flex()
							.items_center()
							.gap_3()
							.child(
								div()
									.id("sel-new-btn")
									.px_4()
									.py_1()
									.rounded_full()
									.border_1()
									.border_color(rgb(0x45495c))
									.hover(|s| s.bg(rgb(0x2a2d3a)))
									.cursor_pointer()
									.text_xs()
									.text_color(rgb(0xe4e7f0))
									.on_click(cx.listener(|this, _, _, cx| {
										this.open_file_manager();
										cx.notify();
									}))
									.child("New Project"),
							)
							.child(
								div()
									.id("sel-open-btn")
									.px_5()
									.py_1()
									.rounded_full()
									.bg(if can_open { rgb(0xe05a47) } else { rgb(0x303340) })
									.when(can_open, |s| s.hover(|h| h.bg(rgb(0xed6b58))).cursor_pointer())
									.text_xs()
									.font_weight(FontWeight::SEMIBOLD)
									.text_color(if can_open { rgb(0xffffff) } else { rgb(0x787e91) })
									.on_click(cx.listener(|this, _, _, cx| {
										if let Some(i) = this.selected_project_idx {
											if let Some(card) = this.projects.get(i).cloned() {
												this.open_project_folder(&card.folder_path);
												cx.notify();
											}
										}
									}))
									.child("Open"),
							),
					),
			)
	}

	fn launcher_tab_btn(
		&self,
		id: &str,
		label: &str,
		tab: LauncherTab,
		cx: &mut Context<Self>,
	) -> impl IntoElement {
		let active = self.launcher_tab == tab;
		div()
			.id(ElementId::Name(SharedString::from(id.to_string())))
			.h(px(44.0))
			.px_2()
			.flex()
			.items_center()
			.border_b_2()
			.border_color(if active { rgb(0xe05a47) } else { rgb(0x14151a) })
			.cursor_pointer()
			.text_xs()
			.font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
			.text_color(if active { rgb(0xf2f4f8) } else { rgb(0x888ea2) })
			.on_click(cx.listener(move |this, _, _, cx| {
				this.launcher_tab = tab;
				cx.notify();
			}))
			.child(label.to_string())
	}
}
