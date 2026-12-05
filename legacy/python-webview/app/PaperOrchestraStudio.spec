# -*- mode: python ; coding: utf-8 -*-
# Build:  ..\.venv\Scripts\pyinstaller --noconfirm PaperOrchestraStudio.spec
import os
from PyInstaller.utils.hooks import collect_data_files

APP = os.path.abspath(SPECPATH)
UP = os.path.normpath(os.path.join(APP, "..", "..", "..", "upstream"))


def tree(src, dest):
    """(file, destdir) pairs for every non-cache file under src."""
    out = []
    for root, dirs, files in os.walk(src):
        dirs[:] = [d for d in dirs if d not in ("__pycache__", ".git")]
        for f in files:
            if f.endswith((".pyc",)):
                continue
            rel = os.path.relpath(root, src)
            out.append((os.path.join(root, f), os.path.normpath(os.path.join(dest, rel))))
    return out


datas = []
datas += tree(os.path.join(APP, "ui"), "ui")
# upstream pipeline shipped as source (namespace packages without __init__.py)
datas += tree(os.path.join(UP, "methods"), "pipeline/methods")
datas += tree(os.path.join(UP, "utils"), "pipeline/utils")
datas += tree(os.path.join(UP, "autoraters"), "pipeline/autoraters")
datas += tree(os.path.join(UP, "templates"), "pipeline/templates")
datas += tree(os.path.join(UP, "frontend", "examples"), "pipeline/frontend/examples")
datas += [(os.path.join(APP, "shims", "cv2.py"), "pipeline"), (os.path.join(UP, "paper_writing_cli.py"), "pipeline"), (os.path.join(UP, "LICENSE"), "pipeline")]
for pkg in ("pymupdf4llm", "pymupdf", "certifi", "google.genai", "matplotlib"):
    datas += collect_data_files(pkg)

a = Analysis(
    ["main.py"],
    pathex=[APP],
    binaries=[],
    datas=datas,
    hiddenimports=["_pipeline_deps", "webview.platforms.winforms", "webview.platforms.edgechromium", "clr"],
    hookspath=[],
    runtime_hooks=[],
    excludes=[
        "cv2", "streamlit", "tkinter", "_tkinter", "IPython", "jupyter", "notebook", "pytest",
        "pandas", "scipy", "torch", "tensorflow", "PyQt5", "PyQt6", "PySide2", "PySide6",
        "altair", "pyarrow", "pydeck", "tornado", "sphinx",
    ],
    noarchive=False,
    optimize=0,
)
pyz = PYZ(a.pure)

exe = EXE(
    pyz,
    a.scripts,
    a.binaries,
    a.datas,
    [("X utf8_mode=1", None, "OPTION")],
    name="PaperOrchestraStudio",
    icon=os.path.join(APP, "assets", "icon.ico"),
    version=os.path.join(APP, "assets", "version_info.txt"),
    console=False,
    debug=False,
    strip=False,
    upx=False,
    runtime_tmpdir=None,
    disable_windowed_traceback=True,
)
