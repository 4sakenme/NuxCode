<div align="center">

<img src="assets/macstudio-dark.png" width="96" height="96" alt="NuxCode Logo" />

# NuxCode

### **Liquid Glass Multi-Language & iOS Simulator IDE for Linux**
*Pure Rust + Slint GPU-accelerated IDE — 120 FPS native desktop experience, universal code runner, MCP AI server, and optional Linux iOS SwiftUI Simulator.*

[![Built with Rust](https://img.shields.io/badge/Rust-Pure%20Native-orange?style=for-the-badge&logo=rust)](https://www.rust-lang.org/)
[![Slint UI](https://img.shields.io/badge/UI-Slint%20GPU%20120FPS-0EA5E9?style=for-the-badge)](https://slint.dev/)
[![Platform](https://img.shields.io/badge/Linux-Wayland%20%7C%20X11-10B981?style=for-the-badge&logo=linux)](#quick-install)
[![License: MIT](https://img.shields.io/badge/License-MIT-8B5CF6?style=for-the-badge)](LICENSE)

<br />

![NuxCode Live Demo](docs/media/nuxcode-demo.gif)

</div>

---

## ✨ Why NuxCode?

Most modern IDEs on Linux are Electron apps that burn 1–2 GB of RAM before you open a single file. **NuxCode** is built from the ground up in **Pure Rust + Slint** with real GPU-accelerated **macOS Liquid Glass** aesthetics, instant startup, and first-class support for both **any programming language** and **SwiftUI iOS development on Linux**.

### Key Features

- **🎨 macOS 27 Liquid Glass UI & Custom Syntax Themes**
  - **Daylight**, **Obsidian**, and **Midnight** themes with custom wallpaper support, frosted glass popovers, and a **Custom `#RRGGBB` HEX Syntax Color Picker**.
  - Unified **22-icon Liquid Glass vector icon set** across the Workspace File Tree, Open Tabs, and Breadcrumb Sibling Picker.
- **⚡ Universal Multi-Language Engine (Out of the Box)**
  - Fast data-driven syntax highlighting for **Swift, Python, C/C++, Rust, JavaScript/TypeScript, Go, Java/Kotlin, Lua/Luau, Bash/Fish/Zsh, JSON, YAML/TOML, Markdown, and Slint**.
  - **Universal Code Runner (`~/.config/macstudio/runners.json`)**: Press **`▶ Run`** to execute `.py`, `.cpp`, `.c`, `.rs`, `.ts`, `.js`, `.go`, `.java`, `.lua`, `.sh`, or standalone `.swift` immediately with live streaming stdout/stderr and interactive `stdin` support.
  - **Generic LSP & Live Diagnostics (`~/.config/macstudio/languages.json`)**: Autocomplete popup, inline grey ghost text (`Tab` to accept), and **Inline Error Lens** pills with one-click quick fixes.
- **⌨️ Native 120 FPS Editor with VS Code Shortcuts**
  - `Ctrl+S` Save, `Ctrl+Z` / `Ctrl+Shift+Z` Undo/Redo, `Ctrl+/` Toggle Comment, `Ctrl+D` Duplicate Line, `Alt+Up/Down` Move Line, `Ctrl+X/C` Cut/Copy Line, `Ctrl+Space` Autocomplete, and clickable Breadcrumb Sibling Picker.
- **📱 Optional iOS SwiftUI Build & Live iPhone Simulator on Linux**
  - Built-in integration with `xtool` + `agent-sim` for compiling SwiftUI iOS apps and interacting with a live iPhone Simulator (tap, swipe, home gesture, dark/light toggle) right inside the IDE.
  - **Smart Resource Saver**: Opening any non-iOS project (Python, C++, Rust, TS, etc.) automatically collapses the Simulator pane and stops the iOS VM to keep RAM/CPU ultra-light.
- **🤖 Built-in MCP Server (`nuxcode --mcp`)**
  - Connect **Antigravity** or **Claude Code** directly to NuxCode via Model Context Protocol (`list_project_files`, `read_file`, `write_file`, `xtool_build`, `sim_boot`, `sim_screenshot`, `sim_tap`, `get_swiftui_skill`).
- **🔒 Demo & Stream Privacy Masking**
  - Automatically masks Apple ID / email strings on the top bar and Account modal (`trinh*hc***02@gmail.com`) with an optional `👁 Show / Hide` toggle.

---

## 📸 Screenshots

| Daylight Multi-Language Workspace | Obsidian Dark + iOS SwiftUI Simulator |
| :---: | :---: |
| ![Daylight Workspace](docs/media/nuxcode-daylight.png) | ![Obsidian iOS Workspace](docs/media/nuxcode-obsidian-ios.png) |

| Welcome Start Screen | Custom HEX Syntax & MCP Settings |
| :---: | :---: |
| ![Welcome Screen](docs/media/nuxcode-welcome.png) | ![Settings Modal](docs/media/nuxcode-settings.png) |

---

## 🚀 Quick Install (Linux)

NuxCode works **out of the box** for Python, C/C++, Rust, TypeScript/JS, Go, Lua, and Shell — no iOS toolchain required.

```bash
git clone https://github.com/4sakenme/NuxCode.git
cd NuxCode
./install.sh
```

What `./install.sh` does:
1. Detects your distro (`Arch / CachyOS / Manjaro`, `Ubuntu / Debian`, or `Fedora`) and checks required build/runtime libraries (`git`, `pkg-config`, `fontconfig`, `libxkbcommon`, `wl-clipboard`, `cargo`).
2. If anything is missing, prompts for `sudo` to install only the missing packages.
3. Compiles the optimized release binary (`cargo build --release`) and installs:
   - `~/.local/bin/nuxcode`
   - `~/.local/share/applications/nuxcode.desktop` (appears directly in Rofi / Walker / GNOME / KDE launchers)

Launch NuxCode:
```bash
nuxcode                  # Open Welcome Screen
nuxcode /path/to/project # Open any folder directly
nuxcode --mcp            # Run as an MCP server for AI coding agents
```

---

## 📱 Optional: iOS SwiftUI Builds & Simulator on Linux

Want to build SwiftUI iOS apps and run an interactive iPhone Simulator directly on Linux? Install these two optional tools after installing NuxCode:

1. **[xtool](https://github.com/xtool-org/xtool)** — Cross-platform SwiftPM iOS builder & Apple ID signer:
   - Sign in via NuxCode's top-bar **Apple ID** button (`xtool auth login`).
   - Install the Darwin Swift SDK (`xtool sdk install <Xcode.xip>`).
2. **[agent-sim](https://github.com/4sakenme/NuxCode)** / iOS Simulator runtime:
   - Click **Boot** in the right-hand Simulator pane to set up or stream the live iPhone Simulator inside NuxCode.

> **Tip:** When working on Python, C++, Rust, JS/TS, or any non-iOS folder, NuxCode automatically hides the Simulator pane and stops the VM so the IDE stays lightweight.

---

## 🤝 Contributing — Join Us!

NuxCode is an open-source, community-driven native Linux IDE — **we are actively looking for contributors** who love Rust, Slint, Wayland/Hyprland, compilers, LSPs, or macOS/iOS tooling!

Great areas to contribute right now:
- 🔌 Full bidirectional JSON-RPC `stdio` LSP client (`hover`, `go-to-definition`, `codeAction`, `rename`)
- 🎨 Tree-sitter incremental syntax highlighting & folding
- 🐛 Integrated DAP debugger (LLDB / GDB / debugpy)
- 📦 Prebuilt AppImage, `.deb`, and AUR (`nuxcode-git`) packages
- 🧩 Plugin & custom theme marketplace

### How to contribute
1. Fork the repo & create your branch (`git checkout -b feat/your-feature`).
2. Run `cargo build --release` and test locally.
3. Open a Pull Request — we welcome first-time contributors, ideas, bug reports, and UI polish!

---

## 📄 License

Licensed under the [MIT License](LICENSE).
