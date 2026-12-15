from __future__ import annotations

import json
import os
import re
import sys
from pathlib import Path

from PySide6.QtCore import Qt, QProcess, QTimer, Signal
from PySide6.QtGui import QFont, QAction
from PySide6.QtWidgets import (
    QApplication, QMainWindow, QWidget, QFrame, QLabel, QPushButton, QLineEdit,
    QVBoxLayout, QHBoxLayout, QGridLayout, QStackedWidget, QScrollArea,
    QPlainTextEdit, QDialog, QFormLayout, QSpinBox, QComboBox, QFileDialog,
    QMessageBox, QSizePolicy, QCheckBox, QTabWidget, QProgressBar
)

ROOT = Path(__file__).resolve().parent
APP_NAME = "FORGE"
BG = "#0b0f14"
SIDEBAR = "#101820"
PANEL = "#121c26"
PANEL_ALT = "#17232e"
BORDER = "#263746"
BORDER_SOFT = "#26313b"
TEXT = "#e8edf2"
MUTED = "#aab7c4"
SUBTLE = "#8493a3"
DIM = "#647586"
CYAN = "#00b8d9"
CYAN_BG = "#123044"
CYAN_BORDER = "#17617a"
GREEN = "#35c98a"
AMBER = "#d6a64b"
RED = "#e06c75"

QSS = f"""
* {{ font-family: Inter, 'Segoe UI', sans-serif; }}
QMainWindow, QWidget#root {{ background: {BG}; color: {TEXT}; }}
QWidget {{ color: {TEXT}; font-size: 13px; }}
QFrame#sidebar {{ background: {SIDEBAR}; border-right: 1px solid {BORDER_SOFT}; }}
QFrame#topbar {{ background: {BG}; border-bottom: 1px solid {BORDER_SOFT}; }}
QFrame#panel, QFrame#metric, QFrame#deviceCard, QFrame#subpanel {{
    background: {PANEL}; border: 1px solid {BORDER}; border-radius: 10px;
}}
QFrame#subpanel {{ background: {PANEL_ALT}; }}
QLabel#brand {{ font-size: 26px; font-weight: 800; letter-spacing: 1px; }}
QLabel#eyebrow {{ color: {SUBTLE}; font-size: 10px; font-weight: 700; letter-spacing: 1px; }}
QLabel#pageTitle {{ font-size: 29px; font-weight: 750; }}
QLabel#subtitle {{ color: {SUBTLE}; font-size: 13px; }}
QLabel#metricLabel {{ color: {SUBTLE}; font-size: 10px; font-weight: 700; letter-spacing: .6px; }}
QLabel#metricValue {{ font-size: 29px; font-weight: 750; }}
QLabel#muted {{ color: {SUBTLE}; }}
QLabel#dim {{ color: {DIM}; }}
QPushButton {{
    background: {PANEL_ALT}; color: {MUTED}; border: 1px solid {BORDER};
    border-radius: 7px; padding: 9px 13px; font-weight: 600;
}}
QPushButton:hover {{ background: #1d3040; color: {TEXT}; border-color: #35536a; }}
QPushButton:pressed {{ background: #0e2634; }}
QPushButton#primary {{ background: {CYAN_BG}; color: {TEXT}; border: 1px solid {CYAN_BORDER}; }}
QPushButton#primary:hover {{ background: #16435b; }}
QPushButton#nav {{
    text-align: left; padding: 11px 12px; background: transparent;
    border: 1px solid transparent; color: {MUTED}; min-height: 22px;
}}
QPushButton#nav:hover {{ background: #17232e; }}
QPushButton#nav[active="true"] {{
    background: {CYAN_BG}; color: {TEXT}; border: 1px solid {CYAN_BORDER};
}}
QPushButton#navIcon {{ text-align: center; padding: 8px; }}
QLineEdit, QPlainTextEdit, QSpinBox, QComboBox {{
    background: #0d141c; color: {TEXT}; border: 1px solid {BORDER};
    border-radius: 7px; padding: 8px;
    selection-background-color: {CYAN_BORDER};
}}
QLineEdit:focus, QPlainTextEdit:focus, QSpinBox:focus, QComboBox:focus {{
    border-color: {CYAN};
}}
QComboBox QAbstractItemView {{ background: {PANEL}; color: {TEXT}; selection-background-color: {CYAN_BG}; }}
QProgressBar {{ background: #0d141c; border: 1px solid {BORDER}; border-radius: 5px; height: 8px; text-align: center; }}
QProgressBar::chunk {{ background: {CYAN}; border-radius: 4px; }}
QTabWidget::pane {{ border: 1px solid {BORDER}; border-radius: 8px; top: -1px; }}
QTabBar::tab {{ background: {PANEL_ALT}; color: {MUTED}; padding: 8px 14px; border: 1px solid {BORDER}; border-bottom: 0; border-top-left-radius: 7px; border-top-right-radius: 7px; }}
QTabBar::tab:selected {{ background: {CYAN_BG}; color: {TEXT}; }}
QCheckBox {{ spacing: 8px; color: {MUTED}; }}
QCheckBox::indicator {{ width: 16px; height: 16px; }}
QScrollArea {{ border: none; background: transparent; }}
QScrollBar:vertical {{ background: transparent; width: 9px; margin: 2px; }}
QScrollBar::handle:vertical {{ background: #314353; border-radius: 4px; min-height: 24px; }}
QScrollBar::add-line:vertical, QScrollBar::sub-line:vertical {{ height: 0; }}
"""

