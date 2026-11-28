# Makita Launcher

Makita Launcher builds Victory forks from Git and runs them on Windows or Linux using game files you supply. It manages engine builds, launch settings, controls, shader caches, diagnostics, and launcher updates.

## Install

- **Windows x86-64** — run Makita Launcher Setup. The optional **Fork build tools** component installs Git, Rust, and Visual Studio C++ Build Tools through WinGet. Setup adds a desktop shortcut and Start menu entries for **Play now**, **Safe mode**, **Warm up again**, and **Settings, controls and logs**. [GitHub Releases](https://github.com/makita-vi/makita-launcher/releases)
- **Linux x86-64** — extract the archive and run `./install.sh` to add Makita Launcher to your applications menu, or run `./victory-launcher` from the extracted folder. **Automatic** on **Play** prefers the bundled Makita Proton 11.0-3, with its patched wineserver and newer vkd3d-proton. The runtime requires glibc 2.38 or newer and runs without Steam. You can also select another installed Proton. Source revisions, the wineserver patch, and license notices are in the archive's `proton/` folder.

To move from a date-numbered build to **v0.0.1**, close the launcher and install this release over the existing copy once. Engines, settings, saves, and caches carry over. The installed v0.0.1 launcher can then follow the new signed release versions.

## Play and build forks

On **Play**, choose the folder containing your Xbox Series game dump or its parent if the dump is in `Content`. The launcher checks the required files and reports the detected version. The tested game version is **1.0.2.1**.

On builds with guided setup, the launcher starts building **RAZDA4A XEN `dev`** on the first run without an installed engine. **Play** shows the build log and lets you cancel or retry. To choose a different fork, open **Forks**.

1. Paste an HTTPS clone URL from GitHub or GitLab. Enter a branch containing the Rust source, or leave the branch blank to follow the repository default.
2. Select **Clone and build**. The launcher clones the branch and its submodules, compiles it locally, and selects the completed engine.
3. Choose **Play** to start the selected engine. The readiness check shows which setup and warm-up steps are due.

**Forks** and **Switch engine** on **Play** let you switch between local builds and installed legacy engines. Each source build records its repository, branch, commit hash, subject, and commit date. **Play** and **Forks** show the subject and how long ago the commit was made. **Rebuild** fetches the branch again. If a rebuild fails or is cancelled, the previous build stays available. Git and Cargo build scripts run with your user permissions, so build repositories you trust.

### Build requirements

- **Windows** — Git, Rust via rustup, and Visual Studio Build Tools with **Desktop development with C++** and a Windows SDK. Builds with tool setup can install missing tools through WinGet. Visual Studio installation may request administrator approval. [Microsoft Rust setup](https://learn.microsoft.com/en-us/windows/dev-environment/rust/setup)
- **Linux** — Git, Rust via rustup, LLVM with `clang-cl`, `lld-link`, and `llvm-lib`, plus `cargo-xwin` or a Windows SDK in the `/winsysroot` layout. The launcher looks for that SDK at `${XDG_DATA_HOME:-~/.local/share}/xwin-sdk` or `VICTORY_XWIN_SDK`. Builds with tool setup can install rustup and `cargo-xwin` for the current user and use `pkexec` with pacman, APT, DNF, or Zypper for system packages. [cargo-xwin setup](https://github.com/rust-cross/cargo-xwin#installation)
- **Fork source** — The repository root needs a Cargo workspace that builds `victory.exe` for `x86_64-pc-windows-msvc` and accepts `victory.exe run <game-exe> --execute`. Use the Rust toolchain pinned by the fork if it specifies one. Network access is needed to fetch the source, toolchains, and dependencies.

## Controls and in-game settings

- **Controls** edits the shared `input.ini` on compatible builds. Set mouse sensitivity, Y-axis inversion, smoothing, dead zone, response curve, cursor capture, and the Default or Classic control scheme. Configure on-foot, vehicle, and Classic bindings, add multiple keys to a binding, and set cursor-release and vehicle-layout hotkeys. **Ctrl+S** saves the launcher edits for the next launch.
- **F6** opens the in-game overlay on supported builds. Use the arrow keys to select and change values, **Tab** to switch pages, and **Esc** to close. Use **Enter** to rebind, **Shift+Enter** to add a key, and **Delete** to clear a binding or return a vehicle override to its inherited binding. **Win+R** can also open the overlay on supported setups.
- Makita Launcher checks every source fork for compatibility with the **Mouse**, **Keys on foot**, and **Keys in vehicle** pages. Changes apply during play and save to `input.ini`. Rebuild an existing source fork to add the overlay and the launcher switches. The build log shows which patches the branch accepted.
- The full **Makita picture overlay** can change FSR 1 scaling, sharpening, and the FPS counter during play. Output resolution, upscaler, and render scale apply on the next launch. Frame generation can be toggled live when the game started with it. Its experimental built-in FSR 4 mode uses 1080p output. The launcher's picture settings share `quick.ini` with the engine. With the launcher focused, **F6** opens the corresponding settings view when the shortcut is enabled.
- In **Controls**, turn off **Use saved controls** to start with the engine's default bindings and mouse settings. On **Play**, turn off **In-game shortcut** to disable **F6** and **Win+R**. Both settings apply at the next launch on builds that support them.

## Saves

Every engine and fork you play from the launcher shares one save folder. **Saves** lists your story saves, player profile, and game settings with the game's own save names and dates.

- **Back up now** copies your saves to a dated backup. With **Back up before each play** on, the launcher also backs up before every start, skips repeats when nothing changed, and keeps the last 10 automatic backups. **Restore** first backs up the current saves, then puts the backup back. **Delete** removes a save after backing it up.
- **Saves from other forks** searches this PC for Victory forks run outside the launcher: a fork folder's `data` folder, Victory's default `%LOCALAPPDATA%\victory\data` (also inside Wine prefixes), and `data_dir` in a `victory.toml`. Use **Add a folder** for a fork kept elsewhere.
- **Bring in** copies a fork's saves into yours. **Send mine** copies yours to that fork. Both keep the newer copy of each save and back up the side they change first.

## Performance and warm-up

- **Settings → General** exposes the selected fork's supported window size limit, fit-to-display option, output resolution, and launch presets. On Linux, **Use Gamescope** enables a fullscreen session with relative mouse capture when Gamescope is installed.
- **Tune automatically** uses detected CPU threads, RAM and swap, GPU and VRAM, and display size when a fork uses the **Auto** preset. It can choose Safe Mode, cap the window and output sizes, and size the pipeline worker pool. Frame generation and ray tracing start off when the selected auto preset exposes those switches. Named presets, manual controls, saved in-game graphics choices, and per-engine settings files keep their precedence.
- **RAZDA4A XEN** can read launch presets from the repository. When the launcher has release-branch support, it also fetches the official presets and FidelityFX runtime from `main`. On a compatible source build, press **F6** and use **Tab** to reach **Graphics**. It shows the active PC FSR provider and saves live sharpening changes per fork. Frame generation switches live when the session has a FidelityFX swap chain. Otherwise an available generator can be enabled for the next launch. Supported FSR quality modes and experimental ray-traced lighting apply at the next launch. **F3** toggles the performance panel.
- On Linux, the launcher replaces two preset values at launch. With an AMD card, `VICTORY_CARD_AWAKE` is turned off. Outside Safe Mode, `VICTORY_THIN_THREADS` is raised to suit processors with many threads. Set either one in the engine's settings file to choose your own value.
- **Legacy Makita** offers hardware-based **Auto** tuning and a **Custom** mode with Safe Mode, ray tracing where supported, an FPS counter, experimental 60 FPS menus, pipeline preload, extra texture upload time, and mapped VRAM and card buffer controls. On Linux, its offline option uses a network namespace where supported.
- **Settings → Advanced** searches and edits Victory launch variables. Select a variable to see its launch value and choose **Inherit**, **Override**, or **Unset**. Save writes to the selected engine's settings file. Type a complete `VICTORY_` name to add a custom variable. Each fork has its own `settings-fork-….ini`. FidelityFX DLLs can be staged from source or build output, and `VICTORY_FIDELITYFX_DIR` can point to a local runtime.
- Each fork branch keeps its own shader cache through updates and rebuilds. When a newly added branch or copy has none, the shader warm-up starts from a copy of the cache of another fork whose repository has the same name.
- **Warm-up** checks the game files, prepares the Wine prefix on Linux, translates shaders, and builds recorded pipelines where supported. Run it manually or automatically before play. **Every known pipeline** builds the expanded set when available. **Redo everything** resets preparation markers after a driver update. You can open the cache folder or minimize the launcher during play while it keeps logging.

## Tweaks

**PC button prompts** use your primary on-foot keyboard and mouse bindings in the game's prompts. This tweak supports the Xbox Series **1.0.2.1** dump, requires Python 3.9 or newer, and downloads verified icon-pack tools when it builds a patch. Allow about 459 MiB of disk space. The patch uses a separate game-folder mirror and preserves the original files. Apply it again after changing the on-foot bindings shown in the artwork, or use **Revert to Xbox prompts** to switch back.

## Benchmarks, system information, and logs

- **Quick benchmark** checks the system, times the warm-up steps that are due, and stops after the first presented frame.
- **Gameplay recording** measures a 60-second session after a five-second countdown. Results include average FPS, 95th-percentile frame time, and detected stutters when frame timings are available. Both benchmark modes require a build with frame diagnostics. Launcher-managed forks use the branch's release profile and are marked without diagnostics.
- **Export report** writes a local `.log` with benchmark results, system information, and recognized errors. **System** shows hardware and driver details, including CPU threads, AVX2, RAM, swap or page file, GPU and VRAM, Resizable BAR, mesh shader and ray tracing capability, and PCIe or monitor details when available.
- **Log** shows launcher and game output and links to the logs folder. The full game log is `logs/last-run.log`. The latest source build log is `logs/fork-build.log`, which is also accessible from **Forks**.

## Updates and files

**Updates** shows the launcher version and available release notes. Signed-release builds check at startup and about every six hours. Choose **Install and restart** or enable automatic installation while the launcher is idle. Updates verify the signed manifest and the package checksum before installing. To update a source engine, rebuild its branch on **Forks**.

| Files | Location |
| --- | --- |
| Windows state | `%LOCALAPPDATA%\VIctory-7900XTX` |
| Linux state | `${XDG_DATA_HOME:-~/.local/share}/victory-7900xtx` |
| Linux caches | `${XDG_CACHE_HOME:-~/.cache}/victory-7900xtx` |
| Windows caches | `cache/` and `cache-<engine id>/` under the state directory |
| Managed engines | `forks/` under the state directory |
| Saves and shared settings | `data/` under the state directory, including `input.ini` and `quick.ini` |
| Save backups | `save-backups/` under the state directory |
| Launcher preferences and engine overrides | `launcher.ini` and `settings*.ini` in the state directory |

## Local development

Build with stable Rust. Use the Visual Studio C++ workload and Windows SDK on Windows, or an X11 or Wayland session and system OpenGL for the launcher window on Linux.

```sh
git clone https://github.com/makita-vi/makita-launcher.git
cd makita-launcher/launcher
cargo test --locked
cargo run --locked -- --page forks
cargo build --locked --release
```

The release build is written to `target/release/`. Set `XDG_DATA_HOME` and `XDG_CACHE_HOME` to temporary directories to try a separate setup on Linux.

Linux packages should place the x64 Windows SDK redistributable `d3dcompiler_47.dll` in `proton/` beside the launcher. For a local source build, place it in `runtime/` under the Linux state directory. Proton uses it to compile the shaders that draw the menu and HUD. [Windows SDK redistributable guidance](https://learn.microsoft.com/en-us/windows/win32/directx-sdk--august-2009)

| Launcher argument | Action |
| --- | --- |
| `--page <name>` | Open a page such as `play`, `forks`, `settings`, `advanced`, or `updates`. |
| `--engine <id>`, `--choose-dump`, `--play` | Select an installed engine, pick a game folder, or start playing. |
| `--warmup`, `--precompile` | Run warm-up or mark shader and pipeline preparation due again. |
| `--safe`, `--ray-tracing` | Start with the corresponding legacy Makita settings. |
| `--version`, `--detect`, `--presets`, `--saves` | Print the launcher version, detected hardware and settings, legacy RAZDA4A presets, or your saves and those found from other forks. |
| `--update-now` | Check and install a signed launcher update without opening a window. |
| `--public-key`, `--sign`, `--sha256` | Derive a release public key, sign a manifest, or hash a file. |

Cargo builds enable updates when `VICTORY_UPDATE_KEY` is supplied at compile time.

## Donate, credits, and license

**Donate** if you want to support the development `bc1qk85c3n42p3a7d540zqn54dz3spaa5ccd5rf0pm`

## Check out :)

- RAZDA4A XEN by crossducking provides the engine and launch profiles. [RAZDA4A XEN](https://github.com/crossducking/RAZDA4A-XEN)
- iconicpink-blue by neverresetbr provides the PC prompt artwork and tools. [iconicpink-blue](https://github.com/neverresetbr/iconicpink-blue)

Makita Launcher is distributed under GPL-3.0-or-later. Victory forks and the bundled Proton runtime have their own licenses. [Launcher license](launcher/LICENSE)
