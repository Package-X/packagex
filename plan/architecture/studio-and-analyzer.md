# PackageX Studio (`px-studio`) & Deep Project Analyzer (`px-analyzer`)

## 1. Multi-Window Desktop Studio Architecture (GPUI + WinLook `wl_animate`)

PackageX Studio (`packx-studio`, built with `gpui` + `gpui_platform`) uses dedicated native OS windows cleanly coordinated around the root Studio entity:

1. **Window 1 — DaVinci-Style Project Selector & 7-Tab Main Studio Editor:**
	- **Part 1 (Project Selector Launcher):** Top bar with `Local`, `Recent`, and `Templates` views, centered `PackageX Studio 2.4` header, production project registry path display, QoL search filter (`Ctrl+A/C/X/V`, caret, selection highlight, word-jump), and `16:9` project cards with coral selection borders and warning badges.
	- **Part 2 (Main Studio Editor):** Persistent left sidebar with editable **Project Name** (defaulting to the selected folder name), `.git` badge, and 7 navigation tabs covering all PackageX subsystems:
		- **Overview & Analysis:** Full `px-analyzer` inspection (Git repo, detected stack & frameworks, build/cache directories, PE/ELF/Mach-O binary & UI imports, script inventory & cross-OS parity warnings, existing installer configs).
		- **Package & Targets:** Full `[package]`, `[assembly]`, `[electron]`, scope (`user`/`machine`/`choice`), `elevate`, template, `compression`, `reproducible`, SBOM (`cyclonedx`/`spdx`/`none`), all 11 output targets, and external installer providers (**Master Packager**, **NSIS**, **Inno Setup**, **WiX Toolset**).
		- **Steps & Pipeline:** Visual `[[assembly.steps]]` and `[[assembly.<os>.steps]]` editor supporting `pre`/`install`/`post` phases, `before`/`after` ordering anchors, `dependency` (`on_missing`) remote bootstrappers, plus **Download Script & Auto-Build Helper Binary (`.exe` / bin)** (`fetch` + SHA-256 + `.s.px` WASM hook + standalone `px-stub` helper executable under `.packx/bin/`).
		- **Scripts & Languages:** Automatic detection of `.s.px`, `.ps1`, `.sh`, `.bat`, `.py`, `.lua`, `.rb` scripts; detects Windows-only `.ps1` gaps; lets authors configure per-OS target extensions (`.sh` for Linux/macOS, `.ps1` for Windows, `.s.px` universal); includes an interactive multiline editor, one-click `.ps1` -> `.sh` / `.s.px` counterpart generation, `.s.px` WASM compilation & capability audit, and helper executable building.
		- **UI Editor (`WinLook`):** Visual screen and widget tree editor for `wizard.pxs` (`Heading`, `Text`, `DirectoryPicker`, `PasswordInput`, `ProgressBar`, `Checkbox`, `Button`, `LogView`), `[ui].mode` (`schema` vs `html`), window dimensions, theme/backend (`win10`/`win11`/`auto`), headless fallback (`tui`/`cli`), and live animated preview driven by WinLook `wl_animate`.
		- **Security, Signing & Updater:** `[security]` AEAD password sealing (`Argon2id` + `XChaCha20-Poly1305`) and recovery (`none`/`key`/`pubkey`), `[signing]` (`local-ca`, `signtool`, `osslsigncode`, `azure-trusted-signing`, macOS notarize, Linux GPG), and `[updater]` signed feed + `zstd` delta patching configuration.
		- **Build, Inspect & Sandbox:** `packx check`, multi-target `packx build`, `-packagex-detail` inspector output, and `packx test` Desktop sandbox execution logs.

2. **Window 2 — Standalone Custom All-Rounder File Manager (`"Where is your Project?"`):**
	- Dedicated OS window (`960x620`) with drive/home shortcuts, editable path bar, filter input, clickable breadcrumbs, hidden-dotfile toggle, inline subfolder creation/renaming, and full **Right-Click Context Menu** (`Open Folder`, `Select & Analyze Project`, `New Subfolder...`, `Rename...`, `Copy Full Path`, `Open in OS File Explorer`, `Show/Hide Hidden Files`).

3. **Window 3 — Standalone `"Analysing Project Folder..."` Window:**
	- Dedicated OS progress window (`540x390`) running staged `px-analyzer` inspection in a background thread (`analyze_project_with_progress`) while animating live stage progress (`Git`, `Language Stack & Frameworks`, `Build & Cache Directories`, `goblin PE/ELF/Mach-O Binary Analysis`, `Scripts & OS Parity`, `Installers & Host Tools`) at 60fps via `wl_animate`.

## 2. Production Project Persistence Paths

- **Studio Project Registry (Launcher List):**
	- Overridden via `PACKX_HOME` (`$PACKX_HOME/studio_projects.json`) when set for isolated CI/testing.
	- **Windows Production:** `%LOCALAPPDATA%\PackageX\Studio\projects.json` (auto-reads legacy `%USERPROFILE%\.packx\studio_projects.json` if present).
	- **macOS Production:** `~/Library/Application Support/PackageX/Studio/projects.json`.
	- **Linux Production:** `$XDG_DATA_HOME/packagex/studio/projects.json` (defaults to `~/.local/share/packagex/studio/projects.json`).
- **Per-Project Workspace Files (inside the opened project directory):**
	- `app.px`, `wizard.pxs`, `.packx/studio.json` (script language extension rules + built helper binaries), `.packx/scripts/*`, and `.packx/bin/<step_id>[.exe]`.

## 3. Deep Project, Cache, Script & Binary Analyzer (`px-analyzer`)

When a project folder is selected, `px-analyzer` inspects:
- **Git Metadata:** `.git/HEAD`, `.git/config` remote URL, and repository name without requiring external `git` binaries.
- **Language & Toolchain Signals:** Rust (`Cargo.toml`), Node/Electron (`package.json`, `electron`, `electron-builder`, `electron-forge`), C/C++ (`CMakeLists.txt`, `meson.build`, `Makefile`, `*.sln`, `*.vcxproj`), Python (`pyproject.toml`), Go (`go.mod`), and .NET (`*.csproj`).
- **Build & Cache Directories:** Scans `target/release`, `target/debug`, `dist`, `build`, `out`, `release`, `.next`, `bin/Release`, `bin/Debug`, `cmake-build-*`, and `resources`.
- **Binary / Assembly Inspection (`goblin`):** Inspects discovered `.exe`, ELF, and Mach-O artifacts to determine target architecture, Windows subsystem (`WINDOWS_GUI` vs `WINDOWS_CUI`), `.rsrc` resource presence, Authenticode signing state, and imported UI libraries (`USER32.dll`, `D3D11.dll`, `WebView2Loader.dll`, `libcef.dll`, `Qt*`, `libgtk*`, `libwayland*`, `AppKit`).
- **Scripts & Cross-OS Parity:** Discovers `.s.px`, `.ps1`, `.sh`, `.bat`, `.cmd`, `.py`, `.zsh`, `.lua`, `.rb`, detects OS gaps (e.g., Windows-only `.ps1`), and provides counterpart generators (`.ps1` -> `.sh` / `.s.px`) and standalone helper binary building.
- **Existing Installer Providers:** Detects PackageX (`*.px`, `*.pxs`), NSIS (`*.nsi`), Inno Setup (`*.iss`), WiX (`*.wxs`), and Master Packager (`*.mpdev`), and probes local availability of external provider CLIs (`makensis`, `ISCC`, `wix`, `masterpackager`).
