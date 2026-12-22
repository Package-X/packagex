//! `px-script` — `<name>.s.px` Python-syntax -> deterministic WebAssembly compiler,
//! static capability auditor, and sandboxed `wasmi` Hook SDK executor.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use wasm_encoder::{
	CodeSection, ConstExpr, DataSection, EntityType, ExportKind, ExportSection, Function,
	FunctionSection, ImportSection, Instruction, MemorySection, MemoryType, Module, TypeSection,
	ValType,
};
use wasmi::{Caller, Engine, Linker, Module as WasmiModule, Store};

/// Compiled `.s.px` WASM module + statically extracted `packx.*` capabilities.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompiledScript {
	pub entry: String,
	pub capabilities: Vec<String>,
	pub wasm_bytes: Vec<u8>,
}

/// Host trait implemented by `px-runtime` (real install vs `packx test` sandbox)
/// to receive rollback-tracked Hook SDK mutations from `wasmi`.
pub trait HookSdkHost {
	fn os_name(&self) -> &'static str;
	fn os_arch(&self) -> &'static str;
	fn log_info(&mut self, msg: &str);
	fn log_warn(&mut self, msg: &str);
	fn ui_set_progress(&mut self, pct: i32, label: &str);
	fn fs_ensure_dir(&mut self, path: &str) -> Result<(), String>;
	fn fs_copy(&mut self, src: &str, dst: &str) -> Result<(), String>;
	fn env_add_path(&mut self, dir: &str) -> Result<(), String>;
	fn env_set(&mut self, key: &str, val: &str) -> Result<(), String>;
	fn service_register(&mut self, name: &str, exe: &str, args: &str) -> Result<(), String>;
}

/// String/f-string expression supported inside `.s.px`.
#[derive(Debug, Clone)]
enum Expr {
	Lit(String),
	Var(String),
	FString(Vec<FPart>),
	Call0(String),
}

#[derive(Debug, Clone)]
enum FPart {
	Lit(String),
	Var(String),
}

#[derive(Debug, Clone)]
enum Stmt {
	Assign { var: String, expr: Expr },
	Call { name: String, args: Vec<ArgVal> },
}

#[derive(Debug, Clone)]
enum ArgVal {
	Str(Expr),
	Int(i32),
}

/// Parses and compiles a `<name>.s.px` file on disk into deterministic WASM bytecode.
pub fn compile_spx_file(path: &Path) -> Result<CompiledScript, String> {
	let src = std::fs::read_to_string(path)
		.map_err(|e| format!("Failed reading script '{}': {e}", path.display()))?;
	compile_spx_str(&path.to_string_lossy(), &src)
}

/// Parses and compiles `<name>.s.px` Python-like syntax into deterministic WebAssembly
/// bytecode and extracts static `packx.*` host capabilities.
pub fn compile_spx_str(entry_name: &str, src: &str) -> Result<CompiledScript, String> {
	let (stmts, capabilities) = parse_spx(src)?;
	let wasm_bytes = emit_wasm(&stmts)?;
	Ok(CompiledScript {
		entry: entry_name.to_string(),
		capabilities: capabilities.into_iter().collect(),
		wasm_bytes,
	})
}

fn parse_spx(src: &str) -> Result<(Vec<Stmt>, BTreeSet<String>), String> {
	let mut stmts = Vec::new();
	let mut caps = BTreeSet::new();
	let mut in_main = false;

	for (line_no, raw_line) in src.lines().enumerate() {
		let line = raw_line.trim();
		if line.is_empty() || line.starts_with('#') {
			continue;
		}
		// Reject unsafe dynamic execution primitives per spec.
		for forbidden in ["eval(", "exec(", "__import__(", "subprocess.", "os.system("] {
			if line.contains(forbidden) {
				return Err(format!(
					"Line {}: Disallowed dynamic execution primitive '{}'",
					line_no + 1,
					forbidden
				));
			}
		}

		if line == "def main():" {
			in_main = true;
			continue;
		}
		if !in_main {
			return Err(format!(
				"Line {}: Expected `def main():` before statements",
				line_no + 1
			));
		}

		if let Some((lhs, rhs)) = split_assignment(line) {
			let expr = parse_expr(rhs.trim(), &mut caps, line_no + 1)?;
			stmts.push(Stmt::Assign {
				var: lhs.trim().to_string(),
				expr,
			});
		} else if let Some((func, arg_strs)) = parse_call(line) {
			if let Some(cap) = func.strip_prefix("packx.") {
				caps.insert(cap.to_string());
			} else {
				return Err(format!(
					"Line {}: Only `packx.*` Hook SDK calls are permitted (got `{func}`)",
					line_no + 1
				));
			}
			let mut args = Vec::new();
			for a in arg_strs {
				let t = a.trim();
				if let Ok(n) = t.parse::<i32>() {
					args.push(ArgVal::Int(n));
				} else {
					args.push(ArgVal::Str(parse_expr(t, &mut caps, line_no + 1)?));
				}
			}
			stmts.push(Stmt::Call { name: func, args });
		} else {
			return Err(format!("Line {}: Unsupported .s.px statement: `{line}`", line_no + 1));
		}
	}

	if !in_main {
		return Err("Missing `def main():` entrypoint in .s.px script".to_string());
	}

	Ok((stmts, caps))
}

