"""PaperOrchestra Studio - a desktop GUI for google-research/paper-orchestra.

Two modes, one executable:
  * GUI mode (default): native window (pywebview / Edge WebView2) with an HTML UI.
  * Pipeline mode (`--pipeline <cli args>`): runs the upstream paper_writing_cli in
    this process. The GUI launches itself in this mode as a child process so the
    long-running pipeline never blocks the UI and can be cancelled cleanly.
"""

import base64
import ctypes
import ctypes.wintypes as wt
import datetime as dt
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import uuid
import zipfile

APP_NAME = "PaperOrchestra Studio"
APP_VERSION = "1.0.0"
FROZEN = getattr(sys, "frozen", False)
HERE = os.path.dirname(os.path.abspath(__file__))

if FROZEN:
    BUNDLE = sys._MEIPASS  # type: ignore[attr-defined]
    PIPELINE_ROOT = os.path.join(BUNDLE, "pipeline")
    UI_DIR = os.path.join(BUNDLE, "ui")
else:
    PIPELINE_ROOT = os.path.normpath(os.path.join(HERE, "..", "..", "..", "upstream"))
    UI_DIR = os.path.join(HERE, "ui")

TEMPLATES_DIR = os.path.join(PIPELINE_ROOT, "templates")
EXAMPLES_DIR = os.path.join(PIPELINE_ROOT, "frontend", "examples")
APPDATA_DIR = os.path.join(os.environ.get("APPDATA", os.path.expanduser("~")), "PaperOrchestra")
SETTINGS_PATH = os.path.join(APPDATA_DIR, "settings.json")
STAGING_DIR = os.path.join(APPDATA_DIR, "staging")
IMAGE_EXT = (".png", ".jpg", ".jpeg", ".pdf")
SECRET_KEYS = ("GEMINI_API_KEY", "OPENAI_API_KEY", "SEMANTIC_SCHOLAR_API_KEY")
PLAIN_ENV_KEYS = ("VERTEX_AI_PROJECT", "VERTEX_AI_LOCATION")


# ---------------------------------------------------------------------------
# Pipeline (child process) mode
# ---------------------------------------------------------------------------
def run_pipeline_mode(argv):
    for stream in ("stdout", "stderr"):
        s = getattr(sys, stream)
        if s is not None:
            try:
                s.reconfigure(encoding="utf-8", errors="replace", line_buffering=True)
            except Exception:
                pass
    os.environ.setdefault("MPLBACKEND", "Agg")
    sys.path.insert(0, PIPELINE_ROOT)
    os.chdir(PIPELINE_ROOT if not FROZEN else os.path.expanduser("~"))
    import paper_writing_cli  # noqa: E402  (upstream module)

    sys.argv = ["paper_writing_cli.py"] + argv
    paper_writing_cli.main()


# ---------------------------------------------------------------------------
# Windows helpers
# ---------------------------------------------------------------------------
class _DataBlob(ctypes.Structure):
    _fields_ = [("cbData", wt.DWORD), ("pbData", ctypes.POINTER(ctypes.c_char))]


def _blob(data: bytes):
    buf = ctypes.create_string_buffer(data, len(data))
    return _DataBlob(len(data), ctypes.cast(buf, ctypes.POINTER(ctypes.c_char))), buf


def dpapi_encrypt(text: str) -> str:
    """Encrypt with Windows DPAPI (bound to the current Windows user)."""
    if not text:
        return ""
    try:
        blob_in, _keep = _blob(text.encode("utf-8"))
        blob_out = _DataBlob()
        if ctypes.windll.crypt32.CryptProtectData(
            ctypes.byref(blob_in), None, None, None, None, 0, ctypes.byref(blob_out)
        ):
            raw = ctypes.string_at(blob_out.pbData, blob_out.cbData)
            ctypes.windll.kernel32.LocalFree(blob_out.pbData)
            return "dpapi:" + base64.b64encode(raw).decode()
    except Exception:
        pass
    return "plain:" + text


