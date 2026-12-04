#!/usr/bin/python3
"""Disposable process fixture; never talks to a device."""
import json
import os
import sys
import time

mode = os.path.basename(sys.argv[0])
assert sys.argv[1:] == ["--mcp"]
with open(sys.argv[0] + ".pid", "w") as f:
    f.write(str(os.getpid()))

def reply(request, result):
    print(json.dumps({"jsonrpc": "2.0", "id": request["id"], "result": result}), flush=True)

def tool(request, payload, error=False):
    reply(request, {"isError": error, "content": [{"type": "text", "text": json.dumps(payload) if not error else payload}]})

if mode == "delayed-malformed":
    time.sleep(6)

for line in sys.stdin:
    request = json.loads(line)
    with open(sys.argv[0] + ".calls", "a") as f:
        f.write(json.dumps(request) + "\n")
    method = request["method"]
    if method == "notifications/initialized":
        continue
    if mode == "timeout":
        time.sleep(30)
    if mode == "stderr":
        os.write(2, b"x" * 300000)
    if method == "initialize":
        if mode == "wrong-id":
            request["id"] = 99
        if mode in ("malformed", "delayed-malformed"):
            print("{", flush=True)
            continue
        if mode == "oversize":
            print("x" * 300000, flush=True)
            continue
        reply(request, {"protocolVersion": "2025-11-25", "capabilities": {"tools": {}}, "serverInfo": {"name": "yozumi"}})
        continue
    assert method == "tools/call"
    name = request["params"]["name"]
    if name == "list_devices":
        devices = [
            {"platform": "android", "id": "hs_123", "name": "Phone", "version": 16},
            {"platform": "ios", "id": "ios-uuid", "name": "Phone", "version": "18.1", "state": "Shutdown"},
        ]
        if mode == "duplicate":
            devices.append(dict(devices[0], platform="ios", version="18.1"))
        if mode == "bad-inventory":
            devices[0]["version"] = "16"
        if mode == "tool-error":
            tool(request, "provider failed", True)
        else:
            tool(request, {"devices": devices, "warnings": ["partial inventory"], "installedAndroidVersions": [16]})
    elif name == "start_device":
        assert request["params"]["arguments"] == {"id": "ios-uuid"}
        if mode == "start-timeout":
            time.sleep(30)
        ack_id = "hs_123" if mode == "wrong-ack" else "ios-uuid"
        tool(request, {"id": ack_id, "message": "Opened Phone."})
    else:
        raise AssertionError("unexpected mutation")