def label(text="", object_name=None, color=None, size=None, bold=False, wrap=False):
    w = QLabel(text)
    if object_name:
        w.setObjectName(object_name)
    if color or size or bold:
        style = []
        if color: style.append(f"color:{color}")
        if size: style.append(f"font-size:{size}px")
        if bold: style.append("font-weight:700")
        w.setStyleSheet(";".join(style))
    w.setWordWrap(wrap)
    return w

def panel(title=None, subtitle=None, parent=None):
    f = QFrame(parent)
    f.setObjectName("panel")
    v = QVBoxLayout(f)
    v.setContentsMargins(20, 18, 20, 18)
    v.setSpacing(12)
    if title:
        v.addWidget(label(title.upper(), "eyebrow"))
    if subtitle:
        v.addWidget(label(subtitle, color=SUBTLE, wrap=True))
    return f, v

def metric_card(title, value="—", note="Awaiting backend data"):
    f = QFrame()
    f.setObjectName("metric")
    v = QVBoxLayout(f)
    v.setContentsMargins(18, 16, 18, 14)
    v.setSpacing(7)
    v.addWidget(label(title.upper(), "metricLabel"))
    val = label(value, "metricValue")
    v.addWidget(val)
    v.addWidget(label(note, color=CYAN if "await" in note.lower() else SUBTLE, size=11))
    f.value_label = val
    return f

def status_pill(text, tone="cyan"):
    colors = {"cyan": (CYAN, CYAN_BG), "green": (GREEN, "#123126"), "amber": (AMBER, "#302819"), "red": (RED, "#351b22")}
    fg, bg = colors.get(tone, colors["cyan"])
    w = QLabel(text.upper())
    w.setAlignment(Qt.AlignCenter)
    w.setStyleSheet(f"background:{bg};color:{fg};border-radius:12px;padding:5px 10px;font-size:10px;font-weight:700;")
    return w

class BackendBridge(QWidget):
    devices_changed = Signal(list)
    log_line = Signal(str)
    state_changed = Signal(str)
    task_finished = Signal(dict)

    def __init__(self, parent=None):
        super().__init__(parent)
        self.process = QProcess(self)
        self.process.setProcessChannelMode(QProcess.SeparateChannels)
        self.process.readyReadStandardOutput.connect(self._read_stdout)
        self.process.readyReadStandardError.connect(self._read_stderr)
        self.process.started.connect(self._on_started)
        self.process.finished.connect(self._finished)
        self.refresh_timer = QTimer(self)
        self.refresh_timer.setInterval(3000)
        self.refresh_timer.timeout.connect(self.refresh)
        self.devices = []
        self.buffer = ""
        self.connected = False
        self.executable = ""

    def set_executable(self, path):
        self.executable = path

    def start_master(self):
        if self.process.state() != QProcess.NotRunning:
            return
        program = self.executable.strip()
        if not program:
            self.state_changed.emit("Backend path not configured")
            return
        if not Path(program).exists() and not shutil_which(program):
            self.state_changed.emit("Backend executable not found")
            return
        self.process.setProgram(program)
        self.process.setArguments(["master"])
        self.process.start()
        if not self.process.waitForStarted(2500):
            self.state_changed.emit("Could not start Rust master")
            return
        self.connected = True
        QTimer.singleShot(1200, self.refresh)

    def _on_started(self):
        self.state_changed.emit("Master running")
        self.refresh_timer.start()
        QTimer.singleShot(800, self.refresh)

    def stop_master(self):
        self.refresh_timer.stop()
        if self.process.state() != QProcess.NotRunning:
            self.process.write(b"quit\n")
            if not self.process.waitForFinished(1500):
                self.process.terminate()
                if not self.process.waitForFinished(1500):
                    self.process.kill()
        self.connected = False
        self.devices = []
        self.devices_changed.emit([])
        self.state_changed.emit("Disconnected")

    def send(self, command):
        if self.process.state() == QProcess.Running:
            self.process.write((command.strip() + "\n").encode("utf-8"))

    def refresh(self):
        self.send("list-json")

    def run_sum_squares(self, limit, chunk):
        self.send(f"sum-squares {int(limit)} {int(chunk)}")

    def _read_stdout(self):
        data = bytes(self.process.readAllStandardOutput()).decode("utf-8", "replace")
        self.buffer += data
        lines = self.buffer.split("\n")
        self.buffer = lines.pop()  # keep any incomplete trailing line
        for line in lines:
            line = line.rstrip("\r")
            if line.startswith("FORGE_STATUS_JSON:"):
                try:
                    self.devices = json.loads(line.split(":", 1)[1])
                    self.devices_changed.emit(self.devices)
                except json.JSONDecodeError as exc:
                    self.log_line.emit(f"[UI] Could not parse worker status: {exc}")
            else:
                self.log_line.emit(line)
                if "FORGE COMPUTATION COMPLETE" in line:
                    self.task_finished.emit({"status": "Completed"})

    def _read_stderr(self):
        data = bytes(self.process.readAllStandardError()).decode("utf-8", "replace")
        for line in data.splitlines():
            if line.strip():
                self.log_line.emit("[stderr] " + line)

    def _finished(self, code, status):
        self.refresh_timer.stop()
        self.connected = False
        self.state_changed.emit(f"Master stopped (exit {code})")

