//! Visual Installer UI Editor tab powered by `.pxs` schemas and WinLook `wl_animate`.
//! Lets authors edit screens, add/reorder/remove native widgets, bind runtime state,
//! customize themes/backends/easing curves, and preview the live animated wizard.

use crate::editor::section_card;
use crate::state::ActiveField;
use crate::PackageXStudio;
use gpui::{
	div, prelude::*, px, rgb, Context, ElementId, FontWeight, SharedString, Window,
};

impl PackageXStudio {
	/// Renders the full Visual Installer UI Editor (`UI Editor (WinLook)`).
	pub fn render_tab_ui_designer(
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

		let ui_mode = ui.mode.clone();
		let theme = ui.theme.clone();
		let backend = ui.backend.clone();
		let headless = ui.headless_fallback.clone();
		let easing_name = ui.easing_name.clone();
		let window_title = ui.window_title.clone();
		let window_w = ui.window_width.clone();
		let window_h = ui.window_height.clone();
		let new_screen_name = ui.new_screen_name.clone();
		let accent_rgb = ui.accent_rgb;
		let active_screen = ui.active_screen.clone();
		let screen_names: Vec<String> = ui.screens.keys().cloned().collect();
		let active_widgets = ui
			.screens
			.get(&active_screen)
			.map(|s| s.children.clone())
			.unwrap_or_default();
		let selected_widget_idx = ui.selected_widget_idx;
		let widget_text = ui.widget_text_buf.clone();
		let widget_label = ui.widget_label_buf.clone();
		let widget_bind = ui.widget_bind_buf.clone();

		let is_dark = theme != "winlook.light";

		if still_animating {
			cx.on_next_frame(window, |_, _, cx| {
				cx.notify();
			});
		}

		let card_bg = if is_dark { rgb(0x181a22) } else { rgb(0xf4f5f8) };
		let card_fg = if is_dark { rgb(0xf0f2f8) } else { rgb(0x1b1d24) };
		let sub_fg = if is_dark { rgb(0x9ca3b8) } else { rgb(0x586074) };
		let slide_offset = (1.0 - transition_t) * 20.0;

		div()
			.flex()
			.gap_4()
			// Left column: Window settings + Component Palette + Screen & Widget Editor
			.child(
				div()
					.w(px(410.0))
					.flex()
					.flex_col()
					.gap_3()
					.child(
						section_card("UI Mode, Theme & WinLook Backend").child(
							div()
								.flex()
								.flex_col()
								.gap_2()
								.child(self.editable_row("Window Title", &window_title, ActiveField::UiWindowTitle, cx))
								.child(
									div()
										.flex()
										.gap_2()
										.child(div().flex_1().child(self.editable_row(
											"Width",
											&window_w,
											ActiveField::UiWindowWidth,
											cx,
										)))
										.child(div().flex_1().child(self.editable_row(
											"Height",
											&window_h,
											ActiveField::UiWindowHeight,
											cx,
										))),
								)
								.child(
									div()
										.flex()
										.flex_wrap()
										.gap_1()
										.children(["schema", "html"].into_iter().map(|m| {
											let on = ui_mode == m;
											div()
												.id(ElementId::Name(SharedString::from(format!("uimode-{m}"))))
												.px_2()
												.py_1()
												.rounded_sm()
												.bg(if on { rgb(0xe05a47) } else { rgb(0x232632) })
												.cursor_pointer()
												.text_xs()
												.on_click(cx.listener(move |this, _, _, cx| {
													if let Some(u) = &mut this.ui_designer {
														u.mode = m.to_string();
													}
													cx.notify();
												}))
												.child(format!("mode={m}"))
										}))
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
										.children(["win10", "win11", "auto"].into_iter().map(|bk| {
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
										}))
										.children(["tui", "cli"].into_iter().map(|hf| {
											let on = headless == hf;
											div()
												.id(ElementId::Name(SharedString::from(format!("hf-{hf}"))))
												.px_2()
												.py_1()
												.rounded_sm()
												.bg(if on { rgb(0x2d4b3e) } else { rgb(0x232632) })
												.cursor_pointer()
												.text_xs()
												.on_click(cx.listener(move |this, _, _, cx| {
													if let Some(u) = &mut this.ui_designer {
														u.headless_fallback = hf.to_string();
													}
													cx.notify();
												}))
												.child(format!("fallback:{hf}"))
										})),
								)
								.child(
									div()
										.flex()
										.flex_wrap()
										.items_center()
										.gap_1()
										.child(div().text_xs().text_color(rgb(0x9ca3b8)).child("wl_animate:"))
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
								)
								.child(
									div()
										.flex()
										.items_center()
										.gap_2()
										.child(div().text_xs().text_color(rgb(0x9ca3b8)).child("Accent:"))
										.children([0xe05a47u32, 0x3b82f6, 0x10b981, 0xa855f7, 0xf59e0b].into_iter().enumerate().map(|(i, c)| {
											div()
												.id(ElementId::Name(SharedString::from(format!("acc-{i}"))))
												.size(px(18.0))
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
								),
						),
					)
					.child(
						section_card("Screens & Visual Widget Tree").child(
							div()
								.flex()
								.flex_col()
								.gap_2()
								// Screen selector pills
								.child(
									div()
										.flex()
										.flex_wrap()
										.gap_1()
										.children(screen_names.into_iter().enumerate().map(|(i, sname)| {
											let on = active_screen == sname;
											let target = sname.clone();
											div()
												.id(ElementId::Name(SharedString::from(format!("scr-{i}"))))
												.px_2()
												.py_1()
												.rounded_sm()
												.bg(if on { rgb(0xe05a47) } else { rgb(0x232632) })
												.cursor_pointer()
												.text_xs()
												.text_color(rgb(0xffffff))
												.on_click(cx.listener(move |this, _, _, cx| {
													if let Some(u) = &mut this.ui_designer {
														u.select_screen(&target);
													}
													cx.notify();
												}))
												.child(sname)
										})),
								)
								// Add custom screen row
								.child(
									div()
										.flex()
										.items_center()
										.gap_2()
										.child(div().flex_1().child(self.editable_row(
											"New Screen",
											&new_screen_name,
											ActiveField::UiNewScreenName,
											cx,
										)))
										.child(
											div()
												.id("ui-add-screen")
												.px_2()
												.py_1()
												.rounded_sm()
												.bg(rgb(0x283244))
												.hover(|s| s.bg(rgb(0x36445c)))
												.cursor_pointer()
												.text_xs()
												.on_click(cx.listener(|this, _, _, cx| {
													if let Some(u) = &mut this.ui_designer {
														let nm = u.new_screen_name.clone();
														u.add_screen(&nm);
													}
													cx.notify();
												}))
												.child("+ Screen"),
										),
								)
								// Add Widget Component Palette
								.child(
									div()
										.flex()
										.flex_wrap()
										.gap_1()
										.children(
											[
												"Heading",
												"Text",
												"DirectoryPicker",
												"PasswordInput",
												"ProgressBar",
												"Checkbox",
												"Button",
												"LogView",
											]
											.into_iter()
											.map(|comp| {
												div()
													.id(ElementId::Name(SharedString::from(format!("add-w-{comp}"))))
													.px_2()
													.py_1()
													.rounded_sm()
													.bg(rgb(0x232632))
													.hover(|s| s.bg(rgb(0x323748)))
													.cursor_pointer()
													.text_xs()
													.text_color(rgb(0x8ec5ff))
													.on_click(cx.listener(move |this, _, _, cx| {
														if let Some(u) = &mut this.ui_designer {
															u.add_widget(comp);
														}
														cx.notify();
													}))
													.child(format!("+ {comp}"))
											}),
										),
								)
								// Current Screen Widget Tree
								.child(
									div()
										.id("ui-widget-list")
										.max_h(px(145.0))
										.overflow_y_scroll()
										.flex()
										.flex_col()
										.gap_1()
										.children(active_widgets.iter().enumerate().map(|(idx, w)| {
											let is_sel = selected_widget_idx == Some(idx);
											let comp = w.component.clone().unwrap_or_else(|| "Container".to_string());
											let summary = w
												.props
												.get("text")
												.or_else(|| w.props.get("label"))
												.or_else(|| w.props.get("bind"))
												.and_then(|v| v.as_str())
												.unwrap_or("");
											div()
												.id(ElementId::Name(SharedString::from(format!("w-row-{idx}"))))
												.px_2()
												.py_1()
												.rounded_sm()
												.bg(if is_sel { rgb(0x2a2d3d) } else { rgb(0x181a22) })
												.border_1()
												.border_color(if is_sel { rgb(0xe05a47) } else { rgb(0x282b38) })
												.cursor_pointer()
												.flex()
												.items_center()
												.justify_between()
												.on_click(cx.listener(move |this, _, _, cx| {
													if let Some(u) = &mut this.ui_designer {
														u.select_widget(idx);
													}
													cx.notify();
												}))
												.child(
													div()
														.text_xs()
														.text_color(rgb(0xe8ebf4))
														.child(format!("{idx}. [{comp}] {summary}")),
												)
										})),
								)
								// Reorder / Delete widget controls + Property Inspector
								.when(selected_widget_idx.is_some(), |el| {
									el.child(
										div()
											.flex()
											.flex_col()
											.gap_2()
											.pt_1()
											.child(
												div()
													.flex()
													.gap_1()
													.child(
														div()
															.id("w-move-up")
															.px_2()
															.py_1()
															.rounded_sm()
															.bg(rgb(0x252834))
															.cursor_pointer()
															.text_xs()
															.on_click(cx.listener(|this, _, _, cx| {
																if let Some(u) = &mut this.ui_designer {
																	u.move_selected_widget(-1);
																}
																cx.notify();
															}))
															.child("↑ Up"),
													)
													.child(
														div()
															.id("w-move-down")
															.px_2()
															.py_1()
															.rounded_sm()
															.bg(rgb(0x252834))
															.cursor_pointer()
															.text_xs()
															.on_click(cx.listener(|this, _, _, cx| {
																if let Some(u) = &mut this.ui_designer {
																	u.move_selected_widget(1);
																}
																cx.notify();
															}))
															.child("↓ Down"),
													)
													.child(
														div()
															.id("w-del-btn")
															.px_2()
															.py_1()
															.rounded_sm()
															.bg(rgb(0x3a2024))
															.cursor_pointer()
															.text_xs()
															.text_color(rgb(0xf5a6a6))
															.on_click(cx.listener(|this, _, _, cx| {
																if let Some(u) = &mut this.ui_designer {
																	u.remove_selected_widget();
																}
																cx.notify();
															}))
															.child("✕ Remove Widget"),
													),
											)
											.child(self.editable_row("Prop: text", &widget_text, ActiveField::UiWidgetText, cx))
											.child(self.editable_row("Prop: label", &widget_label, ActiveField::UiWidgetLabel, cx))
											.child(self.editable_row("Prop: bind", &widget_bind, ActiveField::UiWidgetBind, cx)),
									)
								})
								.child(
									div()
										.pt_1()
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
			// Right live preview rendering the actual edited screen widgets + wl_animate progress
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
							.child(format!(
								"Live Screen '{}' · {}x{} · {} ({easing_name}) · {backend}",
								active_screen, window_w, window_h, ui_mode
							)),
					)
					.child(
						div()
							.mt(px(slide_offset))
							.w(px(470.0))
							.min_h(px(330.0))
							.rounded_lg()
							.bg(card_bg)
							.border_1()
							.border_color(rgb(accent_rgb))
							.shadow_lg()
							.flex()
							.flex_col()
							.justify_between()
							.overflow_hidden()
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
											.child(active_screen.clone()),
									),
							)
							.child(
								div()
									.flex_1()
									.p_5()
									.flex()
									.flex_col()
									.gap_3()
									.children(active_widgets.into_iter().enumerate().map(|(w_idx, w)| {
										let comp = w.component.as_deref().unwrap_or("Text");
										let txt = w.props.get("text").and_then(|v| v.as_str()).unwrap_or("").to_string();
										let lbl = w.props.get("label").and_then(|v| v.as_str()).unwrap_or("").to_string();
										let bnd = w.props.get("bind").and_then(|v| v.as_str()).unwrap_or("").to_string();
										let is_sel = selected_widget_idx == Some(w_idx);
										let ring_col = if is_sel { rgb(accent_rgb) } else { rgb(0x2c3040) };

										match comp {
											"Heading" => div()
												.p_1()
												.border_1()
												.border_color(ring_col)
												.text_lg()
												.font_weight(FontWeight::BOLD)
												.text_color(card_fg)
												.child(if txt.is_empty() { "Heading".to_string() } else { txt }),
											"DirectoryPicker" | "PasswordInput" => div()
												.p_2()
												.rounded_sm()
												.border_1()
												.border_color(ring_col)
												.bg(if is_dark { rgb(0x11131a) } else { rgb(0xe7e9f0) })
												.flex()
												.flex_col()
												.gap_1()
												.child(div().text_xs().text_color(sub_fg).child(if lbl.is_empty() { comp.to_string() } else { lbl }))
												.child(div().text_xs().text_color(card_fg).child(if comp == "PasswordInput" { "••••••••••••".to_string() } else { format!("bind: {bnd}") })),
											"ProgressBar" => div()
												.p_1()
												.border_1()
												.border_color(ring_col)
												.flex()
												.flex_col()
												.gap_1()
												.child(div().text_xs().text_color(sub_fg).child(format!("Progress ({bnd}): {:.0}%", progress_pct)))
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
																.w(px(3.9 * progress_pct))
																.rounded_full()
																.bg(rgb(accent_rgb)),
														),
												),
											"Checkbox" => div()
												.p_1()
												.border_1()
												.border_color(ring_col)
												.text_xs()
												.text_color(card_fg)
												.child(format!("[✓] {}", if lbl.is_empty() { &bnd } else { &lbl })),
											"Button" => div()
												.self_end()
												.px_4()
												.py_1()
												.rounded_sm()
												.bg(rgb(accent_rgb))
												.text_xs()
												.font_weight(FontWeight::SEMIBOLD)
												.text_color(rgb(0xffffff))
												.child(if lbl.is_empty() { "Continue".to_string() } else { lbl }),
											"LogView" => div()
												.p_2()
												.rounded_sm()
												.border_1()
												.border_color(ring_col)
												.bg(rgb(0x0f1015))
												.text_xs()
												.text_color(rgb(0x9be29b))
												.child(">> Staging files -> verifying SHA-256 -> committing..."),
											_ => div()
												.p_1()
												.border_1()
												.border_color(ring_col)
												.text_xs()
												.text_color(sub_fg)
												.child(if !txt.is_empty() { txt } else if !lbl.is_empty() { lbl } else { format!("[{comp}] {bnd}") }),
										}
									})),
							)
							.child(
								div()
									.h(px(36.0))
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
											.child(format!("wl_animate {:.0}%", progress_pct)),
									)
									.child(
										div()
											.text_xs()
											.text_color(sub_fg)
											.child("Click widgets on left to edit live props"),
									),
							),
					),
			)
	}
}