def dpapi_decrypt(value: str) -> str:
    if not value:
        return ""
    if value.startswith("plain:"):
        return value[6:]
    if not value.startswith("dpapi:"):
        return value
    try:
        blob_in, _keep = _blob(base64.b64decode(value[6:]))
        blob_out = _DataBlob()
        if ctypes.windll.crypt32.CryptUnprotectData(
            ctypes.byref(blob_in), None, None, None, None, 0, ctypes.byref(blob_out)
        ):
            raw = ctypes.string_at(blob_out.pbData, blob_out.cbData)
            ctypes.windll.kernel32.LocalFree(blob_out.pbData)
            return raw.decode("utf-8")
    except Exception:
        pass
    return ""


def documents_dir() -> str:
    try:
        buf = ctypes.create_unicode_buffer(wt.MAX_PATH)
        if ctypes.windll.shell32.SHGetFolderPathW(None, 5, None, 0, buf) == 0:
            return buf.value
    except Exception:
        pass
    return os.path.join(os.path.expanduser("~"), "Documents")


def find_latex_bin(custom_dir: str = "") -> str:
    """Return directory holding pdflatex+bibtex, or '' if not found."""
    candidates = []
    if custom_dir:
        candidates.append(custom_dir)
    found = shutil.which("pdflatex")
    if found and shutil.which("bibtex"):
        return os.path.dirname(found)
    local = os.environ.get("LOCALAPPDATA", "")
    pf = os.environ.get("ProgramFiles", r"C:\Program Files")
    candidates += [
        os.path.join(local, "Programs", "MiKTeX", "miktex", "bin", "x64"),
        os.path.join(pf, "MiKTeX", "miktex", "bin", "x64"),
    ]
    for root in (r"C:\texlive", os.path.join(local, "texlive")):
        if os.path.isdir(root):
            for year in sorted(os.listdir(root), reverse=True):
                for arch in ("windows", "win64", "win32"):
                    candidates.append(os.path.join(root, year, "bin", arch))
    for c in candidates:
        if c and os.path.isfile(os.path.join(c, "pdflatex.exe")) and os.path.isfile(
            os.path.join(c, "bibtex.exe")
        ):
            return c
    return ""


def open_with_shell(path: str):
    if path and os.path.exists(path):
        os.startfile(path)  # type: ignore[attr-defined]
        return True
    return False


def file_to_data_url(path: str, max_px: int = 360) -> str:
    """Thumbnail any image or the first page of a PDF as a PNG data URL."""
    try:
        import pymupdf

        if path.lower().endswith(".pdf"):
            doc = pymupdf.open(path)
            page = doc[0]
            zoom = max_px / max(page.rect.width, page.rect.height)
            pix = page.get_pixmap(matrix=pymupdf.Matrix(zoom, zoom))
        else:
            pix = pymupdf.Pixmap(path)
            if pix.alpha:
                pix = pymupdf.Pixmap(pix, 0)
            if max(pix.width, pix.height) > max_px:
                scale = max(pix.width, pix.height) / max_px
                n = int(scale).bit_length() - 1
                if n >= 1:
                    pix.shrink(n)
        return "data:image/png;base64," + base64.b64encode(pix.tobytes("png")).decode()
    except Exception:
        try:
            ext = os.path.splitext(path)[1].lower().lstrip(".")
            mime = "jpeg" if ext in ("jpg", "jpeg") else ext
            with open(path, "rb") as f:
                return f"data:image/{mime};base64," + base64.b64encode(f.read()).decode()
        except Exception:
            return ""


def safe_filename(name: str) -> str:
    base, ext = os.path.splitext(os.path.basename(name))
    base = re.sub(r"[^A-Za-z0-9_\-]+", "_", base).strip("_") or "figure"
    return base + ext.lower()


# ---------------------------------------------------------------------------
# Run tracking
# ---------------------------------------------------------------------------
STAGES = ["outline", "literature", "plotting", "writing", "refinement"]


