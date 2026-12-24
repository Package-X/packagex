//! Reusable UTF-8-safe text cursor, selection, clipboard (`Ctrl+A`/`C`/`X`/`V`),
//! word-jump, and multiline editing helpers for GPUI text inputs across PackageX Studio.

use gpui::{div, prelude::*, px, rgb, ClipboardItem, Context, IntoElement, KeyDownEvent};
use std::ops::Range;

/// Cursor & selection state for whichever text input currently owns keyboard focus.
#[derive(Debug, Clone, Default)]
pub struct TextEditState {
	pub cursor: usize,
	pub selection_anchor: Option<usize>,
	pub context_menu_pos: Option<(f32, f32)>,
}

/// Outcome returned by `handle_key_event` so callers know whether to refresh filters or close popups.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextKeyOutcome {
	Unhandled,
	Edited,
	CursorMoved,
	Submit,
	Escape,
}

impl TextEditState {
	/// Places the caret at the end of `text` with no active selection.
	pub fn focus_end(&mut self, text: &str) {
		self.cursor = text.len();
		self.selection_anchor = None;
		self.context_menu_pos = None;
	}

	/// Selects the entire `text` buffer (`Ctrl+A` or double-click).
	pub fn select_all(&mut self, text: &str) {
		self.selection_anchor = Some(0);
		self.cursor = text.len();
	}

	/// Clamps cursor and selection anchor to valid UTF-8 boundaries of `text`.
	pub fn clamp(&mut self, text: &str) {
		self.cursor = clamp_char_boundary(text, self.cursor);
		if let Some(a) = self.selection_anchor {
			let clamped = clamp_char_boundary(text, a);
			if clamped == self.cursor {
				self.selection_anchor = None;
			} else {
				self.selection_anchor = Some(clamped);
			}
		}
	}

	/// Returns sorted byte range of active selection if any.
	pub fn selection_range(&self, text: &str) -> Option<Range<usize>> {
		let anchor = clamp_char_boundary(text, self.selection_anchor?);
		let cursor = clamp_char_boundary(text, self.cursor);
		if anchor == cursor {
			None
		} else if anchor < cursor {
			Some(anchor..cursor)
		} else {
			Some(cursor..anchor)
		}
	}

