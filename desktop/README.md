# FORGE Desktop UI

Python/PySide6 desktop frontend for the FORGE Rust master.

## Run

1. Install Python 3.10+.
2. Open a terminal in this `desktop` directory.
3. Install the dependency:

   ```bash
   python -m pip install -r requirements.txt
   ```

4. Start the interface:

   ```bash
   python main.py
   ```

5. Open **Settings**, select the compiled FORGE executable (`forge.exe` on Windows or `forge` on Linux), and save the path.
6. Select **Start master** in the top bar.

## Backend connection

The desktop UI launches the Rust master as a child process and communicates with its stdin/stdout command interface. It does not create a second worker/master network protocol.

- `list-json` returns a single-line JSON snapshot of registered compute nodes. The UI refreshes this snapshot every 3 seconds while the master is running.
- `sum-squares <limit> <chunk-size>` submits the currently supported distributed CPU workload.
- `list`, `help`, and `quit` remain available in the Terminal page.

The worker inventory includes the master's own compute node as well as remote workers. The UI uses the existing registration data and does not invent telemetry that the backend does not report.

## Current limitations

- AI Studio is a placeholder. The Rust CLI has a local AI inference client, but this desktop screen does not yet control model loading or inference.
- The Terminal page sends commands to the FORGE master console, not an unrestricted operating-system shell.
- The desktop app does not launch remote workers yet. Start workers separately with the Rust `forge worker` command.
- GPU adapter diagnostics exist, but distributed GPU task execution is not implemented.