fn split_assignment(line: &str) -> Option<(&str, &str)> {
	let mut in_quotes = false;
	for (idx, ch) in line.char_indices() {
		if ch == '"' {
			in_quotes = !in_quotes;
		} else if ch == '=' && !in_quotes {
			return Some((&line[..idx], &line[idx + 1..]));
		}
	}
	None
}

fn parse_call(line: &str) -> Option<(String, Vec<String>)> {
	let open = line.find('(')?;
	if !line.ends_with(')') {
		return None;
	}
	let name = line[..open].trim().to_string();
	let inner = &line[open + 1..line.len() - 1];
	let mut args = Vec::new();
	let mut cur = String::new();
	let mut in_quotes = false;
	let mut escaped = false;
	for ch in inner.chars() {
		if escaped {
			cur.push(ch);
			escaped = false;
			continue;
		}
		if ch == '\\' && in_quotes {
			cur.push(ch);
			escaped = true;
			continue;
		}
		if ch == '"' {
			in_quotes = !in_quotes;
			cur.push(ch);
		} else if ch == ',' && !in_quotes {
			if !cur.trim().is_empty() {
				args.push(cur.trim().to_string());
			}
			cur.clear();
		} else {
			cur.push(ch);
		}
	}
	if !cur.trim().is_empty() {
		args.push(cur.trim().to_string());
	}
	Some((name, args))
}

fn parse_expr(raw: &str, caps: &mut BTreeSet<String>, line_no: usize) -> Result<Expr, String> {
	if raw.starts_with("f\"") && raw.ends_with('"') && raw.len() >= 3 {
		let inner = &raw[2..raw.len() - 1];
		let mut parts = Vec::new();
		let mut i = 0;
		let bytes = inner.as_bytes();
		let mut lit_start = 0;
		while i < bytes.len() {
			if bytes[i] == b'{' {
				if i > lit_start {
					parts.push(FPart::Lit(inner[lit_start..i].to_string()));
				}
				let close = inner[i + 1..]
					.find('}')
					.ok_or_else(|| format!("Line {line_no}: Unclosed '{{' in f-string"))?;
				let var_name = inner[i + 1..i + 1 + close].trim().to_string();
				parts.push(FPart::Var(var_name));
				i = i + 1 + close + 1;
				lit_start = i;
			} else {
				i += 1;
			}
		}
		if lit_start < inner.len() {
			parts.push(FPart::Lit(inner[lit_start..].to_string()));
		}
		return Ok(Expr::FString(parts));
	}
	if raw.starts_with('"') && raw.ends_with('"') && raw.len() >= 2 {
		return Ok(Expr::Lit(raw[1..raw.len() - 1].to_string()));
	}
	if let Some((func, args)) = parse_call(raw) {
		if !args.is_empty() {
			return Err(format!("Line {line_no}: Only 0-arg expression calls supported"));
		}
		if let Some(cap) = func.strip_prefix("packx.") {
			caps.insert(cap.to_string());
			return Ok(Expr::Call0(func));
		}
	}
	if raw.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
		return Ok(Expr::Var(raw.to_string()));
	}
	Err(format!("Line {line_no}: Unsupported expression `{raw}`"))
}

