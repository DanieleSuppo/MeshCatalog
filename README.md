# MeshCatalog

MeshCatalog is a local-first Windows desktop catalog for 3D-printing collections. Find a model by what it depicts, see what's inside a pack before opening it, and inspect a part in 3D without reorganizing your files.

> **Development status:** MeshCatalog is under active development and has not yet reached a stable release. This README describes the overall product vision, including features that may still be under implementation.

A single miniature can span dozens of files: supported and unsupported poses, bases, assembly parts and a creator's render. Multiply that by thousands of models, split the library between an SSD and Dropbox, and a filename search can return a page of `arm.stl` entries without showing which model they belong to. MeshCatalog indexes folders and archives as model packs while keeping every individual part searchable. The design scale is hundreds of gigabytes, not a requirement to keep that much data on the local disk.

## Exploring a collection

- **Browse packs or parts.** The default Models / Packs view groups related files into one card. Switch to Individual Files to find a particular base or plate. Use the Inspector to explore a pack without leaving the results.
- **Look inside a folder.** Smart Folder Preview combines one hero image with three thumbnails and a summary of the contents. Creator artwork takes priority, followed by embedded previews and representative geometry rather than small pins or screws. Move across a card to browse previews with Hover Scrub.
- **Search in Italian or English.** Free text and facet filters work together. Versioned bilingual dictionaries combine folder ancestry, filenames and file signals to infer print technology, category, theme, scale and support status. A search such as *pupazzetti fantasy* need not match a literal filename. Correct an individual tag inline; local BLAKE3 hashes and Dropbox content hashes keep overrides and previews associated across moves and renames.
- **Inspect geometry on demand.** Open a single interactive Three.js view in the Inspector or press **Space** for QuickLook. Studio lighting, wireframe, triangle counts and dimensions in millimetres help distinguish similar parts. Scrolling a card grid never requires loading a mesh.

### Files and previews

| Input | What the catalog uses |
| --- | --- |
| STL (binary or ASCII), OBJ, PLY, GLB | Mesh geometry, dimensions, thumbnails and interactive inspection |
| 3MF | Meshes, objects, plates and embedded previews, including Bambu Studio and OrcaSlicer `Metadata/plate_*.png` images |
| ZIP | Archive directory and member metadata; inspect packs without unpacking them into the library |
| Lychee LYS / LYT | Embedded scene previews where available and references to source meshes; no proprietary slicer SDK required |
| JPEG, PNG, WebP | Creator renders and cover images in folders or archives |
| STEP / STP and G-code | Basic catalog records and available text metadata, rather than full CAD or toolpath rendering |

## Architecture and privacy

A **Tauri v2** shell connects **React, TypeScript and Vite** to a **Rust** indexing engine. The background passes discover names and hierarchy first, then extract covers and archive metadata, and finally render missing previews off-screen with **wgpu**. Incremental scans avoid rehashing unchanged files. The virtualized 2D grid reads **SQLite FTS5** search results and cached **WebP** thumbnails. Three.js and React Three Fiber belong to the on-demand viewer, not to the catalog cards. Sub-16 ms scroll frames and sub-100 ms indexed searches are design targets, not hardware-independent benchmark results.

The library is a read-only source: no renames, moves, sidecars or extracted files in model folders. The catalog and thumbnail cache live under `%LOCALAPPDATA%\MeshCatalog`. Local browsing needs neither a MeshCatalog account nor a hosted search or classification service.

Dropbox is an optional data source, not a backend for local catalogs. On Windows, metadata checks on paths and ancestors guard against opening online-only files or enumerating placeholder directories. The connector design uses Dropbox OAuth with PKCE, incremental listings, thumbnail requests and HTTP ranges for remote ZIP/3MF directories and covers. **No bulk hydration** does not mean **no network traffic**: previews selected from Dropbox require data from Dropbox. Cloud 3D inspection requests confirmation; optional background rendering for remote STL files without artwork uses volatile memory, not a permanent local copy of the mesh.

The [product specification](docs/01-PRODUCT-SPEC.md) also describes longer-term work on duplicate management, slicer handoff, richer personal organization, deeper Lychee support and offline visual classification.

