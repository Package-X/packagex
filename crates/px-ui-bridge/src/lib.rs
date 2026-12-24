//! `px-ui-bridge` — Cross-OS UI state machine, automatic `ratatui` TUI /
//! headless CLI fallback renderer, `PasswordPage` unlock prompt, and `packx preview`.

use crossterm::event::{self, Event, KeyCode};
use crossterm::terminal::{
	disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use crossterm::ExecutableCommand;
use px_ui_compiler::{CompiledUiBundle, PxsSchema, ScreenNode, WidgetNode};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Direction, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::{Block, Borders, Gauge, Paragraph};
use ratatui::Terminal;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{self, IsTerminal};
use std::time::Duration;

/// Canonical installer UI state machine (`plan/specs/ui-schema-and-winlook.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiState {
	PasswordPrompt,
	Welcome,
	CheckingEnv,
	InstallingDependency,
	ExtractingFiles,
	UpdatingPath,
	RollingBack,
	ErrorRolledBack,
	Finished,
}

impl UiState {
	pub fn as_str(&self) -> &'static str {
		match self {
			Self::PasswordPrompt => "password_prompt",
			Self::Welcome => "welcome",
			Self::CheckingEnv => "checking_env",
			Self::InstallingDependency => "installing_dependency",
			Self::ExtractingFiles => "extracting_files",
			Self::UpdatingPath => "updating_path",
			Self::RollingBack => "rolling_back",
			Self::ErrorRolledBack => "error_rolled_back",
			Self::Finished => "finished",
		}
	}
}

/// Template variables bound to `.pxs` placeholders (`{{package.name}}`, etc.).
#[derive(Debug, Clone, Default)]
pub struct UiContext {
	pub vars: BTreeMap<String, String>,
	pub progress_percent: u16,
	pub current_step_label: String,
	pub logs: Vec<String>,
}

impl UiContext {
	pub fn interpolate(&self, raw: &str) -> String {
		let mut out = raw.to_string();
		for (k, v) in &self.vars {
			let token = format!("{{{{{k}}}}}");
			out = out.replace(&token, v);
		}
		out
	}
}

/// Detects whether a graphical display server is present.
pub fn has_display_server() -> bool {
	if cfg!(target_os = "windows") || cfg!(target_os = "macos") {
		return true;
	}
	std::env::var("DISPLAY").is_ok_and(|v| !v.is_empty())
		|| std::env::var("WAYLAND_DISPLAY").is_ok_and(|v| !v.is_empty())
}

/// Renders a `.pxs` screen to plain text lines (used by headless CLI fallback and snapshots).
pub fn render_screen_text(schema: &PxsSchema, state: UiState, ctx: &UiContext) -> Vec<String> {
	let Some(screen_name) = schema.state_bindings.get(state.as_str()) else {
		return vec![format!("[{}]", state.as_str())];
	};
	let Some(screen) = schema.screens.get(screen_name) else {
		return vec![format!("[Missing screen: {screen_name}]")];
	};
	let mut lines = Vec::new();
	lines.push(format!("=== {} ({}) ===", ctx.interpolate(&schema.window.title), screen_name));
	collect_widget_lines(&screen.children, ctx, &mut lines);
	lines
}

fn collect_widget_lines(nodes: &[WidgetNode], ctx: &UiContext, out: &mut Vec<String>) {
	for node in nodes {
		if let Some(ref comp) = node.component {
			match comp.as_str() {
				"Heading" | "Text" => {
					if let Some(txt) = node.props.get("text").and_then(|v| v.as_str()) {
						out.push(ctx.interpolate(txt));
					} else if let Some(bind) = node.props.get("bind").and_then(|v| v.as_str()) {
						let val = ctx.vars.get(bind).cloned().unwrap_or_else(|| format!("<{bind}>"));
						out.push(val);
					}
				}
				"DirectoryPicker" | "PasswordInput" | "Checkbox" => {
					let label = node
						.props
						.get("label")
						.and_then(|v| v.as_str())
						.unwrap_or(comp.as_str());
					let bind = node.props.get("bind").and_then(|v| v.as_str()).unwrap_or("");
					let val = ctx.vars.get(bind).cloned().unwrap_or_default();
					out.push(format!("[{comp}] {label}: {val}"));
				}
				"ProgressBar" => {
					out.push(format!("[Progress] {}%", ctx.progress_percent));
				}
				"Button" => {
					if let Some(lbl) = node.props.get("label").and_then(|v| v.as_str()) {
						out.push(format!("[ {lbl} ]"));
					}
				}
				_ => {}
			}
		}
		collect_widget_lines(&node.children, ctx, out);
	}
}