def shutil_which(program):
    import shutil
    return shutil.which(program) is not None

class TaskDialog(QDialog):
    def __init__(self, parent=None):
        super().__init__(parent)
        self.setWindowTitle("New compute task")
        self.setMinimumWidth(360)
        layout = QVBoxLayout(self)
        layout.addWidget(label("SUM OF SQUARES", "eyebrow"))
        layout.addWidget(label("Configure a distributed math workload", color=SUBTLE))
        form = QFormLayout()
        self.limit = QSpinBox()
        self.limit.setRange(1, 2_000_000_000)
        self.limit.setValue(1_000_000)
        self.chunk = QSpinBox()
        self.chunk.setRange(1, 10_000_000)
        self.chunk.setValue(10_000)
        form.addRow("Limit", self.limit)
        form.addRow("Chunk size", self.chunk)
        layout.addLayout(form)
        row = QHBoxLayout()
        cancel = QPushButton("Cancel")
        run = QPushButton("Run task")
        run.setObjectName("primary")
        cancel.clicked.connect(self.reject)
        run.clicked.connect(self.accept)
        row.addStretch()
        row.addWidget(cancel)
        row.addWidget(run)
        layout.addLayout(row)

class PageBase(QWidget):
    def __init__(self, title, subtitle):
        super().__init__()
        self.title_text = title
        self.subtitle_text = subtitle
        self.outer = QVBoxLayout(self)
        self.outer.setContentsMargins(40, 28, 32, 24)
        self.outer.setSpacing(18)
        head = QHBoxLayout()
        titles = QVBoxLayout()
        titles.setSpacing(6)
        titles.addWidget(label("FORGE  /  CONTROL CENTER", "eyebrow"))
        titles.addWidget(label(title, "pageTitle"))
        titles.addWidget(label(subtitle, "subtitle"))
        head.addLayout(titles)
        head.addStretch()
        self.actions = QHBoxLayout()
        head.addLayout(self.actions)
        self.outer.addLayout(head)
        self.body = QVBoxLayout()
        self.body.setSpacing(16)
        self.outer.addLayout(self.body)
        self.outer.addStretch(1)