## Build and run from source

Use Windows 10/11 x64 for the desktop app. Install Git, Node.js LTS **22.12.0 or newer** with npm, stable Rust with the **MSVC** toolchain, Visual Studio C++ Build Tools (Desktop development with C++ and Windows SDK), and Microsoft Edge WebView2 Runtime. Clone to a local NTFS directory **outside** Dropbox or other synchronized folders to avoid file locks.

```powershell
git clone https://github.com/DanieleSuppo/MeshCatalog.git
cd MeshCatalog
npm ci
npm run tauri -- dev --target x86_64-pc-windows-msvc -- --locked
```

The repository's npm CLI starts Vite and the desktop shell together. To build the desktop executable instead, run:

```powershell
npm run tauri -- build --target x86_64-pc-windows-msvc --no-bundle -- --locked
```

This builds from source; it does not produce an installer. `npm run dev` alone serves the frontend, not the native filesystem or catalog commands.

## Personal Windows installer

With the prerequisites above and `npm ci` completed, run this from the repository root on the Windows host:

```powershell
powershell -NoProfile -File .\src-tauri\scripts\build-windows-release.ps1
```

Set `MESHCATALOG_DROPBOX_CLIENT_ID` in the process environment or in the repository's local `.env` (process wins). Use the public Dropbox App Key, **not** an App Secret or token. Rebuild after changing it. The installed app uses the compiled key, not a local configuration file.

The script prints the new NSIS setup path under `src-tauri\target\x86_64-pc-windows-msvc\release\bundle\nsis`. Close MeshCatalog first. Setup installs per user in `%LOCALAPPDATA%\Programs\MeshCatalog` and creates a Start menu shortcut. Internet is only needed by setup if WebView2 is missing. The local catalog works offline.

The separate `%LOCALAPPDATA%\MeshCatalog` directory, **including the Dropbox session**, remains after reinstalling or uninstalling. Follow the [personal host verification steps](specs/005-windows-installer/quickstart.md) before relying on the installer with an existing catalog. No public release is produced.

## Tests

From the repository root, Windows or WSL2 can run the frontend and portable Rust core checks. Install the Rust `rustfmt` and `clippy` components for the formatting and lint commands. On WSL2, install a C/C++ toolchain, `pkg-config` and the usual Rust build prerequisites. No Linux Tauri shell is required for the core tests.

```sh
npm ci
npm test
npm run build
cargo fmt --manifest-path src-tauri/Cargo.toml --all --check
cargo clippy --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-core --all-targets -- -D warnings
cargo test --locked --manifest-path src-tauri/Cargo.toml -p meshcatalog-core
```

For native Windows shell and workspace tests:

```powershell
cargo test --locked --manifest-path src-tauri/Cargo.toml --workspace --target x86_64-pc-windows-msvc
```

The milestone [validation guides](specs/) cover native WebView2, GPU and cloud-placeholder scenarios that portable tests cannot establish.

## Design documents and development process

The detailed specifications are in Italian. Start with the [product and format matrix](docs/01-PRODUCT-SPEC.md), then follow the area of interest:

- [Architecture and data model](docs/02-ARCHITECTURE.md): scanner, Windows guard, Dropbox and SQLite schema.
- [Taxonomy engine](docs/03-TAXONOMY-ENGINE.md): bilingual signals, scoring and persistent overrides.
- [UI, previews and IPC contracts](docs/04-UI-UX-AND-IPC.md): interactions and the frontend/backend boundary.
- [Implementation roadmap](docs/05-ROADMAP.md): milestones and native validation.
- [Project guide](AGENTS.md) and [constitution](.specify/memory/constitution.md): development workflow and architectural invariants.

MeshCatalog uses GitHub Spec Kit: specify → clarify → plan → tasks → analyze, then a separate implementation gate. The [milestone artifacts](specs/) preserve requirements, research, data models, contracts, task lists and validation evidence alongside the code.

## Licensing

MeshCatalog's original code and documentation are licensed under the [MIT License](LICENSE). Third-party materials retain their respective licenses; see the [third-party notice](THIRD-PARTY-NOTICES.md) for Spec Kit attribution.
