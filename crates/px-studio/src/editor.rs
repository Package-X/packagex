//! Part 2 of PackageX Studio: Main Studio Editor with a persistent Left Sidebar
//! (Project Name at the top defaulting to the selected folder name + all 7 PackageX tabs:
//! Overview & Analysis, Package & Targets, Steps & Pipeline, Scripts & Languages,
//! UI Editor (WinLook), Security/Signing/Updater, and Build/Inspect/Sandbox).

use crate::file_manager::format_bytes;
use crate::state::{studio_store_path, ActiveField, EditorTab, ProjectConfigDraft};
use crate::text_edit::render_single_line_text;
use crate::PackageXStudio;
use gpui::{
	div, prelude::*, px, rgb, ClickEvent, Context, ElementId, FontWeight, SharedString, Window,
};
use px_analyzer::ProjectAnalysis;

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
			// LEFT SIDEBAR: Top = Project Name (defaults to folder name) + all PackageX tabs beneath
			.child(
				div()
					.w(px(260.0))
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
									// Editable Project Name (defaults to folder name)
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
											.on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
												let clicks = match ev {
													ClickEvent::Mouse(m) => m.down.click_count,
													_ => 1,
												};
												this.focus_field(ActiveField::ProjectName, window, cx, clicks >= 2);
											}))
											.child(render_single_line_text(
												&draft.project_name,
												"Project Name...",
												&self.text_edit,
												proj_name_focused,
												0xf4f6fa,
												0x6e7487,
											)),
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
												if tab == EditorTab::UiEditor {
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
									.child(format!(
										"Provider: {} · {} steps",
										draft.selected_provider.label(),
										draft.steps.len()
									)),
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
										this.open_file_manager(cx);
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
											.id("ed-save-all-btn")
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
												this.save_active_provider_config();
												cx.notify();
											}))
											.child("Save Project Config"),
									)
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
													this.begin_analyzing_folder(dir, cx);
												}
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
								EditorTab::PackageTargets => self.render_tab_providers(&analysis, &draft, cx).into_any_element(),
								EditorTab::StepsPipeline => self.render_tab_steps_pipeline(&analysis, &draft, cx).into_any_element(),
								EditorTab::ScriptsLanguages => self.render_tab_scripts_languages(&analysis, &draft, cx).into_any_element(),
								EditorTab::UiEditor => self.render_tab_ui_designer(window, cx).into_any_element(),
								EditorTab::SecuritySigningUpdater => self.render_tab_security_signing_updater(&draft, cx).into_any_element(),
								EditorTab::BuildSandbox => self.render_tab_build_sandbox(&analysis, &draft, cx).into_any_element(),
							}),
					),
			)
	}

	fn render_tab_overview(
		&self,
		analysis: &ProjectAnalysis,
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
		let registry_path = studio_store_path().display().to_string();

		div()
			.flex()
			.flex_col()
			.gap_4()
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
									.child(format!("Frameworks: {fw_text} · UI Mode: {ui_badge} · Source: {}", analysis.recommended_source_dir)),
							)
							.child(
								div()
									.text_xs()
									.text_color(rgb(0x7c8296))
									.child(format!("Studio Registry: {registry_path} | Project Manifest: {}/app.px", analysis.root_dir.display())),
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
							.child("Save app.px + wizard.pxs"),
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
			// Compiled Binary & Assembly Inspection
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
			// Detected Scripts & Existing Installers
			.child(
				section_card("Detected Scripts & Cross-OS Gaps").child(if analysis.scripts.is_empty() {
					div().text_xs().text_color(rgb(0x888ea2)).child("No .s.px, .ps1, .sh, .bat, or .py scripts detected yet.")
				} else {
					div()
						.flex()
						.flex_col()
						.gap_1()
						.children(analysis.scripts.iter().map(|s| {
							div()
								.px_3()
								.py_1()
								.rounded_sm()
								.bg(rgb(0x181a22))
								.flex()
								.items_center()
								.justify_between()
								.child(div().text_xs().child(format!("{} ({})", s.relative_path, s.language)))
								.child(div().text_xs().text_color(rgb(0x8ec5ff)).child(format!("target: {}", s.target_os_hint)))
						}))
						.children(analysis.script_gaps.iter().map(|g| {
							div().px_3().py_1().rounded_sm().bg(rgb(0x362b1a)).text_xs().text_color(rgb(0xf7d88b)).child(format!("! {g}"))
						}))
				}),
			)
			.child(
				section_card("Existing Installer Configurations").child(if analysis.existing_installers.is_empty() {
					div().text_xs().text_color(rgb(0x888ea2)).child("No existing .px, .nsi, .iss, .wxs, or .mpdev files found.")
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
		analysis: &ProjectAnalysis,
		draft: &ProjectConfigDraft,
		cx: &mut Context<Self>,
	) -> impl IntoElement {
		let all_targets = [
			"exe", "msi", "msix", "winget", "dmg", "pkg", "homebrew", "deb", "rpm", "appimage", "flatpak",
		];

		div()
			.flex()
			.flex_col()
			.gap_4()
			// Provider Switcher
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
			// Full [package] & [assembly] Configuration
			.child(
				section_card("Package Metadata, Scope, Compression, Electron & Output Targets").child(
					div()
						.flex()
						.flex_col()
						.gap_3()
						.child(self.editable_row("Version", &draft.version, ActiveField::AppVersion, cx))
						.child(self.editable_row("Publisher", &draft.publisher, ActiveField::Publisher, cx))
						.child(self.editable_row("App ID", &draft.app_id, ActiveField::AppId, cx))
						.child(self.editable_row("Install Dir", &draft.install_dir, ActiveField::InstallDir, cx))
						.child(self.editable_row("App Exe", &draft.app_exe, ActiveField::AppExe, cx))
						.child(self.editable_row("Bin Exports", &draft.bin_exports, ActiveField::BinExports, cx))
						.child(self.editable_row("Add To $PATH", &draft.add_to_path, ActiveField::AddToPath, cx))
						// Template selector
						.child(
							div()
								.flex()
								.flex_wrap()
								.items_center()
								.gap_2()
								.child(div().text_xs().text_color(rgb(0x9ca3b8)).child("Template:"))
								.children(["desktop-app", "cli-path-app", "hybrid-app", "system-service"].into_iter().map(|tpl| {
									let on = draft.template == tpl;
									div()
										.id(ElementId::Name(SharedString::from(format!("tpl-{tpl}"))))
										.px_2()
										.py_1()
										.rounded_sm()
										.bg(if on { rgb(0xe05a47) } else { rgb(0x232632) })
										.cursor_pointer()
										.text_xs()
										.on_click(cx.listener(move |this, _, _, cx| {
											if let Some(d) = &mut this.config_draft {
												d.template = tpl.to_string();
											}
											cx.notify();
										}))
										.child(tpl)
								})),
						)
						// Scope + Elevate + Compression + Reproducible + SBOM + Electron
						.child(
							div()
								.flex()
								.flex_wrap()
								.items_center()
								.gap_4()
								.child(
									div()
										.flex()
										.items_center()
										.gap_1()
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
										.gap_1()
										.child(div().text_xs().text_color(rgb(0x9ca3b8)).child("Elevate:"))
										.children(["false", "true", "auto"].into_iter().map(|e| {
											let active = draft.elevate == e || (e == "auto" && draft.elevate == "\"auto\"");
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
								)
								.child(
									div()
										.flex()
										.items_center()
										.gap_1()
										.child(div().text_xs().text_color(rgb(0x9ca3b8)).child("Compression:"))
										.children(["zstd", "lzma", "none"].into_iter().map(|c| {
											let active = draft.compression == c;
											div()
												.id(ElementId::Name(SharedString::from(format!("cmp-{c}"))))
												.px_2()
												.py_1()
												.rounded_sm()
												.bg(if active { rgb(0x3a64d8) } else { rgb(0x232632) })
												.cursor_pointer()
												.text_xs()
												.on_click(cx.listener(move |this, _, _, cx| {
													if let Some(d) = &mut this.config_draft {
														d.compression = c.to_string();
													}
													cx.notify();
												}))
												.child(c)
										})),
								),
						)
						.child(
							div()
								.flex()
								.flex_wrap()
								.items_center()
								.gap_3()
								.child(
									div()
										.id("pkg-repro-toggle")
										.px_2()
										.py_1()
										.rounded_sm()
										.bg(if draft.reproducible { rgb(0x28382c) } else { rgb(0x232632) })
										.cursor_pointer()
										.text_xs()
										.on_click(cx.listener(|this, _, _, cx| {
											if let Some(d) = &mut this.config_draft {
												d.reproducible = !d.reproducible;
											}
											cx.notify();
										}))
										.child(if draft.reproducible { "Reproducible: ON" } else { "Reproducible: OFF" }),
								)
								.child(
									div()
										.id("pkg-dir-override-toggle")
										.px_2()
										.py_1()
										.rounded_sm()
										.bg(if draft.allow_user_dir_override { rgb(0x28382c) } else { rgb(0x232632) })
										.cursor_pointer()
										.text_xs()
										.on_click(cx.listener(|this, _, _, cx| {
											if let Some(d) = &mut this.config_draft {
												d.allow_user_dir_override = !d.allow_user_dir_override;
											}
											cx.notify();
										}))
										.child(if draft.allow_user_dir_override { "Dir Override: YES" } else { "Dir Override: NO" }),
								)
								.child(
									div()
										.flex()
										.items_center()
										.gap_1()
										.child(div().text_xs().text_color(rgb(0x9ca3b8)).child("SBOM:"))
										.children(["cyclonedx", "spdx", "none"].into_iter().map(|sb| {
											let active = draft.generate_sbom == sb;
											div()
												.id(ElementId::Name(SharedString::from(format!("sbom-{sb}"))))
												.px_2()
												.py_1()
												.rounded_sm()
												.bg(if active { rgb(0x2d3a4b) } else { rgb(0x232632) })
												.cursor_pointer()
												.text_xs()
												.on_click(cx.listener(move |this, _, _, cx| {
													if let Some(d) = &mut this.config_draft {
														d.generate_sbom = sb.to_string();
													}
													cx.notify();
												}))
												.child(sb)
										})),
								)
								.child(
									div()
										.flex()
										.items_center()
										.gap_1()
										.child(div().text_xs().text_color(rgb(0x9ca3b8)).child("Electron:"))
										.children(["prompt", "enabled", "disabled"].into_iter().map(|el_opt| {
											let active = draft.electron_optimization == el_opt;
											div()
												.id(ElementId::Name(SharedString::from(format!("elec-{el_opt}"))))
												.px_2()
												.py_1()
												.rounded_sm()
												.bg(if active { rgb(0x2d3a4b) } else { rgb(0x232632) })
												.cursor_pointer()
												.text_xs()
												.on_click(cx.listener(move |this, _, _, cx| {
													if let Some(d) = &mut this.config_draft {
														d.electron_optimization = el_opt.to_string();
													}
													cx.notify();
												}))
												.child(el_opt)
										})),
								),
						)
						// Target toggles
						.child(
							div()
								.flex()
								.flex_col()
								.gap_2()
								.child(div().text_xs().text_color(rgb(0x9ca3b8)).child("PackageX Output Targets (11 Supported):"))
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

	fn render_tab_security_signing_updater(
		&self,
		draft: &ProjectConfigDraft,
		cx: &mut Context<Self>,
	) -> impl IntoElement {
		div()
			.flex()
			.flex_col()
			.gap_4()
			// Multi-Slot AEAD Password Sealing
			.child(
				section_card("Multi-Slot AEAD Password Sealing (Argon2id + XChaCha20-Poly1305)").child(
					div()
						.flex()
						.flex_col()
						.gap_3()
						.child(
							div()
								.flex()
								.flex_wrap()
								.items_center()
								.gap_2()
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
								.children(["none", "key", "pubkey"].into_iter().map(|rm| {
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
						.child(self.editable_row("Recovery Pubkey", &draft.recovery_pubkey, ActiveField::SecurityRecoveryPubkey, cx))
						.child(self.editable_row("Helpdesk Contact", &draft.recovery_contact, ActiveField::SecurityRecoveryContact, cx)),
				),
			)
			// Signing section
			.child(
				section_card("Authenticode, Notarization & GPG Signing ([signing])").child(
					div()
						.flex()
						.flex_wrap()
						.items_center()
						.gap_2()
						.child(div().text_xs().text_color(rgb(0x9ca3b8)).child("Windows:"))
						.children(["none", "local-ca", "signtool", "osslsigncode", "azure-trusted-signing"].into_iter().map(|sw| {
							let on = draft.sign_windows == sw;
							div()
								.id(ElementId::Name(SharedString::from(format!("sw-{sw}"))))
								.px_2()
								.py_1()
								.rounded_sm()
								.bg(if on { rgb(0xe05a47) } else { rgb(0x232632) })
								.cursor_pointer()
								.text_xs()
								.on_click(cx.listener(move |this, _, _, cx| {
									if let Some(d) = &mut this.config_draft {
										d.sign_windows = sw.to_string();
									}
									cx.notify();
								}))
								.child(sw)
						}))
						.child(
							div()
								.id("sig-mac")
								.px_2()
								.py_1()
								.rounded_sm()
								.bg(if draft.sign_macos_notarize { rgb(0x28382c) } else { rgb(0x232632) })
								.cursor_pointer()
								.text_xs()
								.on_click(cx.listener(|this, _, _, cx| {
									if let Some(d) = &mut this.config_draft {
										d.sign_macos_notarize = !d.sign_macos_notarize;
									}
									cx.notify();
								}))
								.child(if draft.sign_macos_notarize { "macOS Notarize: ON" } else { "macOS Notarize: OFF" }),
						)
						.child(
							div()
								.id("sig-lin")
								.px_2()
								.py_1()
								.rounded_sm()
								.bg(if draft.sign_linux_gpg { rgb(0x28382c) } else { rgb(0x232632) })
								.cursor_pointer()
								.text_xs()
								.on_click(cx.listener(|this, _, _, cx| {
									if let Some(d) = &mut this.config_draft {
										d.sign_linux_gpg = !d.sign_linux_gpg;
									}
									cx.notify();
								}))
								.child(if draft.sign_linux_gpg { "Linux GPG: ON" } else { "Linux GPG: OFF" }),
						),
				),
			)
			// Updater section
			.child(
				section_card("Signed Auto-Updater & zstd Delta Patching ([updater])").child(
					div()
						.flex()
						.flex_col()
						.gap_2()
						.child(
							div()
								.flex()
								.items_center()
								.gap_3()
								.child(
									div()
										.id("upd-toggle")
										.px_3()
										.py_1()
										.rounded_sm()
										.bg(if draft.updater_enabled { rgb(0xe05a47) } else { rgb(0x252834) })
										.cursor_pointer()
										.text_xs()
										.on_click(cx.listener(|this, _, _, cx| {
											if let Some(d) = &mut this.config_draft {
												d.updater_enabled = !d.updater_enabled;
											}
											cx.notify();
										}))
										.child(if draft.updater_enabled { "Auto-Updater: ENABLED" } else { "Auto-Updater: DISABLED" }),
								)
								.child(
									div()
										.text_xs()
										.text_color(rgb(0x9ca3b8))
										.child(format!("Delta: {} · Interval: {}h", draft.updater_delta_patching, draft.updater_interval_hours)),
								),
						)
						.child(self.editable_row("Feed URL", &draft.updater_feed_url, ActiveField::UpdaterFeedUrl, cx))
						.child(self.editable_row("Version JSONPath", &draft.updater_version_path, ActiveField::UpdaterVersionPath, cx))
						.child(self.editable_row("URL JSONPath", &draft.updater_download_url_path, ActiveField::UpdaterDownloadUrlPath, cx))
						.child(self.editable_row("SHA-256 JSONPath", &draft.updater_sha256_path, ActiveField::UpdaterSha256Path, cx))
						.child(
							div()
								.pt_2()
								.child(
									div()
										.id("sec-save-btn")
										.w(px(210.0))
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
										.child("Save Security, Signing & Updater"),
								),
						),
				),
			)
	}

	fn render_tab_build_sandbox(
		&self,
		analysis: &ProjectAnalysis,
		draft: &ProjectConfigDraft,
		cx: &mut Context<Self>,
	) -> impl IntoElement {
		let logs = self.build_logs.clone();
		let has_app_px = analysis.root_dir.join("app.px").is_file();

		div()
			.flex()
			.flex_col()
			.gap_4()
			.child(
				section_card("Build, Inspect (-packagex-detail), Dry-Run & Desktop Sandbox").child(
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
								.child(format!("Build Targets ({})", draft.targets.join(", "))),
						)
						.child(
							div()
								.id("bld-inspect-btn")
								.px_3()
								.py_2()
								.rounded_sm()
								.bg(rgb(0x283244))
								.hover(|s| s.bg(rgb(0x36445c)))
								.cursor_pointer()
								.text_xs()
								.text_color(rgb(0x8ec5ff))
								.on_click(cx.listener(|this, _, _, cx| {
									this.run_inspect_built_installer();
									cx.notify();
								}))
								.child("Inspect (-packagex-detail)"),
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
				section_card("Console & Inspection Output").child(
					div()
						.id("bld-log-scroll")
						.h(px(340.0))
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

	/// Reusable QoL text row supporting caret placement, `Ctrl+A` select-all highlighting,
	/// `Ctrl+C`/`X`/`V` clipboard, word jumps, and double-click-to-select-all.
	pub(crate) fn editable_row(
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
			.gap_2()
			.child(
				div()
					.w(px(116.0))
					.text_xs()
					.text_color(rgb(0x9ca3b8))
					.child(label.to_string()),
			)
			.child(
				div()
					.id(ElementId::Name(SharedString::from(id_str)))
					.flex_1()
					.px_2()
					.py_1()
					.rounded_sm()
					.bg(rgb(0x111218))
					.border_1()
					.border_color(if focused { rgb(0xe05a47) } else { rgb(0x2b2e3c) })
					.cursor_text()
					.text_xs()
					.on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
						let clicks = match ev {
							ClickEvent::Mouse(m) => m.down.click_count,
							_ => 1,
						};
						this.focus_field(field, window, cx, clicks >= 2);
					}))
					.child(render_single_line_text(
						value,
						"...",
						&self.text_edit,
						focused,
						0xe8ebf4,
						0x6e7487,
					)),
			)
	}
}

pub fn section_card(title: &str) -> gpui::Div {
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