class PipelineRun:
    def __init__(self, run_dir, config, cmd, env, secrets=()):
        self.id = uuid.uuid4().hex[:8]
        self.secrets = [x for x in secrets if x and len(x) >= 6]
        self.hint = ""
        self.run_dir = run_dir
        self.config = config
        self.lines = []  # list of (stage, text)
        self.stage = {s: "pending" for s in STAGES}
        if not config.get("use_plotting"):
            self.stage["plotting"] = "skipped"
        self.stage["outline"] = "active"
        self.current = "outline"
        self.retries = 0
        self.started = time.time()
        self.ended = None
        self.exit_code = None
        self.cancelled = False
        self.lock = threading.Lock()
        flags = 0x08000000 | 0x00000200  # CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP
        self.proc = subprocess.Popen(
            cmd,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            stdin=subprocess.DEVNULL,
            cwd=run_dir,
            env=env,
            creationflags=flags,
        )
        self._log = open(os.path.join(run_dir, "pipeline.log"), "a", encoding="utf-8")
        self.write_meta("running")
        threading.Thread(target=self._reader, daemon=True).start()

    # -- persistence -------------------------------------------------------
    def write_meta(self, status):
        meta = {
            "app_version": APP_VERSION,
            "title": self.config.get("title", ""),
            "status": status,
            "started": self.started,
            "ended": self.ended,
            "exit_code": self.exit_code,
            "config": {k: v for k, v in self.config.items() if k not in ("idea", "log", "figures")},
        }
        with open(os.path.join(self.run_dir, "gui_run.json"), "w", encoding="utf-8") as f:
            json.dump(meta, f, indent=2)

    # -- log parsing -------------------------------------------------------
    def _advance(self, new_stage):
        for s in STAGES[: STAGES.index(new_stage)]:
            if self.stage[s] in ("pending", "active") and s != "plotting":
                self.stage[s] = "done"
        if new_stage in ("writing", "refinement") and self.stage["plotting"] == "active":
            self.stage["plotting"] = "done"
        if new_stage in ("writing", "refinement") and self.stage["plotting"] == "pending":
            self.stage["plotting"] = "done"
        self.stage[new_stage] = "active"
        self.current = new_stage

    def _classify(self, line):
        s = line.strip()
        if "Starting Fast Hybrid Literature Agent" in line:
            self._advance("literature")
        elif "[DEBUG] Starting run_plotting_agent" in line:
            if self.stage["outline"] == "active":
                self.stage["outline"] = "done"
            self.stage["plotting"] = "active"
            return "plotting"
        elif "[DEBUG] Finished run_plotting_agent" in line:
            self.stage["plotting"] = "done"
            return "plotting"
        elif "Agent SectionWritingAgent starting" in line:
            self._advance("writing")
        elif "=== Initial Baseline Review ===" in line or "Starting dedicated formatting loop" in line:
            if self.current != "refinement":
                self._advance("refinement")
        elif re.search(r"\[Try \d+/\d+\] EXCEPTION", line):
            self.retries += 1
        elif s == "Try again now...":
            self.stage = {k: ("skipped" if v == "skipped" else "pending") for k, v in self.stage.items()}
            self.stage["outline"] = "active"
            self.current = "outline"
        if self.config.get("use_plotting") and (
            "Processing figure:" in line
            or "Figure processing complete" in line
            or "Saved figures/" in line
            or (s.startswith("[") and not s.startswith("[DEBUG]") and not s.startswith("[Try"))
        ):
            return "plotting"
        return self.current

    def _reader(self):
        stream = self.proc.stdout
        for raw in iter(stream.readline, b""):
            text = raw.decode("utf-8", errors="replace").rstrip("\r\n")
            for sec in self.secrets:
                text = text.replace(sec, sec[:4] + "…" + "*" * 6)
            with self.lock:
                self._detect_hint(text)
                tag = self._classify(text)
                self.lines.append((tag, text))
            try:
                self._log.write(text + "\n")
                self._log.flush()
            except Exception:
                pass
        self.proc.wait()
        with self.lock:
            self.exit_code = self.proc.returncode
            self.ended = time.time()
            ok = self.succeeded()
            if ok:
                self.stage = {k: ("skipped" if v == "skipped" else "done") for k, v in self.stage.items()}
            else:
                for k, v in self.stage.items():
                    if v == "active":
                        self.stage[k] = "cancelled" if self.cancelled else "error"
        try:
            self._log.close()
        except Exception:
            pass
        status = "done" if ok else ("cancelled" if self.cancelled else "failed")
        self.write_meta(status)
        try:
            import winsound

            winsound.MessageBeep(winsound.MB_ICONASTERISK if ok else winsound.MB_ICONHAND)
        except Exception:
            pass

    HINTS = [
        (r"API key not valid|API_KEY_INVALID|Incorrect API key", "Your API key was rejected. Check it in Settings."),
        (r"RESOURCE_EXHAUSTED|\b429\b|quota exceeded|rate limit", "The model provider is rate-limiting you or your quota is used up. Wait a bit or check billing."),
        (r"PERMISSION_DENIED|\b403\b", "The API key or project doesn't have access to this model. Try another model in Compose."),
        (r"is not found for API version|model_not_found|models/\S+ is not found", "That model name was not found. Pick another model in Compose."),
        (r"must be set to use (Gemini|OpenAI) models", "No key configured for the chosen model provider. Add it in Settings."),
        (r"No PDF file produced|PDF Generation Failed|failed to produce final PDF", "LaTeX compilation failed. Make sure MiKTeX/TeX Live is installed and allowed to install missing packages."),
        (r"getaddrinfo failed|Max retries exceeded|ConnectError", "Network problem: the app could not reach the model or Semantic Scholar API."),
    ]

    def _detect_hint(self, text):
        for pat, msg in self.HINTS:
            if re.search(pat, text, re.I):
                self.hint = msg
                return

    def succeeded(self):
        return self.exit_code == 0 and os.path.exists(os.path.join(self.run_dir, "final_paper.pdf"))

    @property
    def running(self):
        return self.exit_code is None

    def cancel(self):
        self.cancelled = True
        subprocess.run(
            ["taskkill", "/PID", str(self.proc.pid), "/T", "/F"],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            creationflags=0x08000000,
        )