	/// Extracts the currently selected slice (or whole buffer if requested as fallback).
	pub fn selected_text<'a>(&self, text: &'a str) -> Option<&'a str> {
		let range = self.selection_range(text)?;
		Some(&text[range])
	}

	/// Replaces active selection with `replacement`, or inserts at `cursor`.
	pub fn insert_or_replace(&mut self, text: &mut String, replacement: &str) {
		self.clamp(text);
		if let Some(range) = self.selection_range(text) {
			let start = range.start;
			text.replace_range(range, replacement);
			self.cursor = start + replacement.len();
			self.selection_anchor = None;
		} else {
			let pos = clamp_char_boundary(text, self.cursor);
			text.insert_str(pos, replacement);
			self.cursor = pos + replacement.len();
		}
	}

	/// Deletes active selection, returning `true` if something was removed.
	pub fn delete_selection(&mut self, text: &mut String) -> bool {
		if let Some(range) = self.selection_range(text) {
			let start = range.start;
			text.replace_range(range, "");
			self.cursor = start;
			self.selection_anchor = None;
			return true;
		}
		false
	}

	/// Handles all standard QoL text editing shortcuts:
	/// `Ctrl/Cmd + A/C/X/V`, `Left/Right/Home/End` (`+Shift`, `+Ctrl` word jump),
	/// `Backspace/Delete` (`+Ctrl` word delete), `Enter`, `Escape`, and character insertion.
	pub fn handle_key_event<T: 'static>(
		&mut self,
		event: &KeyDownEvent,
		text: &mut String,
		multiline: bool,
		cx: &mut Context<T>,
	) -> TextKeyOutcome {
		self.clamp(text);
		let key = event.keystroke.key.as_str();
		let mods = event.keystroke.modifiers;
		let primary_mod = mods.control || mods.platform;

		if key == "escape" {
			self.context_menu_pos = None;
			return TextKeyOutcome::Escape;
		}

		if key == "enter" {
			if multiline {
				self.insert_or_replace(text, "\n");
				return TextKeyOutcome::Edited;
			}
			return TextKeyOutcome::Submit;
		}

		if primary_mod {
			match key {
				"a" => {
					self.select_all(text);
					return TextKeyOutcome::CursorMoved;
				}
				"c" => {
					let payload = self
						.selected_text(text)
						.map(|s| s.to_string())
						.unwrap_or_else(|| text.clone());
					if !payload.is_empty() {
						cx.write_to_clipboard(ClipboardItem::new_string(payload));
					}
					return TextKeyOutcome::CursorMoved;
				}
				"x" => {
					if let Some(sel) = self.selected_text(text).map(|s| s.to_string()) {
						cx.write_to_clipboard(ClipboardItem::new_string(sel));
						self.delete_selection(text);
						return TextKeyOutcome::Edited;
					} else if !text.is_empty() {
						cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
						text.clear();
						self.cursor = 0;
						self.selection_anchor = None;
						return TextKeyOutcome::Edited;
					}
					return TextKeyOutcome::CursorMoved;
				}
				"v" => {
					if let Some(clip) = cx.read_from_clipboard().and_then(|c| c.text()) {
						let normalized = if multiline {
							clip.replace("\r\n", "\n")
						} else {
							clip.replace("\r\n", " ").replace('\n', " ")
						};
						self.insert_or_replace(text, &normalized);
						return TextKeyOutcome::Edited;
					}
					return TextKeyOutcome::CursorMoved;
				}
				"backspace" => {
					if !self.delete_selection(text) && self.cursor > 0 {
						let prev = prev_word_boundary(text, self.cursor);
						text.replace_range(prev..self.cursor, "");
						self.cursor = prev;
					}
					return TextKeyOutcome::Edited;
				}
				"delete" => {
					if !self.delete_selection(text) && self.cursor < text.len() {
						let next = next_word_boundary(text, self.cursor);
						text.replace_range(self.cursor..next, "");
					}
					return TextKeyOutcome::Edited;
				}
				_ => {}
			}
		}

		match key {
			"left" => {
				let target = if !mods.shift && self.selection_range(text).is_some() {
					self.selection_range(text).unwrap().start
				} else if primary_mod {
					prev_word_boundary(text, self.cursor)
				} else {
					prev_char_boundary(text, self.cursor)
				};
				self.move_cursor(target, mods.shift);
				return TextKeyOutcome::CursorMoved;
			}
			"right" => {
				let target = if !mods.shift && self.selection_range(text).is_some() {
					self.selection_range(text).unwrap().end
				} else if primary_mod {
					next_word_boundary(text, self.cursor)
				} else {
					next_char_boundary(text, self.cursor)
				};
				self.move_cursor(target, mods.shift);
				return TextKeyOutcome::CursorMoved;
			}
			"up" if multiline => {
				let target = move_vertical_line(text, self.cursor, -1);
				self.move_cursor(target, mods.shift);
				return TextKeyOutcome::CursorMoved;
			}
			"down" if multiline => {
				let target = move_vertical_line(text, self.cursor, 1);
				self.move_cursor(target, mods.shift);
				return TextKeyOutcome::CursorMoved;
			}
			"home" => {
				let target = if multiline && !primary_mod {
					line_start_offset(text, self.cursor)
				} else {
					0
				};
				self.move_cursor(target, mods.shift);
				return TextKeyOutcome::CursorMoved;
			}
			"end" => {
				let target = if multiline && !primary_mod {
					line_end_offset(text, self.cursor)
				} else {
					text.len()
				};
				self.move_cursor(target, mods.shift);
				return TextKeyOutcome::CursorMoved;
			}
			"backspace" => {
				if !self.delete_selection(text) && self.cursor > 0 {
					let prev = prev_char_boundary(text, self.cursor);
					text.replace_range(prev..self.cursor, "");
					self.cursor = prev;
				}
				return TextKeyOutcome::Edited;
			}
			"delete" => {
				if !self.delete_selection(text) && self.cursor < text.len() {
					let next = next_char_boundary(text, self.cursor);
					text.replace_range(self.cursor..next, "");
				}
				return TextKeyOutcome::Edited;
			}
			"tab" if multiline => {
				self.insert_or_replace(text, "\t");
				return TextKeyOutcome::Edited;
			}
			_ => {}
		}

		if let Some(ref ch) = event.keystroke.key_char {
			if !mods.control && !mods.platform && !mods.alt {
				self.insert_or_replace(text, ch);
				return TextKeyOutcome::Edited;
			}
		}

		TextKeyOutcome::Unhandled
	}

	fn move_cursor(&mut self, target: usize, extend_selection: bool) {
		if extend_selection {
			if self.selection_anchor.is_none() {
				self.selection_anchor = Some(self.cursor);
			}
			self.cursor = target;
			if self.selection_anchor == Some(self.cursor) {
				self.selection_anchor = None;
			}
		} else {
			self.cursor = target;
			self.selection_anchor = None;
		}
	}
}

