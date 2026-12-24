//! Interactive "Steps & Pipeline" and "Scripts & Languages" Studio tabs.
//! Lets users visually create steps, download remote scripts & auto-compile them into
//! standalone helper binaries (`<step_id>.exe`), map `.ps1` / `.sh` / `.s.px` script extensions
//! per OS, generate missing OS counterparts (e.g., `.ps1` -> Linux `.sh`), and audit `.s.px` WASM.

use crate::editor::section_card;
use crate::file_manager::format_bytes;
use crate::state::{
	build_script_helper_binary, download_and_build_script_step, generate_script_counterpart,
	sanitize_id, ActiveField, EditableStep, ProjectConfigDraft, StepOsScope,
};
use crate::text_edit::render_single_line_text;
use crate::PackageXStudio;
use gpui::{
	div, prelude::*, px, rgb, ClickEvent, Context, ElementId, FontWeight, SharedString,
};
use px_analyzer::ProjectAnalysis;

impl PackageXStudio {
	/// Renders the "Steps & Pipeline" tab (`[[assembly.steps]]` + `[[assembly.<os>.steps]]`).
	pub fn render_tab_steps_pipeline(
		&self,
		analysis: &ProjectAnalysis,
		draft: &ProjectConfigDraft,
		cx: &mut Context<Self>,
	) -> impl IntoElement {
		let sel_idx = draft
			.selected_step_idx
			.min(draft.steps.len().saturating_sub(1));
		let selected_step = draft.steps.get(sel_idx).cloned();
		let step_count = draft.steps.len();

		div()
			.flex()
			.flex_col()
			.gap_4()
			// Card 1: Download Script & Auto-Generate Helper Bin (.exe / bin)
			.child(
				section_card("Create Step from Script URL & Auto-Build Helper Binary (.exe / bin)").child(
					div()
						.flex()
						.flex_col()
						.gap_2()
						.child(
							div()
								.text_xs()
								.text_color(rgb(0x9ca3b8))
								.child("Fetches a remote or local script, computes SHA-256, compiles a sandboxed .s.px WASM hook, and builds a helper executable inside .packx/bin/."),
						)
						.child(
							div()
								.flex()
								.gap_3()
								.child(div().w(px(260.0)).child(self.editable_row(
									"Step ID",
									&draft.download_step_id,
									ActiveField::DownloadStepId,
									cx,
								)))
								.child(div().flex_1().child(self.editable_row(
									"Script URL / Path",
									&draft.download_step_url,
									ActiveField::DownloadStepUrl,
									cx,
								))),
						)
						.child(
							div()
								.flex()
								.items_center()
								.gap_3()
								.child(div().flex_1().child(self.editable_row(
									"SHA-256 Pin (opt)",
									&draft.download_step_sha256,
									ActiveField::DownloadStepSha256,
									cx,
								)))
								.child(
									div()
										.flex()
										.items_center()
										.gap_1()
										.children(StepOsScope::all().iter().copied().enumerate().map(|(i, scope)| {
											let on = draft.download_step_os == scope;
											div()
												.id(ElementId::Name(SharedString::from(format!("dl-os-{i}"))))
												.px_2()
												.py_1()
												.rounded_sm()
												.bg(if on { rgb(0xe05a47) } else { rgb(0x232632) })
												.cursor_pointer()
												.text_xs()
												.on_click(cx.listener(move |this, _, _, cx| {
													if let Some(d) = &mut this.config_draft {
														d.download_step_os = scope;
													}
													cx.notify();
												}))
												.child(scope.label())
										})),
								)
								.child(
									div()
										.flex()
										.items_center()
										.gap_1()
										.children(["pre", "install", "post"].into_iter().map(|ph| {
											let on = draft.download_step_phase == ph;
											div()
												.id(ElementId::Name(SharedString::from(format!("dl-ph-{ph}"))))
												.px_2()
												.py_1()
												.rounded_sm()
												.bg(if on { rgb(0x3a64d8) } else { rgb(0x232632) })
												.cursor_pointer()
												.text_xs()
												.on_click(cx.listener(move |this, _, _, cx| {
													if let Some(d) = &mut this.config_draft {
														d.download_step_phase = ph.to_string();
													}
													cx.notify();
												}))
												.child(ph)
										})),
								),
						)
						.child(
							div()
								.pt_1()
								.flex()
								.items_center()
								.gap_2()
								.child(
									div()
										.id("dl-build-btn")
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
											this.action_download_and_build_step();
											cx.notify();
										}))
										.child("Download Script & Auto-Build Helper Bin (.exe / bin)"),
								),
						),
				),
			)
			// Card 2: Quick Add + Pipeline Step List + Selected Step Inspector
			.child(
				section_card("Ordered Assembly Steps & OS Scoping").child(
					div()
						.flex()
						.gap_4()
						// Left step list + quick-add buttons
						.child(
							div()
								.w(px(360.0))
								.flex()
								.flex_col()
								.gap_2()
								.child(
									div()
										.flex()
										.flex_wrap()
										.gap_1()
										.child(add_step_btn("add-st-ext", "+ Extract", StepOsScope::All, "extract", cx))
										.child(add_step_btn("add-st-spx", "+ .s.px Hook", StepOsScope::All, "script", cx))
										.child(add_step_btn("add-st-dep", "+ Dependency", StepOsScope::All, "dependency", cx))
										.child(add_step_btn("add-st-ps1", "+ Win .ps1", StepOsScope::Windows, "powershell", cx))
										.child(add_step_btn("add-st-sh", "+ Linux .sh", StepOsScope::Linux, "shell", cx)),
								)
								.child(
									div()
										.id("steps-list-scroll")
										.max_h(px(330.0))
										.overflow_y_scroll()
										.flex()
										.flex_col()
										.gap_1()
										.children(draft.steps.iter().enumerate().map(|(idx, st)| {
											let is_sel = sel_idx == idx;
											div()
												.id(ElementId::Name(SharedString::from(format!("step-row-{idx}"))))
												.p_2()
												.rounded_sm()
												.bg(if is_sel { rgb(0x2a2d3d) } else { rgb(0x181a22) })
												.border_1()
												.border_color(if is_sel { rgb(0xe05a47) } else { rgb(0x282b38) })
												.cursor_pointer()
												.flex()
												.flex_col()
												.gap_1()
												.on_click(cx.listener(move |this, _, _, cx| {
													if let Some(d) = &mut this.config_draft {
														d.selected_step_idx = idx;
													}
													cx.notify();
												}))
												.child(
													div()
														.flex()
														.items_center()
														.justify_between()
														.child(
															div()
																.text_xs()
																.font_weight(FontWeight::SEMIBOLD)
																.text_color(rgb(0xf0f2f8))
																.child(format!("{}. {}", idx + 1, st.id)),
														)
														.child(
															div()
																.flex()
																.gap_1()
																.child(badge_pill(&st.phase, 0x26354d, 0x8ec5ff))
																.child(badge_pill(st.os_scope.label(), 0x28362a, 0x9be29b)),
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
																.text_color(rgb(0x8c92a4))
																.child(format!("type={} · {}", st.step_type, st.label)),
														)
														.when(!st.generated_bin.is_empty(), |el| {
															el.child(badge_pill("BIN READY", 0x3b2a26, 0xffad99))
														}),
												)
										})),
								),
						)
						// Right inspector for selected step
						.child(
							div()
								.flex_1()
								.p_3()
								.rounded_sm()
								.bg(rgb(0x161820))
								.border_1()
								.border_color(rgb(0x282b38))
								.flex()
								.flex_col()
								.gap_2()
								.when_some(selected_step, |el, st| {
									el.child(
										div()
											.flex()
											.items_center()
											.justify_between()
											.child(
												div()
													.text_xs()
													.font_weight(FontWeight::BOLD)
													.text_color(rgb(0xe8eaf0))
													.child(format!("EDITING STEP: {}", st.id)),
											)
											.child(
												div()
													.flex()
													.gap_1()
													.when(sel_idx > 0, |b| {
														b.child(small_btn("st-up", "↑", cx.listener(move |this, _, _, cx| {
															if let Some(d) = &mut this.config_draft {
																if sel_idx > 0 && sel_idx < d.steps.len() {
																	d.steps.swap(sel_idx, sel_idx - 1);
																	d.selected_step_idx = sel_idx - 1;
																}
															}
															cx.notify();
														})))
													})
													.when(sel_idx + 1 < step_count, |b| {
														b.child(small_btn("st-dn", "↓", cx.listener(move |this, _, _, cx| {
															if let Some(d) = &mut this.config_draft {
																if sel_idx + 1 < d.steps.len() {
																	d.steps.swap(sel_idx, sel_idx + 1);
																	d.selected_step_idx = sel_idx + 1;
																}
															}
															cx.notify();
														})))
													})
													.when(step_count > 1, |b| {
														b.child(small_btn("st-del", "✕ Delete", cx.listener(move |this, _, _, cx| {
															if let Some(d) = &mut this.config_draft {
																if sel_idx < d.steps.len() {
																	d.steps.remove(sel_idx);
																	d.selected_step_idx = sel_idx.min(d.steps.len().saturating_sub(1));
																}
															}
															cx.notify();
														})))
													}),
											),
									)
									.child(
										div()
											.flex()
											.flex_wrap()
											.gap_1()
											.children(StepOsScope::all().iter().copied().enumerate().map(|(i, scope)| {
												let on = st.os_scope == scope;
												div()
													.id(ElementId::Name(SharedString::from(format!("ed-st-os-{i}"))))
													.px_2()
													.py_1()
													.rounded_sm()
													.bg(if on { rgb(0xe05a47) } else { rgb(0x232632) })
													.cursor_pointer()
													.text_xs()
													.on_click(cx.listener(move |this, _, _, cx| {
														if let Some(d) = &mut this.config_draft {
															if let Some(s) = d.steps.get_mut(sel_idx) {
																s.os_scope = scope;
															}
														}
														cx.notify();
													}))
													.child(scope.label())
											}))
											.children(["pre", "install", "post"].into_iter().map(|ph| {
												let on = st.phase == ph;
												div()
													.id(ElementId::Name(SharedString::from(format!("ed-st-ph-{ph}"))))
													.px_2()
													.py_1()
													.rounded_sm()
													.bg(if on { rgb(0x3a64d8) } else { rgb(0x232632) })
													.cursor_pointer()
													.text_xs()
													.on_click(cx.listener(move |this, _, _, cx| {
														if let Some(d) = &mut this.config_draft {
															if let Some(s) = d.steps.get_mut(sel_idx) {
																s.phase = ph.to_string();
															}
														}
														cx.notify();
													}))
													.child(ph)
											})),
									)
									.child(self.editable_row("Step ID", &st.id, ActiveField::StepId, cx))
									.child(self.editable_row("Label", &st.label, ActiveField::StepLabel, cx))
									.child(self.editable_row("Source Dir", &st.source, ActiveField::StepSource, cx))
									.child(self.editable_row("Target", &st.target, ActiveField::StepTarget, cx))
									.child(self.editable_row("Script Entry", &st.entry, ActiveField::StepEntry, cx))
									.child(self.editable_row("UI State", &st.ui_state, ActiveField::StepUiState, cx))
									.child(
										div()
											.flex()
											.gap_2()
											.child(div().flex_1().child(self.editable_row(
												"Before Step",
												&st.before,
												ActiveField::StepBefore,
												cx,
											)))
											.child(div().flex_1().child(self.editable_row(
												"After Step",
												&st.after,
												ActiveField::StepAfter,
												cx,
											))),
									)
									.child(
										div()
											.flex()
											.gap_2()
											.child(div().flex_1().child(self.editable_row(
												"Check Cmd",
												&st.check_cmd,
												ActiveField::StepCheckCmd,
												cx,
											)))
											.child(div().flex_1().child(self.editable_row(
												"Min Version",
												&st.min_version,
												ActiveField::StepMinVersion,
												cx,
											))),
									)
									.child(self.editable_row("on_missing URL", &st.on_missing_url, ActiveField::StepDownloadUrl, cx))
									.child(self.editable_row("on_missing SHA256", &st.on_missing_sha256, ActiveField::StepDownloadSha256, cx))
									.when(!st.generated_bin.is_empty(), |el| {
										el.child(
											div()
												.px_2()
												.py_1()
												.rounded_sm()
												.bg(rgb(0x233329))
												.text_xs()
												.text_color(rgb(0x9be29b))
												.child(format!("Helper Bin: {}", st.generated_bin)),
										)
									})
									.child(
										div()
											.pt_2()
											.flex()
											.gap_2()
											.child(
												div()
													.id("st-build-helper-bin")
													.px_3()
													.py_1()
													.rounded_sm()
													.bg(rgb(0x2a3548))
													.hover(|s| s.bg(rgb(0x36445e)))
													.cursor_pointer()
													.text_xs()
													.text_color(rgb(0x8ec5ff))
													.on_click(cx.listener(|this, _, _, cx| {
														this.action_compile_selected_step_helper();
														cx.notify();
													}))
													.child("Build Helper Bin (.exe / bin)"),
											)
											.child(
												div()
													.id("st-save-app-px")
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
													.child("Save Steps to app.px"),
											),
									)
								}),
						),
				),
			)
			.child(
				div()
					.text_xs()
					.text_color(rgb(0x7c8296))
					.child(format!(
						"Workspace config saved per-project at {} (.px + .packx/studio.json)",
						analysis.root_dir.join("app.px").display()
					)),
			)
	}

	/// Renders the "Scripts & Languages" tab:
	/// Auto-detected scripts (spots `.ps1`-only gaps), configurable per-OS script extensions
	/// (`.sh` for Linux/macOS, `.ps1` for Windows, `.s.px` for portable WASM), inline multiline
	/// script editor with QoL keyboard support, counterpart generation, and helper bin building.
	pub fn render_tab_scripts_languages(
		&self,
		analysis: &ProjectAnalysis,
		draft: &ProjectConfigDraft,
		cx: &mut Context<Self>,
	) -> impl IntoElement {
		let editor_focused = self.active_field == Some(ActiveField::ScriptEditorContent);
		let selected_rel = draft.selected_script_rel.clone().unwrap_or_else(|| "new-script.s.px".to_string());
		let editor_lines: Vec<String> = if draft.script_editor_content.is_empty() {
			vec![String::new()]
		} else {
			draft.script_editor_content.split('\n').map(ToString::to_string).collect()
		};
		let line_count = editor_lines.len();
		let script_audit = px_script::compile_spx_str(&selected_rel, &draft.script_editor_content);

		div()
			.flex()
			.flex_col()
			.gap_4()
			// Card 1: Per-OS Script Extension & Language Mapping Policy + OS Gap Diagnostics
			.child(
				section_card("Cross-OS Script Language Support & Extension Policy").child(
					div()
						.flex()
						.flex_col()
						.gap_2()
						.child(
							div()
								.text_xs()
								.text_color(rgb(0x9ca3b8))
								.child("When a project only includes e.g. '.ps1' for Windows, configure the target script extensions per OS below so PackageX generates and maps Linux ('.sh'), macOS ('.sh'/'.zsh'), or portable '.s.px' (WASM) scripts cleanly."),
						)
						.child(
							div()
								.flex()
								.gap_3()
								.child(div().flex_1().child(self.editable_row(
									"Windows Ext",
									&draft.script_policy.windows_ext,
									ActiveField::ScriptWinExt,
									cx,
								)))
								.child(div().flex_1().child(self.editable_row(
									"Linux Ext",
									&draft.script_policy.linux_ext,
									ActiveField::ScriptLinuxExt,
									cx,
								)))
								.child(div().flex_1().child(self.editable_row(
									"macOS Ext",
									&draft.script_policy.macos_ext,
									ActiveField::ScriptMacExt,
									cx,
								)))
								.child(div().flex_1().child(self.editable_row(
									"Universal Ext",
									&draft.script_policy.custom_ext,
									ActiveField::ScriptCustomExt,
									cx,
								))),
						)
						.when(!analysis.script_gaps.is_empty(), |el| {
							el.child(
								div()
									.p_2()
									.rounded_sm()
									.bg(rgb(0x362b1a))
									.border_1()
									.border_color(rgb(0xd49b24))
									.flex()
									.flex_col()
									.gap_1()
									.children(analysis.script_gaps.iter().map(|g| {
										div().text_xs().text_color(rgb(0xf7d88b)).child(format!("! {g}"))
									})),
							)
						}),
				),
			)
			// Card 2: Detected Scripts List + Interactive Script Editor + Generators
			.child(
				section_card("Detected Project Scripts, Counterpart Generator & WASM/EXE Builder").child(
					div()
						.flex()
						.gap_4()
						// Left script picker
						.child(
							div()
								.w(px(300.0))
								.flex()
								.flex_col()
								.gap_2()
								.child(
									div()
										.flex()
										.flex_wrap()
										.gap_1()
										.child(small_btn("sc-new-spx", "+ setup.s.px", cx.listener(|this, _, _, cx| {
											this.create_new_script_file("setup.s.px", "def main():\n\tpackx.log.info(\"Setup\")\n\tpackx.fs.ensure_dir(\"$instdir$\")\n\tpackx.ui.set_progress(100, \"Ready\")\n");
											cx.notify();
										})))
										.child(small_btn("sc-new-sh", "+ install.sh", cx.listener(|this, _, _, cx| {
											this.create_new_script_file("install.sh", "#!/usr/bin/env sh\nset -eu\necho \"Installing on Linux/macOS\"\n");
											cx.notify();
										})))
										.child(small_btn("sc-new-ps1", "+ install.ps1", cx.listener(|this, _, _, cx| {
											this.create_new_script_file("install.ps1", "Write-Host \"Installing on Windows\"\n");
											cx.notify();
										}))),
								)
								.child(if analysis.scripts.is_empty() {
									div()
										.p_3()
										.rounded_sm()
										.bg(rgb(0x181a22))
										.text_xs()
										.text_color(rgb(0x8c92a4))
										.child("No scripts detected in folder yet. Create one above or download a script in Steps & Pipeline.")
								} else {
									div().flex().flex_col().gap_1().children(analysis.scripts.iter().enumerate().map(|(idx, sc)| {
										let is_sel = draft.selected_script_rel.as_deref() == Some(sc.relative_path.as_str());
										let rel = sc.relative_path.clone();
										let abs = sc.abs_path.clone();
										div()
											.id(ElementId::Name(SharedString::from(format!("sc-item-{idx}"))))
											.p_2()
											.rounded_sm()
											.bg(if is_sel { rgb(0x2a2d3d) } else { rgb(0x181a22) })
											.border_1()
											.border_color(if is_sel { rgb(0xe05a47) } else { rgb(0x282b38) })
											.cursor_pointer()
											.flex()
											.flex_col()
											.gap_1()
											.on_click(cx.listener(move |this, _, _, cx| {
												if let Some(d) = &mut this.config_draft {
													d.selected_script_rel = Some(rel.clone());
													d.script_editor_content = std::fs::read_to_string(&abs).unwrap_or_default();
												}
												cx.notify();
											}))
											.child(
												div()
													.flex()
													.items_center()
													.justify_between()
													.child(div().text_xs().font_weight(FontWeight::SEMIBOLD).child(sc.relative_path.clone()))
													.child(badge_pill(&sc.extension, 0x26354d, 0x8ec5ff)),
											)
											.child(
												div()
													.text_xs()
													.text_color(rgb(0x8c92a4))
													.child(format!("{} · target: {} · {} lines", sc.language, sc.target_os_hint, sc.line_count)),
											)
									}))
								}),
						)
						// Right multiline editor + action buttons
						.child(
							div()
								.flex_1()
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
												.text_xs()
												.font_weight(FontWeight::SEMIBOLD)
												.text_color(rgb(0xf0f2f8))
												.child(format!("Editing: {selected_rel} ({line_count} lines) — Ctrl+A/C/X/V, Tab, Enter supported")),
										)
										.child(
											div()
												.text_xs()
												.text_color(match &script_audit {
													Ok(_) => rgb(0x9be29b),
													Err(_) => rgb(0x9ca3b8),
												})
												.child(match &script_audit {
													Ok(c) => format!(".s.px WASM OK ({} B · [{}])", c.wasm_bytes.len(), c.capabilities.join(", ")),
													Err(_) => "OS Script / Text Buffer".to_string(),
												}),
										),
								)
								.child(
									div()
										.id("sc-multiline-editor")
										.h(px(210.0))
										.overflow_y_scroll()
										.p_3()
										.rounded_sm()
										.bg(rgb(0x101117))
										.border_1()
										.border_color(if editor_focused { rgb(0xe05a47) } else { rgb(0x2b2e3c) })
										.cursor_text()
										.text_xs()
										.on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
											let clicks = match ev {
												ClickEvent::Mouse(m) => m.down.click_count,
												_ => 1,
											};
											this.focus_field(ActiveField::ScriptEditorContent, window, cx, clicks >= 2);
										}))
										.child(if editor_focused {
											div()
												.flex()
												.flex_col()
												.gap_1()
												.child(render_single_line_text(
													&draft.script_editor_content.replace('\n', " ↵ "),
													"Enter script code...",
													&self.text_edit,
													true,
													0xe8ebf4,
													0x6e7487,
												))
										} else {
											div()
												.flex()
												.flex_col()
												.gap_1()
												.children(editor_lines.into_iter().map(|line| {
													div().text_color(rgb(0xdce0eb)).child(if line.is_empty() { " ".to_string() } else { line })
												}))
										}),
								)
								// Actions bar
								.child(
									div()
										.flex()
										.flex_wrap()
										.gap_2()
										.child(small_btn("sc-save-btn", "Save Script", cx.listener(|this, _, _, cx| {
											this.action_save_current_script();
											cx.notify();
										})))
										.child(small_btn("sc-gen-sh", &format!("Generate .{} (Linux/macOS)", draft.script_policy.linux_ext), cx.listener(|this, _, _, cx| {
											let ext = this.config_draft.as_ref().map(|d| d.script_policy.linux_ext.clone()).unwrap_or_else(|| "sh".to_string());
											this.action_generate_counterpart(&ext);
											cx.notify();
										})))
										.child(small_btn("sc-gen-ps1", &format!("Generate .{} (Windows)", draft.script_policy.windows_ext), cx.listener(|this, _, _, cx| {
											let ext = this.config_draft.as_ref().map(|d| d.script_policy.windows_ext.clone()).unwrap_or_else(|| "ps1".to_string());
											this.action_generate_counterpart(&ext);
											cx.notify();
										})))
										.child(small_btn("sc-gen-spx", "Convert to .s.px (WASM)", cx.listener(|this, _, _, cx| {
											this.action_generate_counterpart("s.px");
											cx.notify();
										})))
										.child(
											div()
												.id("sc-build-bin")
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
													this.action_build_bin_for_current_script();
													cx.notify();
												}))
												.child("Compile Script -> Helper Bin (.exe / bin)"),
										),
								),
						),
				),
			)
			// Card 3: Built Helper Binaries Inventory
			.child(
				section_card("Auto-Built Helper Script Binaries (.packx/bin/)").child(if draft.generated_bins.is_empty() {
					div()
						.text_xs()
						.text_color(rgb(0x888ea2))
						.child("No helper script executables built yet. Use 'Download Script & Auto-Build Helper Bin' or 'Compile Script -> Helper Bin'.")
				} else {
					div().flex().flex_col().gap_1().children(draft.generated_bins.iter().map(|b| {
						div()
							.px_3()
							.py_2()
							.rounded_sm()
							.bg(rgb(0x181a22))
							.flex()
							.items_center()
							.justify_between()
							.child(div().text_xs().font_weight(FontWeight::SEMIBOLD).child(format!("{} -> {}", b.step_id, b.binary_path)))
							.child(div().text_xs().text_color(rgb(0x9be29b)).child(format!("{} · sha256:{}...", format_bytes(b.size_bytes), &b.sha256[..12.min(b.sha256.len())])))
					}))
				}),
			)
	}

	pub(crate) fn action_download_and_build_step(&mut self) {
		let (Some(analysis), Some(draft)) = (self.current_analysis.clone(), self.config_draft.clone()) else {
			return;
		};
		let stub = crate::resolve_stub_binary();
		let stub_opt = if stub.is_file() { Some(stub.as_path()) } else { None };
		match download_and_build_script_step(
			&analysis.root_dir,
			&draft.project_name,
			&draft.download_step_id,
			&draft.download_step_url,
			if draft.download_step_sha256.trim().is_empty() {
				None
			} else {
				Some(draft.download_step_sha256.as_str())
			},
			draft.download_step_os,
			&draft.download_step_phase,
			stub_opt,
		) {
			Ok((step, bin)) => {
				if let Some(d) = &mut self.config_draft {
					d.steps.push(step.clone());
					d.selected_step_idx = d.steps.len() - 1;
					d.generated_bins.retain(|b| b.step_id != bin.step_id);
					d.generated_bins.push(bin.clone());
					let _ = d.save_workspace_meta(&analysis.root_dir);
				}
				self.banner_message = Some(format!("Built helper binary: {}", bin.binary_path));
				self.build_logs.push(format!(
					"Downloaded script & generated helper binary '{}' ({})",
					bin.binary_path,
					format_bytes(bin.size_bytes)
				));
				if let Ok(updated) = px_analyzer::analyze_project(&analysis.root_dir) {
					self.current_analysis = Some(updated);
				}
			}
			Err(e) => {
				self.banner_message = Some(format!("Script step build error: {e}"));
				self.build_logs.push(format!("Script step build error: {e}"));
			}
		}
	}

	pub(crate) fn action_compile_selected_step_helper(&mut self) {
		let (Some(analysis), Some(draft)) = (self.current_analysis.clone(), self.config_draft.clone()) else {
			return;
		};
		let Some(st) = draft.steps.get(draft.selected_step_idx).cloned() else {
			return;
		};
		let entry_clean = st.entry.trim().trim_start_matches("./");
		let script_src = if !entry_clean.is_empty() && analysis.root_dir.join(entry_clean).is_file() {
			std::fs::read_to_string(analysis.root_dir.join(entry_clean)).unwrap_or_default()
		} else {
			format!("def main():\n\tpackx.log.info(\"Step {} executed\")\n", st.id)
		};
		let stub = crate::resolve_stub_binary();
		let stub_opt = if stub.is_file() { Some(stub.as_path()) } else { None };
		match build_script_helper_binary(
			&analysis.root_dir,
			&draft.project_name,
			&st.id,
			&script_src,
			if entry_clean.is_empty() { "inline" } else { entry_clean },
			stub_opt,
		) {
			Ok(bin) => {
				if let Some(d) = &mut self.config_draft {
					if let Some(step) = d.steps.get_mut(d.selected_step_idx) {
						step.generated_bin = bin.binary_path.clone();
					}
					d.generated_bins.retain(|b| b.step_id != bin.step_id);
					d.generated_bins.push(bin.clone());
					let _ = d.save_workspace_meta(&analysis.root_dir);
				}
				self.banner_message = Some(format!("Compiled helper binary: {}", bin.binary_path));
				self.build_logs.push(format!("Built helper binary '{}'", bin.binary_path));
			}
			Err(e) => {
				self.banner_message = Some(format!("Helper build failed: {e}"));
			}
		}
	}

	fn create_new_script_file(&mut self, rel_name: &str, template: &str) {
		let Some(root) = self.current_analysis.as_ref().map(|a| a.root_dir.clone()) else {
			return;
		};
		let abs = root.join(rel_name);
		if let Err(e) = std::fs::write(&abs, template) {
			self.banner_message = Some(format!("Create script error: {e}"));
			return;
		}
		if let Some(d) = &mut self.config_draft {
			d.selected_script_rel = Some(rel_name.to_string());
			d.script_editor_content = template.to_string();
		}
		if let Ok(updated) = px_analyzer::analyze_project(&root) {
			self.current_analysis = Some(updated);
		}
		self.banner_message = Some(format!("Created script: {rel_name}"));
	}

	fn action_save_current_script(&mut self) {
		let (Some(root), Some(d)) = (
			self.current_analysis.as_ref().map(|a| a.root_dir.clone()),
			self.config_draft.as_ref(),
		) else {
			return;
		};
		let rel = d
			.selected_script_rel
			.clone()
			.unwrap_or_else(|| "setup.s.px".to_string());
		let abs = root.join(&rel);
		if let Some(p) = abs.parent() {
			let _ = std::fs::create_dir_all(p);
		}
		match std::fs::write(&abs, &d.script_editor_content) {
			Ok(()) => {
				self.banner_message = Some(format!("Saved script: {rel}"));
				if let Ok(updated) = px_analyzer::analyze_project(&root) {
					self.current_analysis = Some(updated);
				}
			}
			Err(e) => {
				self.banner_message = Some(format!("Save script error: {e}"));
			}
		}
	}

	fn action_generate_counterpart(&mut self, target_ext: &str) {
		let (Some(analysis), Some(d)) = (self.current_analysis.clone(), self.config_draft.clone()) else {
			return;
		};
		let Some(src_rel) = d.selected_script_rel else {
			self.banner_message = Some("Select a source script first.".to_string());
			return;
		};
		match generate_script_counterpart(&analysis.root_dir, &d.project_name, &src_rel, target_ext) {
			Ok((dst_rel, content)) => {
				if let Some(draft) = &mut self.config_draft {
					draft.selected_script_rel = Some(dst_rel.clone());
					draft.script_editor_content = content;
				}
				if let Ok(updated) = px_analyzer::analyze_project(&analysis.root_dir) {
					self.current_analysis = Some(updated);
				}
				self.banner_message = Some(format!("Generated {dst_rel}"));
				self.build_logs.push(format!("Generated OS script counterpart: {dst_rel}"));
			}
			Err(e) => {
				self.banner_message = Some(format!("Generate failed: {e}"));
			}
		}
	}

	fn action_build_bin_for_current_script(&mut self) {
		self.action_save_current_script();
		let (Some(analysis), Some(d)) = (self.current_analysis.clone(), self.config_draft.clone()) else {
			return;
		};
		let rel = d
			.selected_script_rel
			.clone()
			.unwrap_or_else(|| "setup.s.px".to_string());
		let id = sanitize_id(
			rel.rsplit('/')
				.next()
				.unwrap_or("script-bin")
				.split('.')
				.next()
				.unwrap_or("script-bin"),
		);
		let stub = crate::resolve_stub_binary();
		let stub_opt = if stub.is_file() { Some(stub.as_path()) } else { None };
		match build_script_helper_binary(
			&analysis.root_dir,
			&d.project_name,
			&id,
			&d.script_editor_content,
			&rel,
			stub_opt,
		) {
			Ok(bin) => {
				if let Some(draft) = &mut self.config_draft {
					draft.generated_bins.retain(|b| b.step_id != bin.step_id);
					draft.generated_bins.push(bin.clone());
					let _ = draft.save_workspace_meta(&analysis.root_dir);
				}
				self.banner_message = Some(format!("Built helper binary: {}", bin.binary_path));
				self.build_logs.push(format!(
					"Compiled script '{rel}' -> '{}' ({})",
					bin.binary_path,
					format_bytes(bin.size_bytes)
				));
			}
			Err(e) => {
				self.banner_message = Some(format!("Compile error: {e}"));
			}
		}
	}
}