# ---------------------------------------------------------------------------
# JS API
# ---------------------------------------------------------------------------
DEFAULT_SETTINGS = {
    "GEMINI_API_KEY": "",
    "OPENAI_API_KEY": "",
    "SEMANTIC_SCHOLAR_API_KEY": "",
    "VERTEX_AI_PROJECT": "",
    "VERTEX_AI_LOCATION": "",
    "output_root": "",
    "latex_bin_dir": "",
    "theme": "dark",
    "writer_model": "gemini-3.1-pro-preview",
    "reflection_model": "gemini-3.1-pro-preview",
    "plotting_model": "gemini-3.1-pro-preview",
    "image_model": "gemini-3-pro-image-preview",
    "template": "cvpr2025",
    "use_plotting": True,
    "critic_rounds": 3,
}


class Api:
    def __init__(self):
        self._window = None
        self._run = None
        os.makedirs(APPDATA_DIR, exist_ok=True)
        os.makedirs(STAGING_DIR, exist_ok=True)

    # -- settings ----------------------------------------------------------
    def _load_settings(self):
        data = dict(DEFAULT_SETTINGS)
        try:
            with open(SETTINGS_PATH, "r", encoding="utf-8") as f:
                stored = json.load(f)
            data.update(stored)
        except Exception:
            pass
        for k in SECRET_KEYS:
            data[k] = dpapi_decrypt(data.get(k, ""))
        if not data.get("output_root"):
            data["output_root"] = os.path.join(documents_dir(), "PaperOrchestra")
        return data

    def get_settings(self):
        return self._load_settings()

    def save_settings(self, new):
        data = self._load_settings()
        for k in DEFAULT_SETTINGS:
            if k in new:
                data[k] = new[k]
        stored = dict(data)
        for k in SECRET_KEYS:
            stored[k] = dpapi_encrypt((stored.get(k) or "").strip())
        os.makedirs(APPDATA_DIR, exist_ok=True)
        with open(SETTINGS_PATH, "w", encoding="utf-8") as f:
            json.dump(stored, f, indent=2)
        return {"ok": True}

    def get_environment(self):
        s = self._load_settings()
        latex = find_latex_bin(s.get("latex_bin_dir", ""))
        templates = []
        if os.path.isdir(TEMPLATES_DIR):
            templates = sorted(
                d for d in os.listdir(TEMPLATES_DIR) if os.path.isdir(os.path.join(TEMPLATES_DIR, d))
            )
        has_llm = bool(
            s.get("GEMINI_API_KEY") or s.get("OPENAI_API_KEY")
            or (s.get("VERTEX_AI_PROJECT") and s.get("VERTEX_AI_LOCATION"))
        )
        active = None
        if self._run is not None and self._run.running:
            active = self._run.run_dir
        return {
            "version": APP_VERSION,
            "latex_dir": latex,
            "templates": templates,
            "has_llm_key": has_llm,
            "has_s2_key": bool(s.get("SEMANTIC_SCHOLAR_API_KEY")),
            "active_run": active,
        }

    # -- dialogs -----------------------------------------------------------
    def browse_folder(self, initial=""):
        import webview

        res = self._window.create_file_dialog(
            webview.FileDialog.FOLDER, directory=initial if initial and os.path.isdir(initial) else ""
        )
        return res[0] if res else ""

    def import_text_file(self):
        import webview

        res = self._window.create_file_dialog(
            webview.FileDialog.OPEN,
            file_types=("Text documents (*.md;*.txt;*.tex)", "All files (*.*)"),
        )
        if not res:
            return None
        with open(res[0], "r", encoding="utf-8", errors="replace") as f:
            return {"name": os.path.basename(res[0]), "text": f.read()}

    def pick_figures(self):
        import webview

        res = self._window.create_file_dialog(
            webview.FileDialog.OPEN,
            allow_multiple=True,
            file_types=("Figures (*.png;*.jpg;*.jpeg;*.pdf)",),
        )
        out = []
        for p in res or []:
            if p.lower().endswith(IMAGE_EXT):
                out.append(self._stage_figure_from_path(p))
        return out

    def add_figure_data(self, name, b64):
        """Called for drag & dropped files (content sent from the browser)."""
        if not name.lower().endswith(IMAGE_EXT):
            return None
        dest = os.path.join(STAGING_DIR, uuid.uuid4().hex[:6] + "_" + safe_filename(name))
        with open(dest, "wb") as f:
            f.write(base64.b64decode(b64.split(",", 1)[-1]))
        return {"path": dest, "name": safe_filename(name), "thumb": file_to_data_url(dest), "caption": ""}

    def restore_figure(self, path):
        if path and os.path.isfile(path) and path.lower().endswith(IMAGE_EXT):
            return self._stage_figure_from_path(path)
        return None

    def _stage_figure_from_path(self, p):
        return {"path": p, "name": safe_filename(p), "thumb": file_to_data_url(p), "caption": ""}

    def load_example(self):
        path = os.path.join(EXAMPLES_DIR, "cvpr_example.json")
        with open(path, "r", encoding="utf-8") as f:
            ex = json.load(f)
        figs = []
        if ex.get("figure_path"):
            fp = os.path.join(EXAMPLES_DIR, ex["figure_path"])
            if os.path.exists(fp):
                fig = self._stage_figure_from_path(fp)
                fig["caption"] = ex.get("figure_caption", "")
                figs.append(fig)
        return {"idea": ex.get("idea", ""), "log": ex.get("log", ""), "figures": figs, "template": "cvpr2025"}

    # -- running -----------------------------------------------------------
    def start_run(self, cfg):
        if self._run is not None and self._run.running:
            return {"ok": False, "error": "A paper is already being written. Cancel it first."}
        s = self._load_settings()
        idea = (cfg.get("idea") or "").strip()
        log = (cfg.get("log") or "").strip()
        if not idea or not log:
            return {"ok": False, "error": "Both the research idea and the experimental log are required."}
        if not (s.get("GEMINI_API_KEY") or s.get("OPENAI_API_KEY") or (s.get("VERTEX_AI_PROJECT") and s.get("VERTEX_AI_LOCATION"))):
            return {"ok": False, "error": "Add a Gemini or OpenAI API key in Settings first.", "goto": "settings"}

        template = cfg.get("template") or "cvpr2025"
        template_dir = cfg.get("custom_template_dir") or os.path.join(TEMPLATES_DIR, template)
        for need in ("template.tex", "guidelines.md"):
            if not os.path.exists(os.path.join(template_dir, need)):
                return {"ok": False, "error": f"Template folder is missing {need}: {template_dir}"}

        root = cfg.get("output_root") or s["output_root"]
        stamp = dt.datetime.now().strftime("%Y%m%d_%H%M%S")
        slug = re.sub(r"[^A-Za-z0-9]+", "-", (cfg.get("title") or "paper")).strip("-")[:40] or "paper"
        run_dir = os.path.join(root, f"{stamp}_{slug}")
        materials = os.path.join(run_dir, "raw_materials")
        figdir = os.path.join(materials, "figures")
        os.makedirs(figdir, exist_ok=True)
        with open(os.path.join(materials, "idea_sparse.md"), "w", encoding="utf-8") as f:
            f.write(idea)
        with open(os.path.join(materials, "experimental_log.md"), "w", encoding="utf-8") as f:
            f.write(log)
        info = []
        for fig in cfg.get("figures") or []:
            name = safe_filename(fig.get("name") or fig["path"])
            base, ext = os.path.splitext(name)
            n = 1
            while os.path.exists(os.path.join(figdir, name)):
                name = f"{base}_{n}{ext}"
                n += 1
            shutil.copy(fig["path"], os.path.join(figdir, name))
            info.append({"name": name, "caption": fig.get("caption", "")})
        with open(os.path.join(figdir, "info.json"), "w", encoding="utf-8") as f:
            json.dump(info, f, indent=2, ensure_ascii=False)

        use_plotting = bool(cfg.get("use_plotting"))
        writer = cfg.get("writer_model") or s["writer_model"]
        args = [
            "--raw_materials_dir", materials,
            "--output_dir", run_dir,
            "--latex_template_dir", template_dir,
            "--idea_filename", "idea_sparse.md",
            "--experimental_log_filename", "experimental_log.md",
            "--writer_model_name", writer,
            "--reflection_model_name", cfg.get("reflection_model") or writer,
            "--use_plotting", "true" if use_plotting else "false",
        ]
        if cfg.get("research_cutoff"):
            args += ["--research_cutoff", cfg["research_cutoff"]]
        if use_plotting:
            args += [
                "--plotting_model_name", cfg.get("plotting_model") or writer,
                "--image_model_name", cfg.get("image_model") or s["image_model"],
                "--plotting_max_critic_rounds", str(int(cfg.get("critic_rounds") or 3)),
            ]
        if FROZEN:
            cmd = [sys.executable, "--pipeline"] + args
        else:
            cmd = [sys.executable, "-u", os.path.abspath(__file__), "--pipeline"] + args

        env = dict(os.environ)
        env["PYTHONUTF8"] = "1"
        env["PYTHONUNBUFFERED"] = "1"
        env["PYTHONIOENCODING"] = "utf-8"
        for k in SECRET_KEYS + PLAIN_ENV_KEYS:
            env.pop(k, None)
            if s.get(k):
                env[k] = s[k].strip()
        latex = find_latex_bin(s.get("latex_bin_dir", ""))
        if latex:
            env["PATH"] = latex + os.pathsep + env.get("PATH", "")

        run_cfg = dict(cfg)
        run_cfg.update({"template_dir": template_dir, "use_plotting": use_plotting, "writer_model": writer})
        run_cfg.pop("figures", None)
        try:
            self._run = PipelineRun(run_dir, run_cfg, cmd, env, [s.get(k, "").strip() for k in SECRET_KEYS])
        except Exception as e:
            return {"ok": False, "error": f"Could not start pipeline: {e}"}
        return {"ok": True, "run_dir": run_dir, "latex_missing": not latex}

    def poll(self, offset=0):
        r = self._run
        if r is None:
            return {"active": False}
        with r.lock:
            lines = r.lines[offset: offset + 3000]
            return {
                "active": True,
                "run_dir": r.run_dir,
                "title": r.config.get("title", ""),
                "lines": lines,
                "offset": offset + len(lines),
                "stages": dict(r.stage),
                "running": r.running,
                "exit_code": r.exit_code,
                "success": (not r.running) and r.succeeded(),
                "cancelled": r.cancelled,
                "retries": r.retries,
                "hint": r.hint,
                "elapsed": (r.ended or time.time()) - r.started,
                "use_plotting": bool(r.config.get("use_plotting")),
            }

    def cancel_run(self):
        if self._run is not None and self._run.running:
            self._run.cancel()
        return True

    def shutdown(self):
        self.cancel_run()

    # -- results -----------------------------------------------------------
    def list_runs(self):
        root = self._load_settings()["output_root"]
        runs = []
        if os.path.isdir(root):
            for d in sorted(os.listdir(root), reverse=True):
                p = os.path.join(root, d)
                meta_path = os.path.join(p, "gui_run.json")
                if not os.path.isfile(meta_path):
                    continue
                try:
                    with open(meta_path, "r", encoding="utf-8") as f:
                        meta = json.load(f)
                except Exception:
                    continue
                status = meta.get("status")
                if status == "running" and not (self._run and self._run.running and self._run.run_dir == p):
                    status = "interrupted"
                if os.path.exists(os.path.join(p, "final_paper.pdf")):
                    status = "done"
                cfg = meta.get("config", {})
                runs.append({
                    "dir": p,
                    "name": d,
                    "title": meta.get("title") or d,
                    "status": status,
                    "started": meta.get("started"),
                    "ended": meta.get("ended"),
                    "template": os.path.basename(cfg.get("template_dir", "")),
                    "model": cfg.get("writer_model", ""),
                    "plotting": cfg.get("use_plotting", False),
                })
        return runs

    def get_run_details(self, run_dir):
        def jload(*parts):
            try:
                with open(os.path.join(run_dir, *parts), "r", encoding="utf-8") as f:
                    return json.load(f)
            except Exception:
                return None

        pdf = os.path.join(run_dir, "final_paper.pdf")
        pages = []
        n_pages = 0
        if os.path.exists(pdf):
            try:
                import pymupdf

                doc = pymupdf.open(pdf)
                n_pages = doc.page_count
                for i in range(min(n_pages, 8)):
                    pix = doc[i].get_pixmap(matrix=pymupdf.Matrix(1.1, 1.1))
                    pages.append("data:image/png;base64," + base64.b64encode(pix.tobytes("png")).decode())
            except Exception:
                pass
        figures = []
        plots = jload("plotting_results.json") or []
        for p in plots if isinstance(plots, list) else []:
            ip = os.path.join(run_dir, p.get("image_path", ""))
            if p.get("image_path") and os.path.exists(ip):
                figures.append({"title": p.get("title") or p.get("figure_id", "Figure"), "caption": p.get("caption", ""), "thumb": file_to_data_url(ip, 900), "path": ip})
        user_figs = os.path.join(run_dir, "raw_materials", "figures")
        if os.path.isdir(user_figs):
            for fn in sorted(os.listdir(user_figs)):
                if fn.lower().endswith(IMAGE_EXT):
                    fp = os.path.join(user_figs, fn)
                    figures.append({"title": fn, "caption": "Provided figure", "thumb": file_to_data_url(fp, 900), "path": fp})
        cmap = jload("literature_agent_output", "citation_map.json") or {}
        citations = []
        if isinstance(cmap, dict):
            for key, v in cmap.items():
                if isinstance(v, dict):
                    authors = v.get("authors") or []
                    citations.append({
                        "key": key,
                        "title": v.get("title", ""),
                        "authors": ", ".join(authors[:4]) + (" et al." if len(authors) > 4 else ""),
                        "year": v.get("year", ""),
                        "venue": v.get("venue", "") or v.get("journal", ""),
                    })
        return {
            "run_dir": run_dir,
            "has_pdf": os.path.exists(pdf),
            "pages": pages,
            "n_pages": n_pages,
            "outline": jload("outline.json"),
            "citations": citations,
            "figures": figures,
            "has_tex": os.path.exists(os.path.join(run_dir, "content_refinement_workdir", "final_refined_paper.tex")) or os.path.isdir(os.path.join(run_dir, "latex_writeup")),
            "log_tail": self._log_tail(run_dir),
            "meta": jload("gui_run.json"),
        }

    def _log_tail(self, run_dir, n=400):
        try:
            with open(os.path.join(run_dir, "pipeline.log"), "r", encoding="utf-8", errors="replace") as f:
                return f.read().splitlines()[-n:]
        except Exception:
            return []

    def open_pdf(self, run_dir):
        return open_with_shell(os.path.join(run_dir, "final_paper.pdf"))

    def open_folder(self, path):
        return open_with_shell(path)

    def open_url(self, url):
        if url.startswith("https://"):
            os.startfile(url)  # type: ignore[attr-defined]
        return True

    def export_latex(self, run_dir):
        import webview

        name = os.path.basename(run_dir) + "_latex.zip"
        res = self._window.create_file_dialog(
            webview.FileDialog.SAVE, directory=documents_dir(), save_filename=name,
            file_types=("Zip archive (*.zip)",),
        )
        if not res:
            return {"ok": False}
        dest = res if isinstance(res, str) else res[0]
        if not dest.lower().endswith(".zip"):
            dest += ".zip"
        latex_dir = os.path.join(run_dir, "latex_writeup")
        final_tex = os.path.join(run_dir, "content_refinement_workdir", "final_refined_paper.tex")
        with tempfile.TemporaryDirectory() as tmp:
            src = os.path.join(tmp, "latex_source")
            if os.path.isdir(latex_dir):
                shutil.copytree(latex_dir, src)
            else:
                os.makedirs(src)
            if os.path.exists(final_tex):
                for fn in ("template.tex", "raw_draft_paper.tex"):
                    fp = os.path.join(src, fn)
                    if os.path.exists(fp):
                        os.remove(fp)
                shutil.copy(final_tex, os.path.join(src, "main.tex"))
            with zipfile.ZipFile(dest, "w", zipfile.ZIP_DEFLATED) as z:
                for root, _dirs, files in os.walk(src):
                    for fn in files:
                        if fn.endswith((".aux", ".log", ".out", ".blg", ".synctex.gz")):
                            continue
                        full = os.path.join(root, fn)
                        z.write(full, os.path.relpath(full, src))
        return {"ok": True, "path": dest}

    def delete_run(self, run_dir):
        root = os.path.abspath(self._load_settings()["output_root"])
        target = os.path.abspath(run_dir)
        if self._run and self._run.running and os.path.abspath(self._run.run_dir) == target:
            return {"ok": False, "error": "This run is still in progress."}
        if os.path.dirname(target) != root or not os.path.isfile(os.path.join(target, "gui_run.json")):
            return {"ok": False, "error": "Refusing to delete a folder that is not a PaperOrchestra run."}
        shutil.rmtree(target, ignore_errors=True)
        return {"ok": True}


