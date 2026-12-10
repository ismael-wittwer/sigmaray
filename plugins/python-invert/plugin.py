#!/usr/bin/env python3
"""Sigmaray subprocess plugin: newline-delimited JSON-RPC 2.0 over stdio.

Images arrive as raw little-endian float32 files (interleaved channels); see
`sigmaray_sdk::process` for the protocol.
"""
import array
import json
import os
import sys

API_VERSION = 1

GENERATORS = [{
    "descriptor": {
        "id": "examples.invert",
        "version": 1,
        "name": "Invert",
        "category": "utility",
        "description": "Inverts any map (1 - v), keeping alpha.",
        "inputs": [{"name": "image", "type": "image", "required": True}],
        "outputs": [{"name": "image", "type": "image"}],
        "preserves_tiling": True,
        "examples": [{"description": "Invert", "cli": "sigmaray examples.invert in.png -o out/"}],
    },
    "params_schema": {
        "type": "object",
        "additionalProperties": False,
        "properties": {
            "amount": {"type": "number", "minimum": 0, "maximum": 1, "default": 1.0, "description": "Blend amount"}
        },
    },
}]


def send(msg):
    sys.stdout.write(json.dumps(msg) + "\n")
    sys.stdout.flush()


def read_image(v):
    data = array.array("f")
    with open(v["path"], "rb") as f:
        data.frombytes(f.read())
    if sys.byteorder != "little":
        data.byteswap()
    return data


def write_image(v, data, path):
    if sys.byteorder != "little":
        data.byteswap()
    with open(path, "wb") as f:
        f.write(data.tobytes())
    out = dict(v)
    out["path"] = path
    return out


def run(params):
    p = params.get("params") or {}
    unknown = set(p) - {"amount"}
    if unknown:
        raise ValueError(json.dumps({"code": "invalid_params", "message": f"unknown param(s) {sorted(unknown)}"}))
    amount = float(p.get("amount", 1.0))
    src = params["inputs"]["image"]
    data = read_image(src)
    c = src["channels"]
    for i in range(len(data)):
        if c == 4 and i % 4 == 3:
            continue
        data[i] = data[i] + (1.0 - 2.0 * data[i]) * amount
    path = os.path.join(params["work_dir"], "out_image.f32")
    return {"outputs": {"image": write_image(src, data, path)}}


for line in sys.stdin:
    if not line.strip():
        continue
    msg = json.loads(line)
    mid, method = msg.get("id"), msg.get("method")
    if mid is None:
        continue  # notifications (cancel) are ignored by this simple plugin
    try:
        if method == "initialize":
            send({"jsonrpc": "2.0", "id": mid, "result": {"api_version": API_VERSION, "generators": GENERATORS}})
        elif method == "run":
            send({"jsonrpc": "2.0", "id": mid, "result": run(msg["params"])})
        elif method == "shutdown":
            send({"jsonrpc": "2.0", "id": mid, "result": {}})
            break
        else:
            send({"jsonrpc": "2.0", "id": mid, "error": {"code": -32601, "message": f"method not found: {method}"}})
    except Exception as e:  # report errors with a stable code
        text = str(e)
        try:
            err = json.loads(text)
        except ValueError:
            err = {"code": "error", "message": text}
        send({"jsonrpc": "2.0", "id": mid, "error": {"code": -32000, "message": err["message"], "data": {"code": err["code"]}}})
