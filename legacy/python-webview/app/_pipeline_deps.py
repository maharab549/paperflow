"""Never executed: lists the third-party modules the upstream pipeline (bundled as
source) imports, so PyInstaller traces and packages them."""
# fmt: off
import argparse, base64, concurrent.futures, datetime, io, json, mimetypes, re, shutil, subprocess, threading, traceback, warnings  # noqa
import PIL.Image  # noqa  (cv2 is shimmed, see shims/cv2.py)
import dotenv  # noqa
import google.genai  # noqa
from google.genai import types  # noqa
import joblib  # noqa
import json_repair  # noqa
import matplotlib  # noqa
import matplotlib.pyplot  # noqa
import numpy  # noqa
import openai  # noqa
import pydantic  # noqa
import pymupdf  # noqa
import pymupdf4llm  # noqa
import pypdf  # noqa
import requests  # noqa
import rich  # noqa
import thefuzz.fuzz  # noqa
import tqdm  # noqa
import typing  # noqa