# ---------------------------------------------------------------------------
# GUI entry
# ---------------------------------------------------------------------------
def run_gui():
    import webview

    api = Api()
    window = webview.create_window(
        APP_NAME,
        url=os.path.join(UI_DIR, "index.html"),
        js_api=api,
        width=1280,
        height=820,
        min_size=(1020, 680),
        background_color="#0b0d14",
        text_select=True,
    )
    api._window = window

    def on_closing():
        if api._run is not None and api._run.running:
            ok = window.create_confirmation_dialog(
                "Paper still in progress",
                "A paper is still being written. Closing will stop it. Quit anyway?",
            )
            if not ok:
                return False
            api.shutdown()
        return True

    window.events.closing += on_closing
    webview.start(debug=bool(os.environ.get("PO_DEBUG")), private_mode=False,
                  storage_path=os.path.join(APPDATA_DIR, "webview"))


if __name__ == "__main__":
    if len(sys.argv) > 1 and sys.argv[1] == "--pipeline":
        try:
            run_pipeline_mode(sys.argv[2:])
        except SystemExit:
            raise
        except BaseException:
            import traceback

            traceback.print_exc()
            sys.exit(1)
        sys.exit(0)
    else:
        if sys.platform == "win32":
            try:
                ctypes.windll.shcore.SetProcessDpiAwareness(2)
            except Exception:
                pass
        run_gui()