/// Emits a valid, deterministic WebAssembly binary encoding all string literals in
/// passive/active linear memory and invoking host Hook SDK imports via `wasmi`.
fn emit_wasm(stmts: &[Stmt]) -> Result<Vec<u8>, String> {
	let mut data_buf: Vec<u8> = Vec::new();
	let mut intern_str = |s: &str| -> (i32, i32) {
		let offset = data_buf.len() as i32;
		let bytes = s.as_bytes();
		data_buf.extend_from_slice(bytes);
		(offset, bytes.len() as i32)
	};

	// Type signatures:
	// 0: () -> i32 (os_name/os_arch return string handle, main returns i32)
	// 1: (i32, i32) -> () (log_info, log_warn, fs_ensure_dir, env_add_path)
	// 2: (i32, i32, i32) -> () (ui_set_progress(pct, ptr, len))
	// 3: (i32, i32, i32, i32) -> () (fs_copy, env_set)
	// 4: (i32, i32, i32, i32, i32, i32) -> () (service_register)
	// 5: (i32, i32) -> i32 (str_lit(ptr, len) -> handle)
	// 6: (i32, i32) -> i32 (str_concat(h1, h2) -> handle)
	// 7: () -> i32 (main)
	let mut types = TypeSection::new();
	types.ty().function([], [ValType::I32]); // 0
	types.ty().function([ValType::I32, ValType::I32], []); // 1
	types.ty().function([ValType::I32, ValType::I32, ValType::I32], []); // 2
	types.ty().function([ValType::I32, ValType::I32, ValType::I32, ValType::I32], []); // 3
	types.ty().function(
		[ValType::I32, ValType::I32, ValType::I32, ValType::I32, ValType::I32, ValType::I32],
		[],
	); // 4
	types.ty().function([ValType::I32, ValType::I32], [ValType::I32]); // 5
	types.ty().function([ValType::I32, ValType::I32], [ValType::I32]); // 6
	// Additionally: host dispatch for handle-based calls so f-strings work seamlessly!
	// 7: (i32) -> () (log_info_h, log_warn_h, fs_ensure_dir_h, env_add_path_h)
	types.ty().function([ValType::I32], []); // 7
	// 8: (i32, i32) -> () (ui_set_progress_h(pct, handle))
	types.ty().function([ValType::I32, ValType::I32], []); // 8
	// 9: (i32, i32) -> () (fs_copy_h, env_set_h)
	// (same signature as 8)
	// 10: (i32, i32, i32) -> () (service_register_h(h1, h2, h3))
	types.ty().function([ValType::I32, ValType::I32, ValType::I32], []); // 9

	let mut imports = ImportSection::new();
	// Import indices 0..=10
	imports.import("packx", "os_name", EntityType::Function(0)); // 0
	imports.import("packx", "os_arch", EntityType::Function(0)); // 1
	imports.import("packx", "str_lit", EntityType::Function(5)); // 2
	imports.import("packx", "str_concat", EntityType::Function(6)); // 3
	imports.import("packx", "log_info", EntityType::Function(7)); // 4
	imports.import("packx", "log_warn", EntityType::Function(7)); // 5
	imports.import("packx", "ui_set_progress", EntityType::Function(8)); // 6
	imports.import("packx", "fs_ensure_dir", EntityType::Function(7)); // 7
	imports.import("packx", "fs_copy", EntityType::Function(8)); // 8
	imports.import("packx", "env_add_path", EntityType::Function(7)); // 9
	imports.import("packx", "env_set", EntityType::Function(8)); // 10
	imports.import("packx", "service_register", EntityType::Function(9)); // 11

	let main_func_idx = 12u32;

	let mut functions = FunctionSection::new();
	functions.function(0); // main: () -> i32

	let mut memories = MemorySection::new();
	memories.memory(MemoryType {
		minimum: 1,
		maximum: Some(4),
		memory64: false,
		shared: false,
		page_size_log2: None,
	});

	let mut exports = ExportSection::new();
	exports.export("memory", ExportKind::Memory, 0);
	exports.export("main", ExportKind::Func, main_func_idx);

	// Map variable names to WASM local indices (storing i32 string handles).
	let mut locals_map: HashMap<String, u32> = HashMap::new();
	for s in stmts {
		if let Stmt::Assign { var, .. } = s {
			if !locals_map.contains_key(var) {
				let idx = locals_map.len() as u32;
				locals_map.insert(var.clone(), idx);
			}
		}
	}

	let local_defs: Vec<(u32, ValType)> = if locals_map.is_empty() {
		vec![]
	} else {
		vec![(locals_map.len() as u32, ValType::I32)]
	};
	let mut func = Function::new(local_defs);

	let emit_expr = |func: &mut Function,
	                 expr: &Expr,
	                 intern: &mut dyn FnMut(&str) -> (i32, i32)|
	 -> Result<(), String> {
		match expr {
			Expr::Lit(s) => {
				let (ptr, len) = intern(s);
				func.instruction(&Instruction::I32Const(ptr));
				func.instruction(&Instruction::I32Const(len));
				func.instruction(&Instruction::Call(2)); // str_lit
			}
			Expr::Var(v) => {
				let idx = *locals_map
					.get(v)
					.ok_or_else(|| format!("Undefined variable '{v}'"))?;
				func.instruction(&Instruction::LocalGet(idx));
			}
			Expr::Call0(name) => match name.as_str() {
				"packx.os.name" => {
					func.instruction(&Instruction::Call(0));
				}
				"packx.os.arch" => {
					func.instruction(&Instruction::Call(1));
				}
				_ => return Err(format!("Unsupported 0-arg call '{name}'")),
			},
			Expr::FString(parts) => {
				if parts.is_empty() {
					let (ptr, len) = intern("");
					func.instruction(&Instruction::I32Const(ptr));
					func.instruction(&Instruction::I32Const(len));
					func.instruction(&Instruction::Call(2));
				} else {
					for (idx, p) in parts.iter().enumerate() {
						match p {
							FPart::Lit(s) => {
								let (ptr, len) = intern(s);
								func.instruction(&Instruction::I32Const(ptr));
								func.instruction(&Instruction::I32Const(len));
								func.instruction(&Instruction::Call(2));
							}
							FPart::Var(v) => {
								let local_idx = *locals_map
									.get(v)
									.ok_or_else(|| format!("Undefined f-string var '{v}'"))?;
								func.instruction(&Instruction::LocalGet(local_idx));
							}
						}
						if idx > 0 {
							func.instruction(&Instruction::Call(3)); // str_concat
						}
					}
				}
			}
		}
		Ok(())
	};

	for stmt in stmts {
		match stmt {
			Stmt::Assign { var, expr } => {
				emit_expr(&mut func, expr, &mut intern_str)?;
				let idx = locals_map[var];
				func.instruction(&Instruction::LocalSet(idx));
			}
			Stmt::Call { name, args } => {
				for arg in args {
					match arg {
						ArgVal::Int(n) => {
							func.instruction(&Instruction::I32Const(*n));
						}
						ArgVal::Str(e) => {
							emit_expr(&mut func, e, &mut intern_str)?;
						}
					}
				}
				let fn_idx = match name.as_str() {
					"packx.log.info" => 4,
					"packx.log.warn" => 5,
					"packx.ui.set_progress" => 6,
					"packx.fs.ensure_dir" => 7,
					"packx.fs.copy" => 8,
					"packx.env.add_path" => 9,
					"packx.env.set" => 10,
					"packx.service.register" => 11,
					_ => return Err(format!("Unsupported SDK call '{name}'")),
				};
				func.instruction(&Instruction::Call(fn_idx));
			}
		}
	}

	func.instruction(&Instruction::I32Const(0));
	func.instruction(&Instruction::End);

	let mut codes = CodeSection::new();
	codes.function(&func);

	let mut data = DataSection::new();
	if !data_buf.is_empty() {
		data.active(0, &ConstExpr::i32_const(0), data_buf);
	}

	let mut module = Module::new();
	module.section(&types);
	module.section(&imports);
	module.section(&functions);
	module.section(&memories);
	module.section(&exports);
	module.section(&codes);
	if !data.is_empty() {
		module.section(&data);
	}

	Ok(module.finish())
}

