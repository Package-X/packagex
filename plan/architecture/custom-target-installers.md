# Custom Target Installers: Addons, Mods & Extensions

## 1. Purpose

PackageX supports two related but distinct installation domains:

- **Native application installation:** installs an application and its owned runtime/files into an OS-managed destination, optionally registering shortcuts, services, file associations, and uninstall entries.
- **Custom target installation:** installs a package into an existing host application's ecosystem, such as a Blender addon directory, a Minecraft instance/mods directory, or another plugin/extension host.

Custom target installers are first-class PackageX outputs, not a special case hidden inside native application installers. They reuse the common package format, deterministic payload assembly, signatures, dependency resolution, integrity checks, UI, scripting, logging, and transaction journal. A target adapter supplies host-specific discovery, compatibility rules, destination resolution, registration, and lifecycle behavior.

The target host is not assumed to be owned or installed by PackageX. PackageX must not silently replace, modify, or take ownership of the host application.

## 2. Target Model

A custom target is described by a named adapter with a versioned capability contract. A target adapter may be built in, supplied by an SDK/toolbelt component, or provided by a separately versioned trusted extension.

| Target family | Example target | Typical payload |
| --- | --- | --- |
| 3D/content applications | Blender addon | Python package, addon metadata, assets, optional native binaries |
| Games | Minecraft mod | JAR, assets, metadata, dependencies |
| Game instances | Minecraft modpack | Compatible mods, configs, resource packs and metadata |
| Creative applications | Host-specific plugin | Plugin bundle, scripts, resources |
| General extensions | Configured extension host | Files and metadata defined by an adapter |

These are examples, not hard-coded limits. New target types can be added without changing the core installer runtime, provided they implement the target contract and pass capability validation.

## 3. Manifest Shape

The .px manifest gains a [custom_target] section. Native application packages continue to use their existing [package], [assembly], and native target declarations.

Illustrative manifest:

    [package]
    name = "Example Blender Addon"
    version = "1.2.0"
    engine = "2.4"
    publisher = "Example Publisher"
    targets = ["custom"]

    [custom_target]
    adapter = "blender.addon"
    adapter_version = "^1.0"
    host = "blender"
    install_mode = "addon"
    instance_selection = "prompt" # prompt | configured | all-compatible
    conflict_policy = "ask"        # ask | replace-owned | fail
    backup_policy = "rollback"     # rollback | retain | none

    [custom_target.compatibility]
    host_versions = ">=3.6 <6.0"
    platforms = ["windows-x64", "linux-x64", "macos-arm64", "macos-x64"]

    [custom_target.discovery]
    strategy = "adapter"
    allow_user_path_override = true

    [[custom_target.dependencies]]
    id = "example.shared-library"
    version = "^2.0"
    optional = true

    [custom_target.payload]
    source = "dist/blender-addon/"
    layout = "adapter-defined"

    [custom_target.lifecycle]
    enable_after_install = false
    disable_before_update = true
    preserve_user_data = true

The example is illustrative; exact keys and validation rules are finalized by the .px schema. A custom target must not be inferred from a package name or file extension. The manifest explicitly selects the target adapter.

## 4. Adapter Contract

Each adapter declares:

- Stable adapter ID and semantic version.
- Supported host products, host version ranges, OS/architecture combinations and installation modes.
- Read-only host/instance discovery methods.
- Destination resolution and path ownership rules.
- Payload layout and metadata validation.
- Dependency and conflict detection.
- Optional enable/disable, reload, registration, and post-install verification capabilities.
- Whether host shutdown is required for safe changes.
- Whether the operation supports atomic replacement, rollback, repair, and uninstall.
- Any required host-specific permissions or user interaction.

The engine consumes capabilities rather than assuming every host supports the same operations. Unsupported capabilities must be reported during packx check and preflight; they must never silently degrade into unsafe file operations.

Adapters should be declarative where possible. Any executable adapter logic must run through a restricted, versioned interface and must not receive unrestricted elevated execution merely because the outer installer is elevated.

## 5. Host and Instance Discovery

Discovery is read-only and happens before mutation.

- Discover installed host applications and supported versions through adapter-defined sources.
- Discover user-managed instances/profiles where the host supports them.
- Allow explicit user path selection when automatic discovery is unavailable or ambiguous.
- Validate selected paths and host identity before writing.
- Do not assume one global host install: a user may have multiple Blender versions, Minecraft launchers, profiles, or portable instances.
- Do not scan unrelated directories without a declared discovery scope and user-visible explanation.

For Minecraft-like environments, the adapter must distinguish launcher/instance layouts and must not assume every launcher uses the same directory structure. For Blender, it must account for version-specific addon locations and user-configured script paths.

## 6. Installation, Updates and Ownership

Custom-target operations use the common runtime transaction journal, but the transaction root is the selected host target rather than a native application install directory.