class OverviewPage(PageBase):
    def __init__(self):
        super().__init__("Overview", "Monitor your local compute network and workloads.")
        self.metrics = QHBoxLayout()
        self.metrics.setSpacing(14)
        self.device_metric = metric_card("Connected devices", "—", "Waiting for worker heartbeat")
        self.jobs_metric = metric_card("Active jobs", "0", "No workload data yet")
        self.compute_metric = metric_card("Compute utilization", "—", "Telemetry not available")
        for m in (self.device_metric, self.jobs_metric, self.compute_metric):
            self.metrics.addWidget(m)
        self.body.addLayout(self.metrics)
        f, v = panel("Cluster activity", "Your local cluster · A live view of the master node, worker pool and recent execution activity.")
        cards = QHBoxLayout()
        self.master_card = self._node_card("MASTER NODE", "Waiting for master", "LOCAL / PRIMARY", "Hardware profile unavailable", "CPU backend")
        self.worker_card = self._node_card("WORKER POOL", "No workers connected", "AWAITING HEARTBEAT", "Start workers to join the cluster", "LAN discovery · TCP")
        self.activity_card = self._activity_card()
        cards.addWidget(self.master_card)
        cards.addWidget(self.worker_card)
        cards.addWidget(self.activity_card, 1)
        v.addLayout(cards)
        self.body.addWidget(f)

    def _node_card(self, eyebrow, name, pill, line1, line2):
        f = QFrame()
        f.setObjectName("subpanel")
        v = QVBoxLayout(f)
        v.setContentsMargins(16, 14, 16, 14)
        v.setSpacing(9)
        v.addWidget(label(eyebrow, "eyebrow"))
        n = label(name, bold=True, size=18)
        v.addWidget(n)
        v.addWidget(status_pill(pill, "cyan" if "PRIMARY" in pill else "amber"))
        a = label(line1, color=MUTED, size=11)
        b = label(line2, color=SUBTLE, size=11)
        v.addWidget(a)
        v.addWidget(b)
        f.name_label, f.line1, f.line2 = n, a, b
        return f

    def _activity_card(self):
        f = QFrame()
        f.setObjectName("subpanel")
        v = QVBoxLayout(f)
        v.setContentsMargins(16, 14, 16, 14)
        v.addWidget(label("RECENT ACTIVITY", "eyebrow"))
        v.addWidget(label("No activity yet", bold=True, size=17))
        v.addWidget(label("Start the master and submit a calculation to see cluster activity here.", color=SUBTLE, wrap=True))
        return f

    def update_devices(self, devices):
        self.device_metric.value_label.setText(str(len(devices)))
        self.master_card.name_label.setText("Master node detected" if devices else "Waiting for master")
        if devices:
            master = next((d for d in devices if str(d.get("worker_id","")).startswith("master-")), devices[0])
            hw = master.get("hardware", {})
            self.master_card.line1.setText(f"{hw.get('cpu_model') or hw.get('device_model') or 'CPU unknown'} · {hw.get('logical_cores', '?')} logical cores")
            self.master_card.line2.setText(f"{hw.get('operating_system', 'OS unknown')} · CPU benchmark {master.get('benchmark_score', 0):,}/s")
            self.worker_card.name_label.setText(f"{max(0, len(devices)-1)} remote worker(s)")
        else:
            self.master_card.line1.setText("Hardware profile unavailable")
            self.master_card.line2.setText("Connect to the Rust master process")

class DevicesPage(PageBase):
    def __init__(self, on_discover, on_manual):
        super().__init__("Devices", "Registered compute nodes and their reported hardware profiles.")
        discover = QPushButton("Discover")
        discover.setObjectName("primary")
        add = QPushButton("+ Add device")
        discover.clicked.connect(on_discover)
        add.clicked.connect(on_manual)
        self.actions.addWidget(add)
        self.actions.addWidget(discover)
        self.metrics = QHBoxLayout()
        self.registered = metric_card("Registered devices", "0", "Master + workers")
        self.workers = metric_card("Available workers", "0", "Ready for CPU tasks")
        self.heartbeat = metric_card("Last heartbeat", "—", "Heartbeat interval: 5 seconds")
        for m in (self.registered, self.workers, self.heartbeat): self.metrics.addWidget(m)
        self.body.addLayout(self.metrics)
        f, v = panel("Device inventory", "Hardware details reported during worker registration.")
        self.list_layout = QVBoxLayout()
        self.list_layout.setSpacing(10)
        v.addLayout(self.list_layout)
        self.empty = label("No devices registered yet. Start the master and launch a worker on another device.", color=SUBTLE, wrap=True)
        self.list_layout.addWidget(self.empty)
        self.body.addWidget(f)

    def update_devices(self, devices):
        self.registered.value_label.setText(str(len(devices)))
        self.workers.value_label.setText(str(max(0, len(devices)-1)))
        self.heartbeat.value_label.setText("5 sec" if devices else "—")
        while self.list_layout.count():
            item = self.list_layout.takeAt(0)
            if item.widget(): item.widget().deleteLater()
        if not devices:
            self.list_layout.addWidget(label("No devices registered yet. Start the master and launch a worker on another device.", color=SUBTLE, wrap=True))
            return
        for d in devices:
            hw = d.get("hardware", {})
            card = QFrame(); card.setObjectName("deviceCard")
            h = QHBoxLayout(card); h.setContentsMargins(16,14,16,14)
            left = QVBoxLayout(); left.setSpacing(5)
            role = "MASTER NODE" if str(d.get("worker_id","")).startswith("master-") else "WORKER NODE"
            left.addWidget(label(role, "eyebrow"))
            left.addWidget(label(d.get("worker_name","Unnamed device"), bold=True, size=16))
            cpu = hw.get("cpu_model") or hw.get("device_model") or "CPU not reported"
            ram = hw.get("total_ram_mb")
            ram_text = f"{ram/1024:.1f} GB RAM" if ram else "RAM not reported"
            gpu = hw.get("gpu_vulkan") or hw.get("gpu_egl") or "GPU not reported"
            left.addWidget(label(f"{cpu}  ·  {hw.get('logical_cores','?')} logical cores  ·  {ram_text}", color=MUTED, size=11))
            left.addWidget(label(f"{hw.get('operating_system','Unknown OS')} / {hw.get('architecture','unknown')}  ·  {gpu}", color=SUBTLE, size=11, wrap=True))
            h.addLayout(left, 1)
            right = QVBoxLayout()
            right.addWidget(status_pill("MASTER" if role.startswith("MASTER") else "REGISTERED", "green"))
            right.addWidget(label(f"CPU score  {d.get('benchmark_score',0):,}", color=CYAN, size=11))
            h.addLayout(right)
            self.list_layout.addWidget(card)

