# Legacy: Python / WebView edition

This was the first version of the app. It wrapped the original Python pipeline in a WebView window and was packaged with PyInstaller (Windows only, about 140 MB).

It is kept for reference only and is **not maintained**. The native Rust app in the repository root replaces it. The Rust app is smaller, faster, cross-platform and updates itself.

To build it anyway (Windows, Python 3.11+, Edge WebView2 runtime):

```bat
legacy\python-webview\build.bat
```
