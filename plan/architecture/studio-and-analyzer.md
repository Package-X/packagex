# PackageX Studio (`px-studio`) & Deep Project Analyzer (`px-analyzer`)

## 1. Two-Part Desktop Studio Architecture (GPUI + WinLook `wl_animate`)

PackageX Studio provides a GPU-accelerated desktop IDE (`px-studio`, built with `gpui` + `gpui_platform`) organized into two distinct parts inspired by DaVinci Resolve's Project Manager workflow:

1. **Part 1 — Project Selector Launcher:**
	- Top bar with `Local`, `Recent`, and `Templates` views, centered `PackageX Studio` header, search filter, sort toggle, and grid/list switch.
	- `16:9` project cards with accent selection outline, framework/status badges, and `+ New Project` action.
	- Bottom bar with `Export` / `Import` on the left and `New Project` / `Open` on the right.
	- Clicking `+` or `New Project` opens **"Where is your Project?"** with a **built-in custom File Manager** (100% GPUI-rendered for an all-rounder setup with drive/home shortcuts, breadcrumbs, filterable directory tree, and path input — zero OS-native file picker dependencies).

2. **Part 2 — Main Studio Editor:**
	- **Left Sidebar:** Displays the editable **Project Name** at the top (defaulting to the selected folder's name) and dedicated navigation tabs beneath it:
		- **Overview & Analysis:** Full `px-analyzer` inspection (Git repo, detected languages, build/cache directories, PE/ELF binary & UI framework detection, existing installer configs).
		- **Installer & Providers:** Configure PackageX targets (`exe`, `msi`, `msix`, `winget`, `dmg`, `pkg`, `deb`, `rpm`, `appimage`, `flatpak`) alongside external installer providers (**Master Packager**, **NSIS**, **Inno Setup**, **WiX Toolset**).
		- **UI Designer (`wl_animate`):** Interactive custom installer UI designer & animated live preview driven by WinLook's `wl_animate` (`FrameClock`, `Tween`, `Easing`) and `.pxs` schema persistence.
		- **Scripts & Security:** `.s.px` WASM hook capability inspection, `[security]` password sealing (`Argon2id` + `XChaCha20-Poly1305`), recovery slots, and local CA signing configuration.
		- **Build & Sandbox:** Direct `packx check`, `packx build`, `packx test` (Desktop sandbox), `-packagex-detail` inspection, and external provider command execution with live log streaming.

## 2. Deep Project, Cache & Binary Analyzer (`px-analyzer`)

When a project folder is selected, `px-analyzer` inspects:
- **Git Metadata:** `.git/HEAD`, `.git/config` remote URL, and repository name without requiring external `git` binaries.
- **Language & Toolchain Signals:** Rust (`Cargo.toml`), Node/Electron (`package.json`, `electron`, `electron-builder`, `electron-forge`), C/C++ (`CMakeLists.txt`, `meson.build`, `Makefile`, `*.sln`, `*.vcxproj`), Python (`pyproject.toml`), Go (`go.mod`), and .NET (`*.csproj`).
- **Build & Cache Directories:** Scans `target/release`, `target/debug`, `dist`, `build`, `out`, `release`, `.next`, `bin/Release`, `bin/Debug`, `cmake-build-*`, and `resources/app.asar`.
- **Binary / Assembly Inspection (`goblin`):** Inspects discovered `.exe`, ELF, and Mach-O artifacts to determine target architecture, Windows subsystem (`WINDOWS_GUI` vs `WINDOWS_CUI`), `.rsrc` resource presence, Authenticode signing state, and imported UI libraries (`USER32.dll`, `D3D11.dll`, `WebView2Loader.dll`, `libcef.dll`, `Qt*`, `libgtk*`, `libwayland*`, `AppKit`).
- **Existing Installer Providers:** Detects PackageX (`*.px`, `*.pxs`), NSIS (`*.nsi`), Inno Setup (`*.iss`), WiX (`*.wxs`), and Master Packager / MSIX / MSI definitions, and checks local availability of external provider CLIs (`makensis`, `ISCC`, `wix`, `masterpackager`).