class ComputePage(PageBase):
    def __init__(self):
        super().__init__("Compute", "Inspect detected resources and the current workload scheduler.")
        self.tabs = QTabWidget()
        available = QWidget(); av = QVBoxLayout(available); av.setContentsMargins(14,14,14,14)
        self.available_label = label("Waiting for device registration", color=SUBTLE)
        av.addWidget(self.available_label)
        detected = QWidget(); de = QVBoxLayout(detected); de.setContentsMargins(14,14,14,14)
        self.detected_label = label("Hardware diagnostics appear when workers register.", color=SUBTLE, wrap=True)
        de.addWidget(self.detected_label)
        self.tabs.addTab(available, "Available")
        self.tabs.addTab(detected, "Detected")
        self.body.addWidget(self.tabs)
        f, v = panel("Scheduler profile", "Current Rust backend uses CPU benchmark throughput × logical core count to weight chunk assignment.")
        self.scheduler_note = label("GPU and RAM-aware scheduling are not implemented in this backend version. GPU adapter diagnostics are separate from task execution.", color=AMBER, wrap=True)
        v.addWidget(self.scheduler_note)
        self.body.addWidget(f)

    def update_devices(self, devices):
        if not devices:
            self.available_label.setText("No compute nodes registered.")
            self.detected_label.setText("No hardware profiles received.")
            return
        lines, detected = [], []
        for d in devices:
            hw = d.get("hardware", {})
            lines.append(f"{d.get('worker_name','Worker')}  ·  CPU score {d.get('benchmark_score',0):,}  ·  {hw.get('logical_cores','?')} logical cores")
            detected.append(f"{d.get('worker_name','Worker')}\nCPU: {hw.get('cpu_model') or 'Unknown'}\nRAM: {hw.get('total_ram_mb') or 'Unknown'} MB total / {hw.get('available_ram_mb') or 'Unknown'} MB available\nGPU: {hw.get('gpu_vulkan') or hw.get('gpu_egl') or 'Not reported'}")
        self.available_label.setText("\n\n".join(lines))
        self.detected_label.setText("\n\n".join(detected))

class TasksPage(PageBase):
    def __init__(self, on_new_task):
        super().__init__("Tasks", "Submit and inspect distributed mathematical workloads.")
        b = QPushButton("+ New task"); b.setObjectName("primary"); b.clicked.connect(on_new_task)
        self.actions.addWidget(b)
        f, v = panel("Task queue", "The current Rust console exposes sum-of-squares as its distributed workload.")
        self.task_summary = label("No tasks submitted in this session.", color=SUBTLE)
        v.addWidget(self.task_summary)
        self.task_log = QPlainTextEdit()
        self.task_log.setReadOnly(True)
        self.task_log.setMaximumHeight(280)
        self.task_log.setPlaceholderText("Task execution results will appear here.")
        v.addWidget(self.task_log)
        self.body.addWidget(f)

    def append_log(self, line):
        if any(k in line for k in ("Task ", "COMPUTATION", "Total elapsed", "Sum of squares", "PERFORMANCE-AWARE")):
            self.task_log.appendPlainText(line)
            if "COMPUTATION COMPLETE" in line:
                self.task_summary.setText("Latest calculation completed.")

