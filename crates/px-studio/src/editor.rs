//! Part 2 of PackageX Studio: Main Studio Editor with a persistent Left Sidebar
//! (Project Name at the top defaulting to the selected folder name + separate tabs
//! beneath: Overview & Analysis, Installer & Providers, UI Designer with `wl_animate`,
//! Scripts & Security, and Build & Sandbox).

use crate::file_manager::format_bytes;
use crate::state::{ActiveField, EditorTab};
use crate::PackageXStudio;
use gpui::{
	div, prelude::*, px, rgb, Context, ElementId, FontWeight, SharedString, Window,
};

impl PackageXStudio {
	/// Renders Part 2 (Main Studio Editor): Left Sidebar + Active Tab Workspace.
	pub fn render_studio_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let Some(analysis) = self.current_analysis.clone() else {
			return div()
				.flex()
				.size_full()
				.items_center()
				.justify_center()
				.bg(rgb(0x1b1c22))
				.text_color(rgb(0xd4d8e4))
				.child("No project loaded.");
		};
		let Some(draft) = self.config_draft.clone() else {
			return div().size_full().bg(rgb(0x1b1c22));
		};

		let proj_name_focused = self.active_field == Some(ActiveField::ProjectName);
		let active_tab = self.editor_tab;
		let banner = self.banner_message.clone();