/// Renders a single-line text value with selection highlight and true cursor caret when focused.
pub fn render_single_line_text(
	value: &str,
	placeholder: &str,
	edit: &TextEditState,
	focused: bool,
	text_rgb: u32,
	placeholder_rgb: u32,
) -> impl IntoElement {
	if !focused {
		if value.is_empty() {
			return div().text_color(rgb(placeholder_rgb)).child(placeholder.to_string());
		}
		return div().text_color(rgb(text_rgb)).child(value.to_string());
	}

	if value.is_empty() {
		return div()
			.flex()
			.items_center()
			.child(div().w(px(1.5)).h(px(13.0)).bg(rgb(0xe05a47)))
			.child(div().text_color(rgb(placeholder_rgb)).child(placeholder.to_string()));
	}

	let cursor = clamp_char_boundary(value, edit.cursor);
	if let Some(sel) = edit.selection_range(value) {
		let before = &value[..sel.start];
		let middle = &value[sel.start..sel.end];
		let after = &value[sel.end..];
		let caret_at_start = cursor <= sel.start;
		return div()
			.flex()
			.items_center()
			.overflow_hidden()
			.when(!before.is_empty(), |el| {
				el.child(div().text_color(rgb(text_rgb)).child(before.to_string()))
			})
			.when(caret_at_start, |el| {
				el.child(div().w(px(1.5)).h(px(13.0)).bg(rgb(0xe05a47)))
			})
			.child(
				div()
					.bg(rgb(0x2f5f9e))
					.text_color(rgb(0xffffff))
					.rounded_xs()
					.child(middle.to_string()),
			)
			.when(!caret_at_start, |el| {
				el.child(div().w(px(1.5)).h(px(13.0)).bg(rgb(0xe05a47)))
			})
			.when(!after.is_empty(), |el| {
				el.child(div().text_color(rgb(text_rgb)).child(after.to_string()))
			});
	}

	let left = &value[..cursor];
	let right = &value[cursor..];
	div()
		.flex()
		.items_center()
		.overflow_hidden()
		.when(!left.is_empty(), |el| {
			el.child(div().text_color(rgb(text_rgb)).child(left.to_string()))
		})
		.child(div().w(px(1.5)).h(px(13.0)).bg(rgb(0xe05a47)))
		.when(!right.is_empty(), |el| {
			el.child(div().text_color(rgb(text_rgb)).child(right.to_string()))
		})
}

fn clamp_char_boundary(s: &str, idx: usize) -> usize {
	let mut clamped = idx.min(s.len());
	while clamped > 0 && !s.is_char_boundary(clamped) {
		clamped -= 1;
	}
	clamped
}