class AIStudioPage(PageBase):
    def __init__(self):
        super().__init__("AI Studio", "A reserved workspace for future AI workloads.")
        f, v = panel("AI workloads", "AI execution is not enabled in this Forge test build.")
        v.addWidget(status_pill("NOT ENABLED", "amber"))
        v.addWidget(label("This test run focuses on distributed mathematical workloads. AI model execution, model loading and GPU task dispatch are future work.", color=SUBTLE, wrap=True))
        self.body.addWidget(f)
        f2, v2 = panel("Future workspace")
        v2.addWidget(label("Text generation and image generation panels are visual placeholders only. They do not submit workloads.", color=SUBTLE, wrap=True))
        self.body.addWidget(f2)

class NetworkPage(PageBase):
    def __init__(self, on_refresh, on_manual):
        super().__init__("Network", "Master discovery, worker connectivity and transport diagnostics.")
        refresh = QPushButton("Refresh status"); refresh.clicked.connect(on_refresh)
        manual = QPushButton("Manual address"); manual.clicked.connect(on_manual)
        self.actions.addWidget(refresh); self.actions.addWidget(manual)
        f, v = panel("Cluster transport")
        grid = QGridLayout()
        details = [("Discovery","UDP / 7877"),("Registration","TCP / 7879"),("Task execution","TCP / 7878"),("Heartbeat","Every 5 seconds"),("Worker expiry","20 seconds"),("Payload","Newline-delimited JSON")]
        for i,(a,b) in enumerate(details):
            grid.addWidget(label(a.upper(), "eyebrow"), i//2*2, (i%2)*2)
            grid.addWidget(label(b, bold=True), i//2*2+1, (i%2)*2)
        v.addLayout(grid)
        self.body.addWidget(f)
        f2,v2=panel("Connection notes","Automatic discovery uses IPv4 UDP broadcast. If the network blocks broadcast, workers can use the manual master address.")
        v2.addWidget(label("Use only on a trusted local network. The current backend does not implement authentication or encryption.", color=AMBER, wrap=True))
        self.body.addWidget(f2)

class TerminalPage(PageBase):
    def __init__(self, send_command):
        super().__init__("Terminal", "Send supported commands to the running Rust master process.")
        self.actions.addWidget(status_pill("INTERACTIVE", "green"))
        f, v = panel("Master console")
        self.output = QPlainTextEdit()
        self.output.setReadOnly(True)
        self.output.setMinimumHeight(360)
        self.output.setStyleSheet("background:#080d12;color:#a8d8c0;border:1px solid #263746;border-radius:8px;font-family:Consolas,monospace;")
        v.addWidget(self.output)
        row=QHBoxLayout()
        self.command=QLineEdit(); self.command.setPlaceholderText("Type: list, help, sum-squares 1000000 10000")
        send=QPushButton("Send"); send.setObjectName("primary")
        send.clicked.connect(lambda: self._send(send_command))
        self.command.returnPressed.connect(lambda: self._send(send_command))
        row.addWidget(self.command,1); row.addWidget(send)
        v.addLayout(row)
        self.body.addWidget(f)

    def _send(self, callback):
        text=self.command.text().strip()
        if text:
            self.output.appendPlainText("> "+text)
            callback(text)
            self.command.clear()

    def append_line(self, line):
        self.output.appendPlainText(line)

class SettingsPage(PageBase):
    def __init__(self, current_path, save_path, toggle_autostart):
        super().__init__("Settings", "Configure the desktop interface and Rust backend connection.")
        f,v=panel("Backend connection","The desktop app controls the existing Rust master through its command-line interface.")
        row=QHBoxLayout()
        self.path=QLineEdit(current_path)
        browse=QPushButton("Browse")
        browse.clicked.connect(lambda: self._browse())
        row.addWidget(self.path,1); row.addWidget(browse)
        v.addWidget(label("FORGE EXECUTABLE", "eyebrow")); v.addLayout(row)
        save=QPushButton("Save path"); save.setObjectName("primary")
        save.clicked.connect(lambda: save_path(self.path.text().strip()))
        v.addWidget(save)
        self.body.addWidget(f)
        f2,v2=panel("Startup")
        self.autostart=QCheckBox("Start the Rust master automatically when the UI opens")
        self.autostart.toggled.connect(toggle_autostart)
        v2.addWidget(self.autostart)
        self.body.addWidget(f2)
        f3,v3=panel("Current backend capabilities")
        v3.addWidget(label("• CPU benchmark × logical cores for workload weighting\n• TCP worker registration and task execution\n• UDP LAN discovery\n• Worker heartbeat and timeout handling\n• Sum-of-squares distributed calculation\n• Vulkan adapter diagnostics (not distributed GPU execution)", color=MUTED, wrap=True))
        self.body.addWidget(f3)

    def _browse(self):
        path,_=QFileDialog.getOpenFileName(self,"Select Forge executable",str(Path.home()),"Executable (*.exe);;All files (*)")
        if path: self.path.setText(path)

class ForgeWindow(QMainWindow):
    def __init__(self):
        super().__init__()
        self.setWindowTitle("FORGE · Control Center")
        self.resize(1440, 900)
        self.setMinimumSize(1080, 700)
        self.settings_path = ROOT / "settings.json"
        self.settings = self._load_settings()
        self.bridge = BackendBridge(self)
        self.bridge.set_executable(self.settings.get("forge_executable",""))
        self.bridge.devices_changed.connect(self._update_devices)
        self.bridge.log_line.connect(self._on_log)
        self.bridge.state_changed.connect(self._set_connection)
        self.bridge.task_finished.connect(lambda _: self.tasks.task_summary.setText("Latest calculation completed."))

        root=QWidget(); root.setObjectName("root")
        main=QHBoxLayout(root); main.setContentsMargins(0,0,0,0); main.setSpacing(0)
        self.sidebar=QFrame(); self.sidebar.setObjectName("sidebar"); self.sidebar.setFixedWidth(224)
        self._build_sidebar()
        main.addWidget(self.sidebar)
        right=QWidget(); rv=QVBoxLayout(right); rv.setContentsMargins(0,0,0,0); rv.setSpacing(0)
        self.topbar=QFrame(); self.topbar.setObjectName("topbar"); self.topbar.setFixedHeight(56)
        self._build_topbar()
        rv.addWidget(self.topbar)
        self.stack=QStackedWidget()
        self.overview=OverviewPage()
        self.devices=DevicesPage(self._discover,self._manual_address)
        self.compute=ComputePage()
        self.tasks=TasksPage(self._new_task)
        self.ai=AIStudioPage()
        self.network=NetworkPage(self.bridge.refresh,self._manual_address)
        self.terminal=TerminalPage(self.bridge.send)
        self.settings_page=SettingsPage(self.settings.get("forge_executable",""),self._save_backend_path,self._set_autostart)
        self.pages={"Overview":self.overview,"Devices":self.devices,"Compute":self.compute,"Tasks":self.tasks,"AI Studio":self.ai,"Network":self.network,"Terminal":self.terminal,"Settings":self.settings_page}
        for page in self.pages.values(): self.stack.addWidget(page)
        rv.addWidget(self.stack,1)
        main.addWidget(right,1)
        self.setCentralWidget(root)
        self._set_page("Overview")
        self._set_connection("Disconnected")
        if self.settings.get("autostart") and self.bridge.executable:
            QTimer.singleShot(500,self.bridge.start_master)

    def _load_settings(self):
        try: return json.loads(self.settings_path.read_text("utf-8"))
        except Exception: return {"forge_executable": "", "autostart": False}

    def _save_settings(self):
        self.settings_path.write_text(json.dumps(self.settings,indent=2),"utf-8")

    def _save_backend_path(self,path):
        self.settings["forge_executable"]=path
        self.bridge.set_executable(path)
        self._save_settings()

    def _set_autostart(self,value):
        self.settings["autostart"]=bool(value); self._save_settings()

    def _build_sidebar(self):
        v=QVBoxLayout(self.sidebar); v.setContentsMargins(12,14,12,14); v.setSpacing(8)
        brand=QHBoxLayout()
        mark=QLabel("F"); mark.setAlignment(Qt.AlignCenter); mark.setFixedSize(38,38)
        mark.setStyleSheet(f"background:{CYAN_BG};color:{CYAN};border:1px solid {CYAN_BORDER};border-radius:9px;font-size:20px;font-weight:800;")
        brand.addWidget(mark); brand.addWidget(label("FORGE","brand")); brand.addStretch()
        v.addLayout(brand)
        v.addSpacing(18)
        v.addWidget(label("WORKSPACE","eyebrow"))
        self.new_task_btn=QPushButton("＋  New Task"); self.new_task_btn.setObjectName("primary"); self.new_task_btn.clicked.connect(self._new_task); v.addWidget(self.new_task_btn)
        self.nav_buttons={}
        navs=[("Overview","OV"),("Devices","DV"),("Compute","CP"),("Tasks","TK"),("AI Studio","AI"),("Network","NW"),("Terminal","⌘")]
        for name,icon in navs:
            b=QPushButton(f"{icon}     {name}"); b.setObjectName("nav"); b.setProperty("page",name); b.clicked.connect(lambda checked=False,n=name:self._set_page(n))
            v.addWidget(b); self.nav_buttons[name]=b
            if name=="AI Studio":
                v.addSpacing(10)
        v.addStretch(1)
        v.addWidget(label("PREFERENCES","eyebrow"))
        self.settings_btn=QPushButton("⚙     Settings"); self.settings_btn.setObjectName("nav"); self.settings_btn.clicked.connect(lambda:self._set_page("Settings")); v.addWidget(self.settings_btn)
        self.collapse_btn=QPushButton("‹     Collapse sidebar"); self.collapse_btn.clicked.connect(self._toggle_sidebar); v.addWidget(self.collapse_btn)

    def _build_topbar(self):
        h=QHBoxLayout(self.topbar); h.setContentsMargins(30,0,26,0)
        h.addWidget(label("FORGE  /  CONTROL CENTER","eyebrow"))
        h.addStretch()
        self.tab_labels=[]
        for name in ("Overview","Devices","Compute","AI Studio"):
            b=QPushButton(name); b.setMaximumHeight(32); b.clicked.connect(lambda checked=False,n=name:self._set_page(n)); h.addWidget(b); self.tab_labels.append(b)
        plus=QPushButton("+"); plus.setFixedWidth(34); plus.clicked.connect(self._new_task); h.addWidget(plus)
        h.addSpacing(20)
        self.connection_label=label("●  DISCONNECTED",color=AMBER,size=10,bold=True)
        h.addWidget(self.connection_label)
        self.start_btn=QPushButton("Start master"); self.start_btn.setObjectName("primary"); self.start_btn.clicked.connect(self.bridge.start_master); h.addWidget(self.start_btn)
        self.stop_btn=QPushButton("Stop"); self.stop_btn.clicked.connect(self.bridge.stop_master); h.addWidget(self.stop_btn)

    def _set_page(self,name):
        if name not in self.pages: return
        self.stack.setCurrentWidget(self.pages[name])
        for key,b in self.nav_buttons.items():
            b.setProperty("active", key==name)
            b.style().unpolish(b); b.style().polish(b)
        self.settings_btn.setProperty("active",name=="Settings")
        self.settings_btn.style().unpolish(self.settings_btn); self.settings_btn.style().polish(self.settings_btn)

    def _toggle_sidebar(self):
        collapsed=self.sidebar.width()>100
        self.sidebar.setFixedWidth(64 if collapsed else 224)
        self.new_task_btn.setText("＋" if collapsed else "＋  New Task")
        for name,b in self.nav_buttons.items():
            short={"Overview":"OV","Devices":"DV","Compute":"CP","Tasks":"TK","AI Studio":"AI","Network":"NW","Terminal":"⌘"}[name]
            b.setText(short if collapsed else f"{short}     {name}")
            b.setToolTip(name if collapsed else "")
        self.settings_btn.setText("⚙" if collapsed else "⚙     Settings")
        self.collapse_btn.setText("›" if collapsed else "‹     Collapse sidebar")

    def _set_connection(self,state):
        running=self.bridge.process.state()==QProcess.Running
        color=GREEN if running else AMBER
        self.connection_label.setText("●  "+state.upper())
        self.connection_label.setStyleSheet(f"color:{color};font-size:10px;font-weight:700;")
        self.start_btn.setEnabled(not running)
        self.stop_btn.setEnabled(running)

    def _update_devices(self,devices):
        self.overview.update_devices(devices)
        self.devices.update_devices(devices)
        self.compute.update_devices(devices)

    def _on_log(self,line):
        self.terminal.append_line(line)
        self.tasks.append_log(line)

    def _new_task(self):
        if self.bridge.process.state()!=QProcess.Running:
            QMessageBox.warning(self,"Master not running","Start the Rust master before submitting a task.")
            return
        dlg=TaskDialog(self)
        if dlg.exec()==QDialog.Accepted:
            self.tasks.task_summary.setText(f"Running sum-of-squares: 1 → {dlg.limit.value():,}")
            self.bridge.run_sum_squares(dlg.limit.value(),dlg.chunk.value())
            self._set_page("Tasks")

    def _discover(self):
        if self.bridge.process.state()==QProcess.Running: self.bridge.refresh()
        else: QMessageBox.information(self,"Master not running","Start the Rust master first. Workers discover it over the local network.")

    def _manual_address(self):
        QMessageBox.information(self,"Manual worker connection","The current Rust worker accepts a master address when launched: forge worker 0.0.0.0:7878 <master-ip>:7879 <worker-ip>:7878. This desktop UI does not launch remote workers yet.")

    def closeEvent(self,event):
        if self.bridge.process.state()!=QProcess.NotRunning:
            self.bridge.stop_master()
        event.accept()

def main():
    app=QApplication(sys.argv)
    app.setStyle("Fusion")
    app.setStyleSheet(QSS)
    app.setFont(QFont("Inter",10))
    window=ForgeWindow()
    window.show()
    sys.exit(app.exec())

if __name__=="__main__":
    main()