fn add_step_btn(
	id: &str,
	label: &str,
	os_scope: StepOsScope,
	step_type: &str,
	cx: &mut Context<PackageXStudio>,
) -> impl IntoElement {
	let ty = step_type.to_string();
	let lbl = label.to_string();
	div()
		.id(ElementId::Name(SharedString::from(id.to_string())))
		.px_2()
		.py_1()
		.rounded_sm()
		.bg(rgb(0x252834))
		.hover(|s| s.bg(rgb(0x34384a)))
		.cursor_pointer()
		.text_xs()
		.text_color(rgb(0xdce0eb))
		.on_click(cx.listener(move |this, _, _, cx| {
			if let Some(d) = &mut this.config_draft {
				let n = d.steps.len() + 1;
				let new_step = EditableStep {
					os_scope,
					id: format!("{ty}-{n}"),
					phase: if ty == "dependency" {
						"pre".to_string()
					} else if ty == "extract" {
						"install".to_string()
					} else {
						"post".to_string()
					},
					label: format!("Custom {ty} step #{n}"),
					step_type: ty.clone(),
					source: if ty == "extract" { "./dist/**".to_string() } else { String::new() },
					target: "$instdir$".to_string(),
					entry: match ty.as_str() {
						"script" => "./setup.s.px".to_string(),
						"powershell" => "./install.ps1".to_string(),
						"shell" => "./install.sh".to_string(),
						_ => String::new(),
					},
					compile_mode: if ty == "script" { "wasm".to_string() } else { String::new() },
					check_cmd: if ty == "dependency" { "node --version".to_string() } else { String::new() },
					min_version: if ty == "dependency" { "18.0.0".to_string() } else { String::new() },
					on_missing_url: String::new(),
					on_missing_sha256: String::new(),
					on_missing_allow_http: false,
					weight: 10,
					ui_state: if ty == "extract" { "extracting_files".to_string() } else { String::new() },
					before: String::new(),
					after: String::new(),
					generated_bin: String::new(),
				};
				d.steps.push(new_step);
				d.selected_step_idx = d.steps.len() - 1;
			}
			cx.notify();
		}))
		.child(lbl)
}

fn small_btn<F>(id: &str, label: &str, on_click: F) -> impl IntoElement
where
	F: Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
{
	div()
		.id(ElementId::Name(SharedString::from(id.to_string())))
		.px_2()
		.py_1()
		.rounded_sm()
		.bg(rgb(0x252834))
		.hover(|s| s.bg(rgb(0x34384a)))
		.cursor_pointer()
		.text_xs()
		.text_color(rgb(0xdce0eb))
		.on_click(on_click)
		.child(label.to_string())
}

fn badge_pill(text: &str, bg_hex: u32, fg_hex: u32) -> impl IntoElement {
	div()
		.px_2()
		.py_1()
		.rounded_sm()
		.bg(rgb(bg_hex))
		.text_xs()
		.text_color(rgb(fg_hex))
		.child(text.to_string())
}
