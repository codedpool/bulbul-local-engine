# SPDX-License-Identifier: GPL-3.0-only
# Copyright (c) 2026 Romanch Roshan Singh
"""Serves one speech model through one adapter, on 127.0.0.1 only.

The engine starts it with a random key in BULBUL_RUNNER_KEY and stops it when
the model is no longer wanted.

    GET  /health                    200 once the model is loaded, 503 before
    POST /v1/audio/transcriptions   multipart `file` (16-bit mono WAV) and an
                                    optional `language`; replies {"text": ...}

An adapter is a folder with `adapter.py` defining:

    load(model_dir, device) -> model          device: "cpu", "cuda" or "mps"
    transcribe(model, samples, language) -> str
                                              samples: float32, 16 kHz mono
"""
import argparse
import email.parser
import email.policy
import hmac
import importlib.util
import io
import json
import os
import sys
import threading
import traceback
import wave
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import numpy as np

MAX_BODY = 64 * 1024 * 1024
RATE = 16000


def load_adapter(folder):
    path = os.path.join(folder, "adapter.py")
    spec = importlib.util.spec_from_file_location("bulbul_adapter", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def read_wav(data):
    with wave.open(io.BytesIO(data)) as w:
        if w.getsampwidth() != 2 or w.getnchannels() != 1:
            raise ValueError("expected 16-bit mono WAV")
        rate = w.getframerate()
        frames = w.readframes(w.getnframes())
    samples = np.frombuffer(frames, dtype="<i2").astype(np.float32) / 32768.0
    if rate != RATE and len(samples):
        count = int(len(samples) * RATE / rate)
        samples = np.interp(np.arange(count) * rate / RATE, np.arange(len(samples)),
                            samples).astype(np.float32)
    return samples


def form_fields(content_type, body):
    message = email.parser.BytesParser(policy=email.policy.HTTP).parsebytes(
        b"Content-Type: " + content_type.encode("latin-1") + b"\r\n\r\n" + body)
    if not message.is_multipart():
        raise ValueError("expected a multipart form")
    return {part.get_param("name", header="content-disposition"): part.get_payload(decode=True)
            for part in message.iter_parts()}


class State:
    def __init__(self):
        self.adapter = None
        self.model = None
        # One transcription at a time: models aren't safe to share.
        self.lock = threading.Lock()


def handler(state, key):
    class Handler(BaseHTTPRequestHandler):
        def reply(self, status, body):
            data = json.dumps(body).encode()
            self.send_response(status)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def do_GET(self):
            if self.path != "/health":
                return self.reply(404, {"error": "not found"})
            ready = state.model is not None
            self.reply(200 if ready else 503, {"status": "ok" if ready else "loading"})

        def do_POST(self):
            given = self.headers.get("Authorization", "")
            if not hmac.compare_digest(given.encode(), f"Bearer {key}".encode()):
                return self.reply(401, {"error": "wrong key"})
            if self.path != "/v1/audio/transcriptions":
                return self.reply(404, {"error": "not found"})
            if state.model is None:
                return self.reply(503, {"error": "still loading"})
            try:
                length = int(self.headers.get("Content-Length", "0"))
                if not 0 < length <= MAX_BODY:
                    return self.reply(413, {"error": "bad request size"})
                fields = form_fields(self.headers.get("Content-Type", ""), self.rfile.read(length))
                samples = read_wav(fields["file"])
                language = fields.get("language", b"").decode() or None
                with state.lock:
                    text = state.adapter.transcribe(state.model, samples, language)
                self.reply(200, {"text": text})
            except Exception as e:
                traceback.print_exc()
                self.reply(500, {"error": str(e)})

        def log_message(self, *args):
            pass

    return Handler


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--adapter", required=True)
    ap.add_argument("--model", required=True)
    ap.add_argument("--device", default="cpu", choices=["cpu", "cuda", "mps"])
    ap.add_argument("--port", type=int, required=True)
    args = ap.parse_args()
    key = os.environ.pop("BULBUL_RUNNER_KEY", "")
    if not key:
        sys.exit("BULBUL_RUNNER_KEY isn't set")

    state = State()
    server = ThreadingHTTPServer(("127.0.0.1", args.port), handler(state, key))

    def load():
        try:
            state.adapter = load_adapter(args.adapter)
            state.model = state.adapter.load(args.model, args.device)
        except BaseException:
            traceback.print_exc()
            sys.stderr.flush()
            os._exit(1)

    threading.Thread(target=load, daemon=True).start()
    server.serve_forever()


if __name__ == "__main__":
    main()