/// Interactive `ratatui` TUI preview for `packx preview <file.pxs>`.
/// Falls back cleanly to formatted text output when not attached to an interactive TTY.
pub fn run_pxs_preview(schema: &PxsSchema, ctx: &UiContext, snapshot_only: bool) -> Result<(), String> {
	let states = [
		UiState::PasswordPrompt,
		UiState::Welcome,
		UiState::ExtractingFiles,
		UiState::Finished,
	];

	if snapshot_only || !io::stdout().is_terminal() {
		for st in states {
			for line in render_screen_text(schema, st, ctx) {
				println!("{line}");
			}
			println!();
		}
		return Ok(());
	}

	enable_raw_mode().map_err(|e| e.to_string())?;
	io::stdout().execute(EnterAlternateScreen).map_err(|e| e.to_string())?;
	let backend = CrosstermBackend::new(io::stdout());
	let mut terminal = Terminal::new(backend).map_err(|e| e.to_string())?;

	let mut idx = 0usize;
	loop {
		let cur_state = states[idx];
		let lines = render_screen_text(schema, cur_state, ctx);
		terminal
			.draw(|f| {
				let chunks = Layout::default()
					.direction(Direction::Vertical)
					.constraints([
						Constraint::Length(3),
						Constraint::Min(8),
						Constraint::Length(3),
						Constraint::Length(2),
					])
					.split(f.area());

				let title = Paragraph::new(ctx.interpolate(&schema.window.title))
					.style(Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD))
					.block(Block::default().borders(Borders::ALL).title("PackageX .pxs Preview"));
				f.render_widget(title, chunks[0]);

				let body = Paragraph::new(lines.join("\n"))
					.block(Block::default().borders(Borders::ALL).title(cur_state.as_str()));
				f.render_widget(body, chunks[1]);

				let gauge = Gauge::default()
					.block(Block::default().borders(Borders::ALL).title("Progress"))
					.gauge_style(Style::default().fg(Color::Green))
					.percent(ctx.progress_percent.min(100));
				f.render_widget(gauge, chunks[2]);

				let hint = Paragraph::new("Press [Tab] to cycle screens, [q] or [Esc] to exit");
				f.render_widget(hint, chunks[3]);
			})
			.map_err(|e| e.to_string())?;

		if event::poll(Duration::from_millis(200)).unwrap_or(false) {
			if let Ok(Event::Key(k)) = event::read() {
				match k.code {
					KeyCode::Char('q') | KeyCode::Esc => break,
					KeyCode::Tab | KeyCode::Right => idx = (idx + 1) % states.len(),
					KeyCode::Left => idx = (idx + states.len() - 1) % states.len(),
					_ => {}
				}
			}
		}
	}

	disable_raw_mode().map_err(|e| e.to_string())?;
	io::stdout().execute(LeaveAlternateScreen).map_err(|e| e.to_string())?;
	Ok(())
}

/// Prompts for password or recovery key on an interactive terminal when `--password-stdin`
/// is not supplied.
pub fn prompt_secret_tui_or_cli(
	bundle: Option<&CompiledUiBundle>,
	recovery_contact: &str,
) -> Result<(String, bool), String> {
	if let Some(CompiledUiBundle::Schema(schema)) = bundle {
		let ctx = UiContext::default();
		for line in render_screen_text(schema, UiState::PasswordPrompt, &ctx) {
			eprintln!("{line}");
		}
	}
	if !recovery_contact.is_empty() {
		eprintln!("Recovery info: {recovery_contact}");
	}
	eprint!("Use Recovery Key? [y/N]: ");
	let mut mode_ans = String::new();
	io::stdin().read_line(&mut mode_ans).map_err(|e| e.to_string())?;
	let use_recovery = mode_ans.trim().eq_ignore_ascii_case("y");

	eprint!(
		"{}: ",
		if use_recovery {
			"Enter Recovery Key"
		} else {
			"Enter Password"
		}
	);
	let mut secret = String::new();
	io::stdin().read_line(&mut secret).map_err(|e| e.to_string())?;
	Ok((secret.trim_end_matches(&['\r', '\n'][..]).to_string(), use_recovery))
}

/// Keeps `ScreenNode` referenced cleanly for downstream native backends.
pub fn _screen_count(schema: &PxsSchema) -> usize {
	let _keep: &BTreeMap<String, ScreenNode> = &schema.screens;
	schema.screens.len()
}
