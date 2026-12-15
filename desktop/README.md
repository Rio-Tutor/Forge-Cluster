# FORGE Desktop UI

Python/PySide6 desktop frontend based on the FORGE Figma desktop screens.

## Run
1. Install Python 3.10+.
2. Open a terminal in `desktop`.
3. Run `py -m pip install -r requirements.txt`.
4. Run `py main.py`.
5. Open Settings and select the compiled Rust `forge.exe` (or `forge` binary).
6. Start master from the top bar.

The UI controls the existing Rust master process through its stdin/stdout CLI. It does not introduce a new network protocol between workers and master.

## Current integration boundary
The Rust backend needs the small `list-json` command patch included in `../backend/patches/network-list-json.patch`. The UI uses this command to refresh structured worker details. Task submission uses the existing `sum-squares <limit> <chunk-size>` command.

This is an initial desktop implementation. It includes navigation, collapsed sidebar, device inventory, compute diagnostics, task submission, terminal output, network details, settings, and an AI Studio placeholder. AI workloads are intentionally disabled in this test build.