struct RuntimeState<'a> {
	host: &'a mut dyn HookSdkHost,
	strings: Vec<String>,
	error: Option<String>,
}

impl<'a> RuntimeState<'a> {
	fn push_str(&mut self, s: String) -> i32 {
		let idx = self.strings.len() as i32;
		self.strings.push(s);
		idx
	}

	fn get_str(&self, handle: i32) -> String {
		self.strings
			.get(handle as usize)
			.cloned()
			.unwrap_or_default()
	}
}

/// Executes a compiled `.s.px` WebAssembly module inside `wasmi` against `HookSdkHost`.
pub fn execute_wasm_hook(wasm_bytes: &[u8], host: &mut dyn HookSdkHost) -> Result<(), String> {
	let engine = Engine::default();
	let module = WasmiModule::new(&engine, wasm_bytes)
		.map_err(|e| format!("Invalid WASM module: {e}"))?;

	let mut store = Store::new(
		&engine,
		RuntimeState {
			host,
			strings: Vec::new(),
			error: None,
		},
	);
	let mut linker = <Linker<RuntimeState<'_>>>::new(&engine);

	linker
		.func_wrap("packx", "os_name", |mut caller: Caller<'_, RuntimeState<'_>>| -> i32 {
			let s = caller.data().host.os_name().to_string();
			caller.data_mut().push_str(s)
		})
		.map_err(|e| e.to_string())?;

	linker
		.func_wrap("packx", "os_arch", |mut caller: Caller<'_, RuntimeState<'_>>| -> i32 {
			let s = caller.data().host.os_arch().to_string();
			caller.data_mut().push_str(s)
		})
		.map_err(|e| e.to_string())?;

	linker
		.func_wrap(
			"packx",
			"str_lit",
			|mut caller: Caller<'_, RuntimeState<'_>>, ptr: i32, len: i32| -> i32 {
				let mem = caller.get_export("memory").and_then(|e| e.into_memory());
				let s = if let Some(m) = mem {
					let mut buf = vec![0u8; len.max(0) as usize];
					let _ = m.read(&caller, ptr.max(0) as usize, &mut buf);
					String::from_utf8_lossy(&buf).to_string()
				} else {
					String::new()
				};
				caller.data_mut().push_str(s)
			},
		)
		.map_err(|e| e.to_string())?;

	linker
		.func_wrap(
			"packx",
			"str_concat",
			|mut caller: Caller<'_, RuntimeState<'_>>, h1: i32, h2: i32| -> i32 {
				let combined = format!(
					"{}{}",
					caller.data().get_str(h1),
					caller.data().get_str(h2)
				);
				caller.data_mut().push_str(combined)
			},
		)
		.map_err(|e| e.to_string())?;

	linker
		.func_wrap(
			"packx",
			"log_info",
			|mut caller: Caller<'_, RuntimeState<'_>>, h: i32| {
				let s = caller.data().get_str(h);
				caller.data_mut().host.log_info(&s);
			},
		)
		.map_err(|e| e.to_string())?;

	linker
		.func_wrap(
			"packx",
			"log_warn",
			|mut caller: Caller<'_, RuntimeState<'_>>, h: i32| {
				let s = caller.data().get_str(h);
				caller.data_mut().host.log_warn(&s);
			},
		)
		.map_err(|e| e.to_string())?;

	linker
		.func_wrap(
			"packx",
			"ui_set_progress",
			|mut caller: Caller<'_, RuntimeState<'_>>, pct: i32, h: i32| {
				let s = caller.data().get_str(h);
				caller.data_mut().host.ui_set_progress(pct, &s);
			},
		)
		.map_err(|e| e.to_string())?;

	linker
		.func_wrap(
			"packx",
			"fs_ensure_dir",
			|mut caller: Caller<'_, RuntimeState<'_>>, h: i32| {
				let p = caller.data().get_str(h);
				if let Err(e) = caller.data_mut().host.fs_ensure_dir(&p) {
					caller.data_mut().error = Some(e);
				}
			},
		)
		.map_err(|e| e.to_string())?;

	linker
		.func_wrap(
			"packx",
			"fs_copy",
			|mut caller: Caller<'_, RuntimeState<'_>>, h_src: i32, h_dst: i32| {
				let src = caller.data().get_str(h_src);
				let dst = caller.data().get_str(h_dst);
				if let Err(e) = caller.data_mut().host.fs_copy(&src, &dst) {
					caller.data_mut().error = Some(e);
				}
			},
		)
		.map_err(|e| e.to_string())?;

	linker
		.func_wrap(
			"packx",
			"env_add_path",
			|mut caller: Caller<'_, RuntimeState<'_>>, h: i32| {
				let d = caller.data().get_str(h);
				if let Err(e) = caller.data_mut().host.env_add_path(&d) {
					caller.data_mut().error = Some(e);
				}
			},
		)
		.map_err(|e| e.to_string())?;

	linker
		.func_wrap(
			"packx",
			"env_set",
			|mut caller: Caller<'_, RuntimeState<'_>>, h_k: i32, h_v: i32| {
				let k = caller.data().get_str(h_k);
				let v = caller.data().get_str(h_v);
				if let Err(e) = caller.data_mut().host.env_set(&k, &v) {
					caller.data_mut().error = Some(e);
				}
			},
		)
		.map_err(|e| e.to_string())?;

	linker
		.func_wrap(
			"packx",
			"service_register",
			|mut caller: Caller<'_, RuntimeState<'_>>, h_n: i32, h_e: i32, h_a: i32| {
				let n = caller.data().get_str(h_n);
				let ex = caller.data().get_str(h_e);
				let ar = caller.data().get_str(h_a);
				if let Err(e) = caller.data_mut().host.service_register(&n, &ex, &ar) {
					caller.data_mut().error = Some(e);
				}
			},
		)
		.map_err(|e| e.to_string())?;

	let instance = linker
		.instantiate(&mut store, &module)
		.map_err(|e| format!("WASM instantiate failed: {e}"))?
		.start(&mut store)
		.map_err(|e| format!("WASM start failed: {e}"))?;

	let main_fn = instance
		.get_typed_func::<(), i32>(&store, "main")
		.map_err(|e| format!("Missing exported `main`: {e}"))?;

	let rc = main_fn
		.call(&mut store, ())
		.map_err(|e| format!("WASM execution trapped: {e}"))?;

	if let Some(err) = store.data().error.clone() {
		return Err(err);
	}
	if rc != 0 {
		return Err(format!("WASM main() returned non-zero status {rc}"));
	}
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	struct MockHost {
		logs: Vec<String>,
		dirs: Vec<String>,
		paths: Vec<String>,
	}

	impl HookSdkHost for MockHost {
		fn os_name(&self) -> &'static str { "linux" }
		fn os_arch(&self) -> &'static str { "x86_64" }
		fn log_info(&mut self, msg: &str) { self.logs.push(msg.to_string()); }
		fn log_warn(&mut self, msg: &str) { self.logs.push(msg.to_string()); }
		fn ui_set_progress(&mut self, _pct: i32, _label: &str) {}
		fn fs_ensure_dir(&mut self, path: &str) -> Result<(), String> {
			self.dirs.push(path.to_string());
			Ok(())
		}
		fn fs_copy(&mut self, _src: &str, _dst: &str) -> Result<(), String> { Ok(()) }
		fn env_add_path(&mut self, dir: &str) -> Result<(), String> {
			self.paths.push(dir.to_string());
			Ok(())
		}
		fn env_set(&mut self, _k: &str, _v: &str) -> Result<(), String> { Ok(()) }
		fn service_register(&mut self, _n: &str, _e: &str, _a: &str) -> Result<(), String> { Ok(()) }
	}

	#[test]
	fn compile_and_run_reference_setup_spx() {
		let src = r#"
def main():
	os_name = packx.os.name()
	arch = packx.os.arch()
	packx.log.info(f"Configuring KastrickDevTool for {os_name} ({arch})")
	packx.ui.set_progress(85, "Creating runtime directories...")
	packx.fs.ensure_dir("$instdir$/bin")
	packx.env.add_path("$instdir$/bin")
"#;
		let compiled = compile_spx_str("setup.s.px", src).unwrap();
		assert!(compiled.capabilities.contains(&"fs.ensure_dir".to_string()));
		assert!(compiled.capabilities.contains(&"env.add_path".to_string()));

		let mut host = MockHost {
			logs: vec![],
			dirs: vec![],
			paths: vec![],
		};
		execute_wasm_hook(&compiled.wasm_bytes, &mut host).unwrap();
		assert_eq!(host.logs[0], "Configuring KastrickDevTool for linux (x86_64)");
		assert_eq!(host.dirs, vec!["$instdir$/bin"]);
		assert_eq!(host.paths, vec!["$instdir$/bin"]);
	}
}