		div()
			.flex()
			.size_full()
			.bg(rgb(0x1a1b22))
			.text_color(rgb(0xe8eaf0))
			// LEFT SIDEBAR: Top = Project Name (defaults to folder name) + tabs beneath
			.child(
				div()
					.w(px(252.0))
					.h_full()
					.bg(rgb(0x14151b))
					.border_r_1()
					.border_color(rgb(0x272a36))
					.flex()
					.flex_col()
					.justify_between()
					.child(
						div()
							.flex()
							.flex_col()
							// Top Project Name Header Block
							.child(
								div()
									.p_4()
									.border_b_1()
									.border_color(rgb(0x252834))
									.flex()
									.flex_col()
									.gap_2()
									.child(
										div()
											.flex()
											.items_center()
											.justify_between()
											.child(
												div()
													.id("ed-back-projects")
													.px_2()
													.py_1()
													.rounded_sm()
													.bg(rgb(0x222531))
													.hover(|s| s.bg(rgb(0x2e3242)))
													.cursor_pointer()
													.text_xs()
													.text_color(rgb(0xb8bfd2))
													.on_click(cx.listener(|this, _, _, cx| {
														this.return_to_selector();
														cx.notify();
													}))
													.child("← Projects"),
											)
											.child(
												div()
													.px_2()
													.py_1()
													.rounded_sm()
													.bg(rgb(0x222531))
													.text_xs()
													.text_color(rgb(0x8ec5ff))
													.child(analysis.tech_stack.label()),
											),
									)
									// Project Name (defaults to folder name, click to edit)
									.child(
										div()
											.id("ed-project-name-box")
											.mt_1()
											.px_2()
											.py_1()
											.rounded_sm()
											.bg(if proj_name_focused { rgb(0x0f1015) } else { rgb(0x1a1c24) })
											.border_1()
											.border_color(if proj_name_focused { rgb(0xe05a47) } else { rgb(0x282b38) })
											.cursor_text()
											.text_base()
											.font_weight(FontWeight::BOLD)
											.text_color(rgb(0xf4f6fa))
											.on_click(cx.listener(|this, _, window, cx| {
												this.active_field = Some(ActiveField::ProjectName);
												window.focus(&this.focus_handle, cx);
												cx.notify();
											}))
											.child(if proj_name_focused {
												format!("{}|", draft.project_name)
											} else {
												draft.project_name.clone()
											}),
									)
									.child(
										div()
											.text_xs()
											.text_color(rgb(0x7c8296))
											.child(analysis.root_dir.display().to_string()),
									)
									.when(analysis.git.is_git_repo, |el| {
										let branch = analysis.git.branch.clone().unwrap_or_else(|| "git".to_string());
										let sha = analysis.git.commit_short.clone().unwrap_or_default();
										el.child(
											div()
												.px_2()
												.py_1()
												.rounded_sm()
												.bg(rgb(0x1e2624))
												.text_xs()
												.text_color(rgb(0x8fe0b3))
												.child(format!("Git: {branch} {sha}")),
										)
									}),
							)
							// Separate Navigation Tabs beneath Project Name
							.child(
								div()
									.p_3()
									.flex()
									.flex_col()
									.gap_1()
									.children(EditorTab::all().iter().copied().enumerate().map(|(idx, tab)| {
										let selected = active_tab == tab;
										div()
											.id(ElementId::Name(SharedString::from(format!("ed-tab-{idx}"))))
											.px_3()
											.py_2()
											.rounded_md()
											.bg(if selected { rgb(0x282a36) } else { rgb(0x14151b) })
											.border_l_2()
											.border_color(if selected { rgb(0xe05a47) } else { rgb(0x14151b) })
											.hover(|s| s.bg(rgb(0x20222d)))
											.cursor_pointer()
											.text_xs()
											.font_weight(if selected { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
											.text_color(if selected { rgb(0xffffff) } else { rgb(0x9ca3b8) })
											.on_click(cx.listener(move |this, _, _, cx| {
												this.editor_tab = tab;
												if tab == EditorTab::UiDesigner {
													if let Some(ui) = &mut this.ui_designer {
														ui.replay();
													}
												}
												cx.notify();
											}))
											.child(tab.label())
									})),
							),
					)
					// Sidebar bottom summary & folder switch
					.child(
						div()
							.p_3()
							.border_t_1()
							.border_color(rgb(0x252834))
							.flex()
							.flex_col()
							.gap_2()
							.child(
								div()
									.text_xs()
									.text_color(rgb(0x888ea2))
									.child(format!("Provider: {}", draft.selected_provider.label())),
							)
							.child(
								div()
									.id("ed-switch-folder")
									.px_3()
									.py_1()
									.rounded_sm()
									.bg(rgb(0x222531))
									.hover(|s| s.bg(rgb(0x2e3242)))
									.cursor_pointer()
									.text_xs()
									.text_color(rgb(0xd4d8e4))
									.on_click(cx.listener(|this, _, _, cx| {
										this.open_file_manager();
										cx.notify();
									}))
									.child("Change Project Folder..."),
							),
					),
			)
			// RIGHT MAIN WORKSPACE AREA
			.child(
				div()
					.flex_1()
					.h_full()
					.flex()
					.flex_col()
					.overflow_hidden()
					// Top status bar
					.child(
						div()
							.h(px(44.0))
							.px_5()
							.bg(rgb(0x16171e))
							.border_b_1()
							.border_color(rgb(0x272a36))
							.flex()
							.items_center()
							.justify_between()
							.child(
								div()
									.text_sm()
									.font_weight(FontWeight::SEMIBOLD)
									.text_color(rgb(0xf0f2f8))
									.child(active_tab.label()),
							)
							.child(
								div()
									.flex()
									.items_center()
									.gap_2()
									.when_some(banner, |el, msg| {
										el.child(
											div()
												.px_2()
												.py_1()
												.rounded_sm()
												.bg(rgb(0x233329))
												.text_xs()
												.text_color(rgb(0x9be29b))
												.child(msg),
										)
									})
									.child(
										div()
											.id("ed-rescan-btn")
											.px_3()
											.py_1()
											.rounded_sm()
											.bg(rgb(0x252834))
											.hover(|s| s.bg(rgb(0x323646)))
											.cursor_pointer()
											.text_xs()
											.text_color(rgb(0xdce0eb))
											.on_click(cx.listener(|this, _, _, cx| {
												if let Some(ref a) = this.current_analysis {
													let dir = a.root_dir.clone();
													this.open_project_folder(&dir);
													this.banner_message = Some("Re-analyzed project folder.".to_string());
												}
												cx.notify();
											}))
											.child("Re-Analyze Folder"),
									),
							),
					)
					// Scrollable tab content
					.child(
						div()
							.id("ed-main-scroll")
							.flex_1()
							.overflow_y_scroll()
							.p_5()
							.child(match active_tab {
								EditorTab::Overview => self.render_tab_overview(&analysis, cx).into_any_element(),
								EditorTab::Providers => self.render_tab_providers(&analysis, &draft, cx).into_any_element(),
								EditorTab::UiDesigner => self.render_tab_ui_designer(window, cx).into_any_element(),
								EditorTab::ScriptsSecurity => self.render_tab_scripts_security(&analysis, &draft, cx).into_any_element(),
								EditorTab::BuildSandbox => self.render_tab_build_sandbox(&analysis, &draft, cx).into_any_element(),
							}),
					),
			)
	}

	fn render_tab_overview(
		&self,
		analysis: &px_analyzer::ProjectAnalysis,
		cx: &mut Context<Self>,
	) -> impl IntoElement {
		let fw_text = if analysis.detected_frameworks.is_empty() {
			"None detected".to_string()
		} else {
			analysis.detected_frameworks.join(", ")
		};
		let ui_badge = if analysis.has_ui_code {
			"GUI / Visual UI Detected"
		} else {
			"CLI / Headless (or unbuilt)"
		};

		div()
			.flex()
			.flex_col()
			.gap_4()
			// Quick Action Banner
			.child(
				div()
					.p_4()
					.rounded_md()
					.bg(rgb(0x21232d))
					.border_1()
					.border_color(rgb(0x313545))
					.flex()
					.items_center()
					.justify_between()
					.child(
						div()
							.flex()
							.flex_col()
							.gap_1()
							.child(
								div()
									.text_sm()
									.font_weight(FontWeight::SEMIBOLD)
									.child(format!("{} ({})", analysis.project_name, analysis.tech_stack.label())),
							)
							.child(
								div()
									.text_xs()
									.text_color(rgb(0x9ca3b8))
									.child(format!("Frameworks: {fw_text} · UI Mode: {ui_badge} · Payload Source: {}", analysis.recommended_source_dir)),
							),
					)
					.child(
						div()
							.id("ov-generate-px")
							.px_4()
							.py_2()
							.rounded_md()
							.bg(rgb(0xe05a47))
							.hover(|s| s.bg(rgb(0xed6b58)))
							.cursor_pointer()
							.text_xs()
							.font_weight(FontWeight::SEMIBOLD)
							.text_color(rgb(0xffffff))
							.on_click(cx.listener(|this, _, _, cx| {
								this.save_active_provider_config();
								cx.notify();
							}))
							.child("Save / Generate app.px + wizard.pxs"),
					),
			)
			// Git Repo Card
			.child(
				section_card("Git Repository Analysis").child(if analysis.git.is_git_repo {
					div()
						.flex()
						.flex_col()
						.gap_1()
						.text_xs()
						.text_color(rgb(0xc8cddb))
						.child(format!("Branch : {}", analysis.git.branch.as_deref().unwrap_or("unknown")))
						.child(format!("Commit : {}", analysis.git.commit_short.as_deref().unwrap_or("uncommitted")))
						.child(format!("Remote : {}", analysis.git.remote_url.as_deref().unwrap_or("none")))
				} else {
					div().text_xs().text_color(rgb(0x888ea2)).child("No .git directory detected in this folder.")
				}),
			)
			// Build & Cache Directories
			.child(
				section_card("Discovered Build & Cache Directories").child(if analysis.cache_dirs.is_empty() {
					div()
						.text_xs()
						.text_color(rgb(0x888ea2))
						.child("No target/, dist/, build/, out/, or node_modules/.cache directory found yet.")
				} else {
					div().flex().flex_col().gap_2().children(analysis.cache_dirs.iter().map(|c| {
						div()
							.px_3()
							.py_2()
							.rounded_sm()
							.bg(rgb(0x181a22))
							.border_1()
							.border_color(rgb(0x282b38))
							.flex()
							.items_center()
							.justify_between()
							.child(
								div()
									.flex()
									.items_center()
									.gap_2()
									.child(div().text_xs().font_weight(FontWeight::SEMIBOLD).child(c.relative_path.clone()))
									.child(
										div()
											.px_2()
											.rounded_sm()
											.bg(rgb(0x252836))
											.text_xs()
											.text_color(rgb(0x8ec5ff))
											.child(c.kind.clone()),
									)
									.when(c.contains_executables, |el| {
										el.child(
											div()
												.px_2()
												.rounded_sm()
												.bg(rgb(0x233829))
												.text_xs()
												.text_color(rgb(0x9be29b))
												.child("Has Executables"),
										)
									}),
							)
							.child(
								div()
									.text_xs()
									.text_color(rgb(0x9ca3b8))
									.child(format!("{} files · {}", c.file_count, format_bytes(c.total_bytes))),
							)
					}))
				}),
			)
			// Binary / PE / ELF Assembly Analysis
			.child(
				section_card("Compiled Binary & Assembly UI Inspection (goblin)").child(if analysis.binaries.is_empty() {
					div()
						.text_xs()
						.text_color(rgb(0x888ea2))
						.child("No .exe, ELF, or Mach-O binaries found in project/cache directories yet.")
				} else {
					div().flex().flex_col().gap_2().children(analysis.binaries.iter().map(|b| {
						let ui_desc = if b.ui_frameworks.is_empty() {
							"No GUI imports detected".to_string()
						} else {
							b.ui_frameworks.join(", ")
						};
						div()
							.p_3()
							.rounded_sm()
							.bg(rgb(0x181a22))
							.border_1()
							.border_color(rgb(0x282b38))
							.flex()
							.flex_col()
							.gap_1()
							.child(
								div()
									.flex()
									.items_center()
									.justify_between()
									.child(div().text_xs().font_weight(FontWeight::SEMIBOLD).child(b.relative_path.clone()))
									.child(
										div()
											.text_xs()
											.text_color(if b.is_gui { rgb(0x9be29b) } else { rgb(0x9ca3b8) })
											.child(format!("{} · {} · {}", b.format, b.arch, b.subsystem)),
									),
							)
							.child(
								div()
									.text_xs()
									.text_color(rgb(0xaab1c4))
									.child(format!(
										"UI Signals: {} · .rsrc: {} · Signed: {} · Size: {}",
										ui_desc,
										if b.has_embedded_resources { "yes" } else { "no" },
										if b.is_authenticode_signed { "yes" } else { "no" },
										format_bytes(b.size_bytes),
									)),
							)
					}))
				}),
			)
			// Existing Installers
			.child(
				section_card("Existing Installer Configurations").child(if analysis.existing_installers.is_empty() {
					div()
						.text_xs()
						.text_color(rgb(0x888ea2))
						.child("No existing .px, .nsi, .iss, .wxs, or .mpdev files found.")
				} else {
					div().flex().flex_col().gap_1().children(analysis.existing_installers.iter().map(|i| {
						div()
							.px_3()
							.py_1()
							.rounded_sm()
							.bg(rgb(0x181a22))
							.flex()
							.items_center()
							.justify_between()
							.child(div().text_xs().child(i.relative_path.clone()))
							.child(div().text_xs().text_color(rgb(0xe05a47)).child(i.provider.label()))
					}))
				}),
			)
	}

	fn render_tab_providers(
		&self,
		analysis: &px_analyzer::ProjectAnalysis,
		draft: &crate::state::ProjectConfigDraft,
		cx: &mut Context<Self>,
	) -> impl IntoElement {
		let all_targets = [
			"exe", "msi", "msix", "winget", "dmg", "pkg", "homebrew", "deb", "rpm", "appimage", "flatpak",
		];

		div()
			.flex()
			.flex_col()
			.gap_4()
			// Provider Switcher (PackageX, Master Packager, NSIS, Inno Setup, WiX)
			.child(
				section_card("Installer Provider Selection").child(
					div()
						.flex()
						.flex_wrap()
						.gap_2()
						.children(analysis.provider_tools.iter().enumerate().map(|(idx, tool)| {
							let prov = tool.provider;
							let selected = draft.selected_provider == prov;
							div()
								.id(ElementId::Name(SharedString::from(format!("prov-pill-{idx}"))))
								.px_3()
								.py_2()
								.rounded_md()
								.bg(if selected { rgb(0x2b2d3c) } else { rgb(0x181a22) })
								.border_1()
								.border_color(if selected { rgb(0xe05a47) } else { rgb(0x2c3040) })
								.cursor_pointer()
								.flex()
								.flex_col()
								.gap_1()
								.on_click(cx.listener(move |this, _, _, cx| {
									if let Some(d) = &mut this.config_draft {
										d.selected_provider = prov;
									}
									cx.notify();
								}))
								.child(
									div()
										.text_xs()
										.font_weight(FontWeight::SEMIBOLD)
										.text_color(if selected { rgb(0xffffff) } else { rgb(0xd0d4e0) })
										.child(prov.label()),
								)
								.child(
									div()
										.text_xs()
										.text_color(if tool.available { rgb(0x9be29b) } else { rgb(0x888ea2) })
										.child(if tool.available {
											format!("Detected: {}", tool.executable_hint)
										} else {
											format!("Config only (.{})", prov.config_extension())
										}),
								)
						})),
				),
			)
			// PackageX / Provider Configuration Fields
			.child(
				section_card("Installer Metadata & Targets").child(
					div()
						.flex()
						.flex_col()
						.gap_3()
						.child(self.editable_row("Version", &draft.version, ActiveField::AppVersion, cx))
						.child(self.editable_row("Publisher", &draft.publisher, ActiveField::Publisher, cx))
						.child(self.editable_row("App ID", &draft.app_id, ActiveField::AppId, cx))
						.child(self.editable_row("Install Dir", &draft.install_dir, ActiveField::InstallDir, cx))
						// Scope & Elevation selectors
						.child(
							div()
								.flex()
								.items_center()
								.gap_4()
								.child(
									div()
										.flex()
										.items_center()
										.gap_2()
										.child(div().text_xs().text_color(rgb(0x9ca3b8)).child("Scope:"))
										.children(["user", "machine", "choice"].into_iter().map(|s| {
											let active = draft.scope == s;
											div()
												.id(ElementId::Name(SharedString::from(format!("scope-{s}"))))
												.px_2()
												.py_1()
												.rounded_sm()
												.bg(if active { rgb(0xe05a47) } else { rgb(0x232632) })
												.cursor_pointer()
												.text_xs()
												.on_click(cx.listener(move |this, _, _, cx| {
													if let Some(d) = &mut this.config_draft {
														d.scope = s.to_string();
													}
													cx.notify();
												}))
												.child(s)
										})),
								)
								.child(
									div()
										.flex()
										.items_center()
										.gap_2()
										.child(div().text_xs().text_color(rgb(0x9ca3b8)).child("Elevate:"))
										.children(["false", "true", "\"auto\""].into_iter().map(|e| {
											let active = draft.elevate == e || (e == "\"auto\"" && draft.elevate == "auto");
											div()
												.id(ElementId::Name(SharedString::from(format!("elev-{e}"))))
												.px_2()
												.py_1()
												.rounded_sm()
												.bg(if active { rgb(0xe05a47) } else { rgb(0x232632) })
												.cursor_pointer()
												.text_xs()
												.on_click(cx.listener(move |this, _, _, cx| {
													if let Some(d) = &mut this.config_draft {
														d.elevate = e.to_string();
													}
													cx.notify();
												}))
												.child(e)
										})),
								),
						)
						// Target toggles
						.child(
							div()
								.flex()
								.flex_col()
								.gap_2()
								.child(div().text_xs().text_color(rgb(0x9ca3b8)).child("PackageX Output Targets:"))
								.child(
									div()
										.flex()
										.flex_wrap()
										.gap_2()
										.children(all_targets.into_iter().map(|t| {
											let on = draft.targets.iter().any(|x| x == t);
											div()
												.id(ElementId::Name(SharedString::from(format!("tgt-{t}"))))
												.px_3()
												.py_1()
												.rounded_sm()
												.bg(if on { rgb(0x28382c) } else { rgb(0x1b1d26) })
												.border_1()
												.border_color(if on { rgb(0x63c782) } else { rgb(0x2f3344) })
												.cursor_pointer()
												.text_xs()
												.text_color(if on { rgb(0xb8f5c8) } else { rgb(0x8c92a6) })
												.on_click(cx.listener(move |this, _, _, cx| {
													if let Some(d) = &mut this.config_draft {
														d.toggle_target(t);
													}
													cx.notify();
												}))
												.child(t)
										})),
								),
						)
						.child(
							div()
								.pt_2()
								.flex()
								.gap_2()
								.child(
									div()
										.id("prov-save-btn")
										.px_4()
										.py_2()
										.rounded_md()
										.bg(rgb(0xe05a47))
										.hover(|s| s.bg(rgb(0xed6b58)))
										.cursor_pointer()
										.text_xs()
										.font_weight(FontWeight::SEMIBOLD)
										.text_color(rgb(0xffffff))
										.on_click(cx.listener(|this, _, _, cx| {
											this.save_active_provider_config();
											cx.notify();
										}))
										.child(format!("Generate / Save {} Config", draft.selected_provider.label())),
								),
						),
				),
			)
	}

	fn render_tab_ui_designer(
		&mut self,
		window: &mut Window,
		cx: &mut Context<Self>,
	) -> impl IntoElement {
		let Some(ui) = &mut self.ui_designer else {
			return div().child("UI Designer not initialized.");
		};
		let still_animating = ui.tick();
		let transition_t = ui.transition_tween.value() as f32;
		let progress_pct = ui.progress_tween.value() as f32;

		let theme = ui.theme.clone();
		let backend = ui.backend.clone();
		let easing_name = ui.easing_name.clone();
		let window_title = ui.window_title.clone();
		let welcome_heading = ui.welcome_heading.clone();
		let accent_rgb = ui.accent_rgb;
		let preview_state = ui.preview_state.clone();
		let is_dark = theme != "winlook.light";

		if still_animating {
			cx.on_next_frame(window, |_, _, cx| {
				cx.notify();
			});
		}

		let card_bg = if is_dark { rgb(0x181a22) } else { rgb(0xf4f5f8) };
		let card_fg = if is_dark { rgb(0xf0f2f8) } else { rgb(0x1b1d24) };
		let sub_fg = if is_dark { rgb(0x9ca3b8) } else { rgb(0x586074) };
		let slide_offset = (1.0 - transition_t) * 24.0;

		div()
			.flex()
			.gap_4()
			// Left Controls
			.child(
				div()
					.w(px(330.0))
					.flex()
					.flex_col()
					.gap_3()
					.child(
						section_card("Custom Installer UI & WinLook wl_animate").child(
							div()
								.flex()
								.flex_col()
								.gap_3()
								.child(self.editable_row("Window Title", &window_title, ActiveField::UiWindowTitle, cx))
								.child(self.editable_row("Welcome Heading", &welcome_heading, ActiveField::UiWelcomeHeading, cx))
								.child(
									div()
										.flex()
										.flex_col()
										.gap_1()
										.child(div().text_xs().text_color(rgb(0x9ca3b8)).child("Theme & Backend:"))
										.child(
											div()
												.flex()
												.flex_wrap()
												.gap_1()
												.children(["winlook.dark", "winlook.light"].into_iter().map(|th| {
													let on = theme == th;
													div()
														.id(ElementId::Name(SharedString::from(format!("th-{th}"))))
														.px_2()
														.py_1()
														.rounded_sm()
														.bg(if on { rgb(0xe05a47) } else { rgb(0x232632) })
														.cursor_pointer()
														.text_xs()
														.on_click(cx.listener(move |this, _, _, cx| {
															if let Some(u) = &mut this.ui_designer {
																u.theme = th.to_string();
																u.replay();
															}
															cx.notify();
														}))
														.child(th)
												}))
												.children(["win10", "win11", "html"].into_iter().map(|bk| {
													let on = backend == bk;
													div()
														.id(ElementId::Name(SharedString::from(format!("bk-{bk}"))))
														.px_2()
														.py_1()
														.rounded_sm()
														.bg(if on { rgb(0x3a64d8) } else { rgb(0x232632) })
														.cursor_pointer()
														.text_xs()
														.on_click(cx.listener(move |this, _, _, cx| {
															if let Some(u) = &mut this.ui_designer {
																u.backend = bk.to_string();
															}
															cx.notify();
														}))
														.child(bk)
												})),
										),
								)
								// WinLook `wl_animate` Easing Picker
								.child(
									div()
										.flex()
										.flex_col()
										.gap_1()
										.child(div().text_xs().text_color(rgb(0x9ca3b8)).child("WinLook wl_animate Curve:"))
										.child(
											div()
												.flex()
												.flex_wrap()
												.gap_1()
												.children(["EaseOutCubic", "EaseInOutCubic", "EaseOutQuad", "EaseOutSine", "Linear"].into_iter().map(|ease| {
													let on = easing_name == ease;
													div()
														.id(ElementId::Name(SharedString::from(format!("ease-{ease}"))))
														.px_2()
														.py_1()
														.rounded_sm()
														.bg(if on { rgb(0xe05a47) } else { rgb(0x232632) })
														.cursor_pointer()
														.text_xs()
														.on_click(cx.listener(move |this, _, _, cx| {
															if let Some(u) = &mut this.ui_designer {
																u.set_easing(ease);
															}
															cx.notify();
														}))
														.child(ease)
												})),
										),
								)
								// Accent Colors
								.child(
									div()
										.flex()
										.items_center()
										.gap_2()
										.child(div().text_xs().text_color(rgb(0x9ca3b8)).child("Accent:"))
										.children([0xe05a47u32, 0x3b82f6, 0x10b981, 0xa855f7, 0xf59e0b].into_iter().enumerate().map(|(i, c)| {
											div()
												.id(ElementId::Name(SharedString::from(format!("acc-{i}"))))
												.size(px(20.0))
												.rounded_sm()
												.bg(rgb(c))
												.border_2()
												.border_color(if accent_rgb == c { rgb(0xffffff) } else { rgb(0x181a22) })
												.cursor_pointer()
												.on_click(cx.listener(move |this, _, _, cx| {
													if let Some(u) = &mut this.ui_designer {
														u.accent_rgb = c;
													}
													cx.notify();
												}))
										})),
								)
								// Screen State Switcher
								.child(
									div()
										.flex()
										.flex_col()
										.gap_1()
										.child(div().text_xs().text_color(rgb(0x9ca3b8)).child("Preview Screen State:"))
										.child(
											div()
												.flex()
												.flex_wrap()
												.gap_1()
												.children(["welcome", "password_prompt", "extracting_files", "finished"].into_iter().map(|st| {
													let on = preview_state == st;
													div()
														.id(ElementId::Name(SharedString::from(format!("st-{st}"))))
														.px_2()
														.py_1()
														.rounded_sm()
														.bg(if on { rgb(0x2c3e50) } else { rgb(0x232632) })
														.border_1()
														.border_color(if on { rgb(0x63b3ed) } else { rgb(0x2c3040) })
														.cursor_pointer()
														.text_xs()
														.on_click(cx.listener(move |this, _, _, cx| {
															if let Some(u) = &mut this.ui_designer {
																u.preview_state = st.to_string();
																u.replay();
															}
															cx.notify();
														}))
														.child(st)
												})),
										),
								)
								// Replay + Save buttons
								.child(
									div()
										.pt_2()
										.flex()
										.gap_2()
										.child(
											div()
												.id("ui-replay-btn")
												.px_3()
												.py_1()
												.rounded_sm()
												.bg(rgb(0x272a36))
												.hover(|s| s.bg(rgb(0x343848)))
												.cursor_pointer()
												.text_xs()
												.on_click(cx.listener(|this, _, _, cx| {
													if let Some(u) = &mut this.ui_designer {
														u.replay();
													}
													cx.notify();
												}))
												.child("▶ Replay wl_animate"),
										)
										.child(
											div()
												.id("ui-save-pxs")
												.px_3()
												.py_1()
												.rounded_sm()
												.bg(rgb(0xe05a47))
												.hover(|s| s.bg(rgb(0xed6b58)))
												.cursor_pointer()
												.text_xs()
												.font_weight(FontWeight::SEMIBOLD)
												.text_color(rgb(0xffffff))
												.on_click(cx.listener(|this, _, _, cx| {
													if let (Some(u), Some(a)) = (&this.ui_designer, &this.current_analysis) {
														match u.save_wizard_pxs(&a.root_dir) {
															Ok(p) => this.banner_message = Some(format!("Saved {}", p.display())),
															Err(e) => this.banner_message = Some(e),
														}
													}
													cx.notify();
												}))
												.child("Save wizard.pxs"),
										),
								),
						),
					),
			)
			// Right Animated Installer Window Preview (driven by wl_animate)
			.child(
				div()
					.flex_1()
					.p_4()
					.rounded_md()
					.bg(rgb(0x13141a))
					.border_1()
					.border_color(rgb(0x282b38))
					.flex()
					.flex_col()
					.items_center()
					.justify_center()
					.gap_3()
					.child(
						div()
							.text_xs()
							.text_color(rgb(0x888ea2))
							.child(format!("Live Preview · WinLook wl_animate ({easing_name}) · Backend: {backend}")),
					)
					.child(
						div()
							.mt(px(slide_offset))
							.w(px(460.0))
							.h(px(310.0))
							.rounded_lg()
							.bg(card_bg)
							.border_1()
							.border_color(rgb(accent_rgb))
							.shadow_lg()
							.flex()
							.flex_col()
							.justify_between()
							.overflow_hidden()
							// Preview Window Titlebar
							.child(
								div()
									.h(px(38.0))
									.px_4()
									.border_b_1()
									.border_color(rgb(0x2c3040))
									.flex()
									.items_center()
									.justify_between()
									.child(
										div()
											.text_xs()
											.font_weight(FontWeight::SEMIBOLD)
											.text_color(card_fg)
											.child(window_title),
									)
									.child(
										div()
											.px_2()
											.py_1()
											.rounded_sm()
											.bg(rgb(accent_rgb))
											.text_xs()
											.text_color(rgb(0xffffff))
											.child(preview_state.clone()),
									),
							)
							// Preview Body
							.child(
								div()
									.flex_1()
									.p_5()
									.flex()
									.flex_col()
									.justify_center()
									.gap_3()
									.child(
										div()
											.text_lg()
											.font_weight(FontWeight::BOLD)
											.text_color(card_fg)
											.child(match preview_state.as_str() {
												"password_prompt" => "Unlock Encrypted Installer".to_string(),
												"extracting_files" => "Extracting Application Files...".to_string(),
												"finished" => "Installation Complete".to_string(),
												_ => welcome_heading,
											}),
									)
									.child(
										div()
											.text_xs()
											.text_color(sub_fg)
											.child(match preview_state.as_str() {
												"password_prompt" => "Enter passphrase or Recovery Key to unlock payload.",
												"extracting_files" => "Same-volume atomic staging + WASM hook verification.",
												"finished" => "White-labeled installation verified and committed.",
												_ => "Ready to install with rollback protection.",
											}),
									)
									// Animated progress bar powered by wl_animate
									.child(
										div()
											.w_full()
											.h(px(10.0))
											.rounded_full()
											.bg(rgb(0x2b2e3b))
											.overflow_hidden()
											.child(
												div()
													.h_full()
													.w(px(3.8 * progress_pct))
													.rounded_full()
													.bg(rgb(accent_rgb)),
											),
									),
							)
							// Preview Footer
							.child(
								div()
									.h(px(46.0))
									.px_4()
									.border_t_1()
									.border_color(rgb(0x2c3040))
									.flex()
									.items_center()
									.justify_between()
									.child(
										div()
											.text_xs()
											.text_color(sub_fg)
											.child(format!("wl_animate progress: {:.0}%", progress_pct)),
									)
									.child(
										div()
											.px_4()
											.py_1()
											.rounded_sm()
											.bg(rgb(accent_rgb))
											.text_xs()
											.font_weight(FontWeight::SEMIBOLD)
											.text_color(rgb(0xffffff))
											.child(if preview_state == "finished" { "Finish" } else { "Install" }),
									),
							),
					),
			)
	}

	fn render_tab_scripts_security(
		&self,
		analysis: &px_analyzer::ProjectAnalysis,
		draft: &crate::state::ProjectConfigDraft,
		cx: &mut Context<Self>,
	) -> impl IntoElement {
		let spx_files: Vec<_> = std::fs::read_dir(&analysis.root_dir)
			.ok()
			.into_iter()
			.flatten()
			.flatten()
			.filter(|e| e.path().extension().is_some_and(|x| x == "px" || x == "s"))
			.map(|e| e.path())
			.collect();
		let setup_spx = analysis.root_dir.join("setup.s.px");
		let spx_audit = if setup_spx.is_file() {
			match px_script::compile_spx_file(&setup_spx) {
				Ok(compiled) => format!(
					"setup.s.px compiled to {} bytes WASM · Capabilities: [{}]",
					compiled.wasm_bytes.len(),
					compiled.capabilities.join(", ")
				),
				Err(e) => format!("setup.s.px error: {e}"),
			}
		} else {
			format!("No setup.s.px present ({} .px files in root).", spx_files.len())
		};

		div()
			.flex()
			.flex_col()
			.gap_4()
			.child(
				section_card("WASM Hook Scripting (.s.px)").child(
					div()
						.text_xs()
						.text_color(rgb(0xc8cddb))
						.child(spx_audit),
				),
			)
			.child(
				section_card("Multi-Slot AEAD Password Sealing (Argon2id + XChaCha20-Poly1305)").child(
					div()
						.flex()
						.flex_col()
						.gap_3()
						.child(
							div()
								.flex()
								.items_center()
								.gap_3()
								.child(
									div()
										.id("sec-toggle-seal")
										.px_3()
										.py_1()
										.rounded_sm()
										.bg(if draft.password_sealing { rgb(0xe05a47) } else { rgb(0x252834) })
										.cursor_pointer()
										.text_xs()
										.on_click(cx.listener(|this, _, _, cx| {
											if let Some(d) = &mut this.config_draft {
												d.password_sealing = !d.password_sealing;
											}
											cx.notify();
										}))
										.child(if draft.password_sealing {
											"Password Sealing: ENABLED"
										} else {
											"Password Sealing: DISABLED"
										}),
								)
								.children(["key", "x25519"].into_iter().map(|rm| {
									let on = draft.recovery_mode == rm;
									div()
										.id(ElementId::Name(SharedString::from(format!("rec-{rm}"))))
										.px_2()
										.py_1()
										.rounded_sm()
										.bg(if on { rgb(0x2d3a4b) } else { rgb(0x222531) })
										.cursor_pointer()
										.text_xs()
										.on_click(cx.listener(move |this, _, _, cx| {
											if let Some(d) = &mut this.config_draft {
												d.recovery_mode = rm.to_string();
											}
											cx.notify();
										}))
										.child(format!("Recovery: {rm}"))
								})),
						)
						.child(
							div()
								.id("sec-save-btn")
								.w(px(180.0))
								.px_3()
								.py_2()
								.rounded_sm()
								.bg(rgb(0xe05a47))
								.cursor_pointer()
								.text_xs()
								.font_weight(FontWeight::SEMIBOLD)
								.text_color(rgb(0xffffff))
								.on_click(cx.listener(|this, _, _, cx| {
									this.save_active_provider_config();
									cx.notify();
								}))
								.child("Save Security to app.px"),
						),
				),
			)
	}

	fn render_tab_build_sandbox(
		&self,
		analysis: &px_analyzer::ProjectAnalysis,
		draft: &crate::state::ProjectConfigDraft,
		cx: &mut Context<Self>,
	) -> impl IntoElement {
		let logs = self.build_logs.clone();
		let has_app_px = analysis.root_dir.join("app.px").is_file();

		div()
			.flex()
			.flex_col()
			.gap_4()
			.child(
				section_card("Build, Check & Sandbox Test Actions").child(
					div()
						.flex()
						.flex_wrap()
						.gap_2()
						.child(
							div()
								.id("bld-check-btn")
								.px_3()
								.py_2()
								.rounded_sm()
								.bg(rgb(0x272a38))
								.hover(|s| s.bg(rgb(0x34384a)))
								.cursor_pointer()
								.text_xs()
								.on_click(cx.listener(|this, _, _, cx| {
									this.run_packx_check();
									cx.notify();
								}))
								.child("Check Manifest (app.px)"),
						)
						.child(
							div()
								.id("bld-exe-btn")
								.px_4()
								.py_2()
								.rounded_sm()
								.bg(rgb(0xe05a47))
								.hover(|s| s.bg(rgb(0xed6b58)))
								.cursor_pointer()
								.text_xs()
								.font_weight(FontWeight::SEMIBOLD)
								.text_color(rgb(0xffffff))
								.on_click(cx.listener(|this, _, _, cx| {
									this.run_build_installer();
									cx.notify();
								}))
								.child(format!("Build ({})", draft.selected_provider.label())),
						)
						.child(
							div()
								.id("bld-sandbox-btn")
								.px_3()
								.py_2()
								.rounded_sm()
								.bg(rgb(0x27382c))
								.hover(|s| s.bg(rgb(0x324a39)))
								.cursor_pointer()
								.text_xs()
								.text_color(rgb(0xb8f5c8))
								.on_click(cx.listener(|this, _, _, cx| {
									this.run_sandbox_test();
									cx.notify();
								}))
								.child("Run Desktop Sandbox Test"),
						)
						.when(!has_app_px, |el| {
							el.child(
								div()
									.text_xs()
									.text_color(rgb(0xe8c468))
									.child("Tip: app.px will be generated automatically if not present."),
							)
						}),
				),
			)
			.child(
				section_card("Console Output").child(
					div()
						.id("bld-log-scroll")
						.h(px(320.0))
						.overflow_y_scroll()
						.p_3()
						.rounded_sm()
						.bg(rgb(0x0f1015))
						.border_1()
						.border_color(rgb(0x262934))
						.flex()
						.flex_col()
						.gap_1()
						.children(logs.into_iter().map(|line| {
							div()
								.text_xs()
								.text_color(rgb(0xcbd2e4))
								.child(line)
						})),
				),
			)
	}

	fn editable_row(
		&self,
		label: &str,
		value: &str,
		field: ActiveField,
		cx: &mut Context<Self>,
	) -> impl IntoElement {
		let focused = self.active_field == Some(field);
		let id_str = format!("field-{label}");
		div()
			.flex()
			.items_center()
			.gap_3()
			.child(
				div()
					.w(px(120.0))
					.text_xs()
					.text_color(rgb(0x9ca3b8))
					.child(label.to_string()),
			)
			.child(
				div()
					.id(ElementId::Name(SharedString::from(id_str)))
					.flex_1()
					.px_3()
					.py_1()
					.rounded_sm()
					.bg(rgb(0x111218))
					.border_1()
					.border_color(if focused { rgb(0xe05a47) } else { rgb(0x2b2e3c) })
					.cursor_text()
					.text_xs()
					.text_color(rgb(0xe8ebf4))
					.on_click(cx.listener(move |this, _, window, cx| {
						this.active_field = Some(field);
						window.focus(&this.focus_handle, cx);
						cx.notify();
					}))
					.child(if focused {
						format!("{value}|")
					} else {
						value.to_string()
					}),
			)
	}
}

fn section_card(title: &str) -> gpui::Div {
	div()
		.p_4()
		.rounded_md()
		.bg(rgb(0x1f212a))
		.border_1()
		.border_color(rgb(0x2c303f))
		.flex()
		.flex_col()
		.gap_3()
		.child(
			div()
				.text_xs()
				.font_weight(FontWeight::BOLD)
				.text_color(rgb(0x888ea2))
				.child(title.to_uppercase()),
		)
}
