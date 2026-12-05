"""Minimal OpenCV stand-in for the bundled exe.

Upstream paper-orchestra only uses cv2.cvtColor(..., COLOR_RGB2BGR) and
cv2.imwrite(); shipping full OpenCV would add ~130 MB, so these are
implemented with numpy + Pillow (already bundled)."""
import numpy as np
from PIL import Image

COLOR_RGB2BGR = 4
COLOR_BGR2RGB = 4
COLOR_RGBA2BGRA = 5
COLOR_BGRA2RGBA = 5


def cvtColor(img, code):
    arr = np.asarray(img)
    if arr.ndim == 3 and arr.shape[2] == 3:
        return np.ascontiguousarray(arr[:, :, ::-1])
    if arr.ndim == 3 and arr.shape[2] == 4:
        return np.ascontiguousarray(arr[:, :, [2, 1, 0, 3]])
    return arr


def imwrite(path, img, params=None):
    arr = np.asarray(img)
    if arr.dtype != np.uint8:
        arr = np.clip(arr, 0, 255).astype(np.uint8)
    if arr.ndim == 3 and arr.shape[2] in (3, 4):  # OpenCV arrays are BGR(A)
        arr = cvtColor(arr, COLOR_BGR2RGB)
    im = Image.fromarray(arr)
    if str(path).lower().endswith((".jpg", ".jpeg")) and im.mode != "RGB":
        im = im.convert("RGB")
    im.save(path)
    return True


def imread(path, flags=1):
    try:
        arr = np.asarray(Image.open(path).convert("RGB"))
    except Exception:
        return None
    return cvtColor(arr, COLOR_RGB2BGR)
