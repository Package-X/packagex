//! `px-ui-compiler` — `.pxs` (PackageX Schema) parser, backend constraint
//! validator (`win10`/`win11`/AppKit/GTK/TUI), HTML asset bundler, and binary UI bundle emitter.

use px_spec::{AssemblyStep, PxManifest};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// Top-level `.pxs` (PackageX Schema) UI definition.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PxsSchema {
	#[serde(rename = "$schema", default)]
	pub schema_url: Option<String>,
	#[serde(default = "default_engine")]
	pub engine: String,
	#[serde(default = "default_target")]
	pub target: String,
	#[serde(default)]
	pub windows_backend: Option<String>,
	#[serde(default)]
	pub theme: Option<String>,
	#[serde(default)]
	pub headless_fallback: Option<String>,
	#[serde(default)]
	pub window: WindowSpec,
	#[serde(default)]
	pub state_bindings: BTreeMap<String, String>,
	#[serde(default)]
	pub screens: BTreeMap<String, ScreenNode>,
}

fn default_engine() -> String {
	"packagex-schema".to_string()
}

fn default_target() -> String {
	"cross-os.native".to_string()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WindowSpec {
	#[serde(default)]
	pub title: String,
	#[serde(default = "default_w")]
	pub width: u32,
	#[serde(default = "default_h")]
	pub height: u32,
	#[serde(default)]
	pub resizable: bool,
}

fn default_w() -> u32 {
	680
}
fn default_h() -> u32 {
	460
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ScreenNode {
	#[serde(default)]
	pub layout: String,
	#[serde(default)]
	pub padding: Option<u32>,
	#[serde(default)]
	pub gap: Option<u32>,
	#[serde(default)]
	pub children: Vec<WidgetNode>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WidgetNode {
	#[serde(default)]
	pub component: Option<String>,
	#[serde(default)]
	pub layout: Option<String>,
	#[serde(default)]
	pub align: Option<String>,
	#[serde(default)]
	pub gap: Option<u32>,
	#[serde(default)]
	pub props: BTreeMap<String, Value>,
	#[serde(default)]
	pub children: Vec<WidgetNode>,
}

/// Compiled UI payload embedded into the installer overlay.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum CompiledUiBundle {
	Schema(PxsSchema),
	HtmlArchive {
		entry_html: String,
		archive_zstd: Vec<u8>,
	},
}

/// Validation report for `.pxs` compilation.
#[derive(Debug, Clone, Default)]
pub struct UiCheckReport {
	pub errors: Vec<String>,
	pub warnings: Vec<String>,
}

/// Parses a `.pxs` JSON file from disk.
pub fn parse_pxs_file(path: &Path) -> Result<PxsSchema, String> {
	let raw = fs::read_to_string(path)
		.map_err(|e| format!("Failed reading .pxs '{}': {e}", path.display()))?;
	parse_pxs_str(&raw)
}

/// Parses a `.pxs` JSON string.
pub fn parse_pxs_str(src: &str) -> Result<PxsSchema, String> {
	serde_json::from_str::<PxsSchema>(src)
		.map_err(|e| format!("Failed parsing .pxs JSON schema: {e}"))
}

/// Validates a `.pxs` schema against manifest steps, `[security]`, and backend constraints.
pub fn validate_pxs_for_manifest(
	schema: &PxsSchema,
	manifest: &PxManifest,
	steps: &[AssemblyStep],
) -> UiCheckReport {
	let mut report = UiCheckReport::default();

	for (state, screen_name) in &schema.state_bindings {
		if !schema.screens.contains_key(screen_name) {
			report.errors.push(format!(
				".pxs stateBindings['{state}'] references missing screen '{screen_name}'"
			));
		}
	}

	for step in steps {
		if let Some(ref ui_state) = step.ui_state {
			if !schema.state_bindings.contains_key(ui_state) {
				report.errors.push(format!(
					"Step '{}' references ui_state '{}', which is missing in .pxs stateBindings",
					step.id, ui_state
				));
			}
		}
	}

	if manifest.security.encryption == "password" && !schema.state_bindings.contains_key("password_prompt") {
		report.errors.push(
			"[security].encryption = \"password\" requires a `password_prompt` entry in .pxs stateBindings"
				.to_string(),
		);
	}

	if manifest.ui.winlook_backend == "win10" {
		for (name, screen) in &schema.screens {
			if has_unsupported_blur(&screen.children) {
				report.warnings.push(format!(
					".pxs screen '{name}' uses blur/acrylic props which are ignored on winlook_backend = \"win10\""
				));
			}
		}
	}

	report
}

fn has_unsupported_blur(nodes: &[WidgetNode]) -> bool {
	for n in nodes {
		if n.props.contains_key("blur") || n.props.contains_key("backdropFilter") {
			return true;
		}
		if has_unsupported_blur(&n.children) {
			return true;
		}
	}
	false
}

/// Compiles `[ui]` configuration (`schema` or `html` mode) into a `CompiledUiBundle`.
pub fn compile_ui_bundle(project_root: &Path, manifest: &PxManifest) -> Result<Option<CompiledUiBundle>, String> {
	if manifest.ui.entry.trim().is_empty() {
		return Ok(None);
	}
	let entry_path = project_root.join(&manifest.ui.entry);
	if manifest.ui.mode == "html" {
		let parent = entry_path.parent().unwrap_or(project_root);
		let mut buf = Vec::new();
		{
			let mut enc = zstd::stream::Encoder::new(&mut buf, 12).map_err(|e| e.to_string())?;
			let mut tar = tar::Builder::new(&mut enc);
			tar.append_dir_all(".", parent).map_err(|e| e.to_string())?;
			tar.finish().map_err(|e| e.to_string())?;
			drop(tar);
			enc.finish().map_err(|e| e.to_string())?;
		}
		let entry_html = entry_path
			.file_name()
			.unwrap_or_default()
			.to_string_lossy()
			.to_string();
		return Ok(Some(CompiledUiBundle::HtmlArchive {
			entry_html,
			archive_zstd: buf,
		}));
	}

	let schema = parse_pxs_file(&entry_path)?;
	Ok(Some(CompiledUiBundle::Schema(schema)))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn parses_reference_wizard_pxs() {
		let raw = include_str!("../../../plan/examples/wizard.pxs");
		let schema = parse_pxs_str(raw).unwrap();
		assert!(schema.state_bindings.contains_key("password_prompt"));
		assert!(schema.screens.contains_key("WelcomePage"));
	}
}