1. Resolve and validate the host and instance.
2. Check host version, platform, dependencies, conflicts, free space, and host-running state.
3. Stage payload on the same filesystem as the final destination.
4. Verify all payload hashes and adapter-declared metadata.
5. Snapshot files and host metadata that the adapter is permitted to change.
6. Commit through atomic directory replacement where supported; otherwise use a journaled sequence with explicit rollback guarantees.
7. Run adapter verification and optional registration/enable operations.
8. Record PackageX ownership metadata outside the managed payload where the host permits it.

Updates must only replace files owned by the matching PackageX package identity. Files modified by the user or not owned by the package must be preserved or surfaced for an explicit conflict decision. A package update must not erase user configuration, saves, worlds, projects, or other host data.

Uninstall removes only package-owned files and reverses only registrations recorded by that package. Shared dependencies are reference-tracked by package identity and may be removed only when no remaining installation depends on them, or after explicit user confirmation.

## 7. Compatibility, Dependencies and Conflicts

Compatibility is checked against the selected host version, host API/ABI where available, OS, architecture, and other adapter-defined constraints. A package may declare dependencies on other custom packages, host-provided components, or external prerequisites.

The engine must distinguish:
- Missing required dependency.
- Optional dependency not selected.
- Incompatible host or instance.
- Conflicting package identity or destination.
- File collision with unowned content.
- Host process currently preventing a safe update.

Dependency resolution must be deterministic for reproducible builds. Runtime resolution of remote dependencies must use pinned versions and SHA-256 digests when reproducible mode is enabled. No adapter may silently download and execute an unpinned dependency.

## 8. Security Boundaries

- Treat package payloads, adapter metadata, host metadata, archive paths and discovered instance paths as untrusted input.
- Reject path traversal, absolute archive paths, unsafe symlinks, case-collision ambiguities and writes outside the adapter-approved destination.
- Do not execute addon or mod code during installation as a validation shortcut.
- Do not run the host application or its scripts with elevated privileges to install a user-level addon.
- Keep adapter permissions capability-scoped: read host metadata, write approved target paths, and perform only explicitly declared lifecycle operations.
- Require publisher/signature policy and payload integrity verification before commit.
- Report external installers or host-managed package managers as non-rollbackable unless the adapter can prove transactional behavior.
- Keep -packagex-detail and --dry-run read-only, including for custom targets.

## 9. Lifecycle and Host Integration

Host-specific lifecycle actions are optional capabilities, not universal requirements. Examples include enabling an addon, refreshing a plugin registry, updating a mod list, or asking the user to restart the host.

The default must be conservative:
- Do not auto-enable newly installed code unless the package or user explicitly requests it and the adapter supports safe activation.
- Do not terminate a running host application without explicit user approval.
- If a host is running and files cannot be safely replaced, defer the operation or request a clean host shutdown.
- Do not claim that a mod/addon is active merely because its files were copied successfully.

## 10. Custom Installer Outputs and User Experience

A custom-target package may be distributed as a self-contained .exe/native installer wrapper, a host-neutral PackageX archive, or another output supported by the adapter and selected platform. The output format is separate from the installation target: a Windows executable can install a Blender addon, and a cross-platform package can target a Minecraft instance.

The installer UI should present discovered hosts/instances, compatibility results, destination, dependencies, conflicts, and the planned changes. Headless mode must provide equivalent deterministic selection flags and diagnostics. A user must be able to inspect the plan before committing.

## 11. Capability Matrix and Acceptance Criteria

Each adapter publishes a capability matrix for:

- Discovery and manual path selection.
- Multiple host versions/instances.
- Install, update, repair and uninstall.
- Atomic commit and rollback.
- Conflict detection and user-data preservation.
- Dependency resolution.
- Host-running detection and deferred operations.
- Enable/disable/reload integration.
- User-level and machine-level target permissions.

A custom target is supported only for the operations its adapter explicitly advertises. packx check rejects unsupported combinations; -packagex-detail reports the selected adapter, host constraints, destinations and planned operations; --dry-run evaluates the real target without mutation.

Initial proof-of-concept adapters should cover:
1. Blender addon install/update/uninstall with multiple Blender versions and user-configured addon paths.
2. Minecraft mod installation into explicitly selected instances, with host/loader/game-version compatibility and safe conflict handling.

A later adapter should demonstrate that the contract is genuinely extensible by implementing a third-party plugin/extension host without changes to the core runtime.

## 12. Non-Goals

- PackageX does not become a game launcher or mod hosting service.
- PackageX does not guarantee that arbitrary third-party addon/mod code is safe to execute.
- PackageX does not take ownership of host applications, user projects, saves, worlds, or global host configuration.
- PackageX does not require every host to support automatic activation, atomic updates, or rollback; capabilities and limitations must be explicit.