fn prev_char_boundary(s: &str, idx: usize) -> usize {
	let idx = clamp_char_boundary(s, idx);
	if idx == 0 {
		return 0;
	}
	s[..idx]
		.char_indices()
		.next_back()
		.map(|(i, _)| i)
		.unwrap_or(0)
}

fn next_char_boundary(s: &str, idx: usize) -> usize {
	let idx = clamp_char_boundary(s, idx);
	if idx >= s.len() {
		return s.len();
	}
	let ch_len = s[idx..].chars().next().map(char::len_utf8).unwrap_or(0);
	(idx + ch_len).min(s.len())
}

fn is_word_char(c: char) -> bool {
	c.is_alphanumeric() || c == '_' || c == '-' || c == '.'
}

fn prev_word_boundary(s: &str, idx: usize) -> usize {
	let mut pos = prev_char_boundary(s, idx);
	while pos > 0 {
		let prev = prev_char_boundary(s, pos);
		let ch = s[prev..pos].chars().next().unwrap_or(' ');
		if is_word_char(ch) {
			break;
		}
		pos = prev;
	}
	while pos > 0 {
		let prev = prev_char_boundary(s, pos);
		let ch = s[prev..pos].chars().next().unwrap_or(' ');
		if !is_word_char(ch) {
			break;
		}
		pos = prev;
	}
	pos
}

fn next_word_boundary(s: &str, idx: usize) -> usize {
	let mut pos = clamp_char_boundary(s, idx);
	while pos < s.len() {
		let ch = s[pos..].chars().next().unwrap_or(' ');
		if is_word_char(ch) {
			break;
		}
		pos = next_char_boundary(s, pos);
	}
	while pos < s.len() {
		let ch = s[pos..].chars().next().unwrap_or(' ');
		if !is_word_char(ch) {
			break;
		}
		pos = next_char_boundary(s, pos);
	}
	pos
}

fn line_start_offset(s: &str, idx: usize) -> usize {
	let idx = clamp_char_boundary(s, idx);
	s[..idx].rfind('\n').map(|p| p + 1).unwrap_or(0)
}

fn line_end_offset(s: &str, idx: usize) -> usize {
	let idx = clamp_char_boundary(s, idx);
	s[idx..].find('\n').map(|p| idx + p).unwrap_or(s.len())
}

fn move_vertical_line(s: &str, idx: usize, dir: i32) -> usize {
	let start = line_start_offset(s, idx);
	let col_chars = s[start..idx].chars().count();
	if dir < 0 {
		if start == 0 {
			return 0;
		}
		let prev_end = start - 1;
		let prev_start = line_start_offset(s, prev_end);
		offset_at_char_col(s, prev_start, prev_end, col_chars)
	} else {
		let end = line_end_offset(s, idx);
		if end >= s.len() {
			return s.len();
		}
		let next_start = end + 1;
		let next_end = line_end_offset(s, next_start);
		offset_at_char_col(s, next_start, next_end, col_chars)
	}
}

fn offset_at_char_col(s: &str, line_start: usize, line_end: usize, col_chars: usize) -> usize {
	let slice = &s[line_start..line_end];
	for (n, (byte_i, _)) in slice.char_indices().enumerate() {
		if n == col_chars {
			return line_start + byte_i;
		}
	}
	line_end
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn cursor_selection_replace_and_boundaries() {
		let mut buf = "hello world".to_string();
		let mut st = TextEditState::default();
		st.focus_end(&buf);
		assert_eq!(st.cursor, 11);

		st.select_all(&buf);
		assert_eq!(st.selection_range(&buf), Some(0..11));
		st.insert_or_replace(&mut buf, "packx");
		assert_eq!(buf, "packx");
		assert_eq!(st.cursor, 5);
		assert_eq!(st.selection_range(&buf), None);

		st.cursor = prev_word_boundary(&buf, 5);
		assert_eq!(st.cursor, 0);
	}
}
