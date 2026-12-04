#!/usr/bin/python3
"""Fixture process handling only fake MCP, xcode-select and xcrun calls."""
import json
import os
from pathlib import Path
import sys
import time

root = Path(sys.argv[0]).parent
args = sys.argv[1:]
device = "12AB4567-1234-5678-9012-1234567890AB"
other = "11111111-2222-3333-4444-555555555555"


def record(args):
    with (root / "calls").open("a") as f:
        f.write(json.dumps([args, os.environ["RNTD_FIXTURE_DEVELOPER_DIR"] or None]) + "\n")


def flag(name):
    return (root / name).exists()


def stall():
    (root / "stalled.pid").write_text(str(os.getpid()))
    time.sleep(30)


if args == ["-p"]:
    record(args)
    print((root / "selected").read_text())
elif args == ["simctl", "list", "-j"]:
    record(args)
    if flag("list-timeout"):
        stall()
    if flag("too-large"):
        print("x" * (2 * 1024 * 1024 + 1))
    if flag("list-error"):
        print("unused stderr", file=sys.stderr)
        sys.exit(1)
    print((root / "inventory").read_text())
elif args == ["simctl", "shutdown", device]:
    record(args)
    if flag("shutdown-timeout"):
        stall()
elif len(args) == 5 and args[:2] == ["simctl", "create"]:
    record(args)
    if flag("create-timeout"):
        stall()
    print(device if flag("reused-uuid") else "FFFFFFFF-1111-2222-3333-444444444444")
elif args == ["--mcp"]:
    for line in sys.stdin:
        request = json.loads(line)
        method = request["method"]
        if method == "initialize":
            if flag("initialize-timeout"):
                stall()
            result = {
                "protocolVersion": "2025-11-25",
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "yozumi"},
            }
        elif method == "notifications/initialized":
            continue
        else:
            assert method == "tools/call"
            tool = request["params"]["name"]
            params = request["params"]["arguments"]
            record([tool, params])
            if tool == "list_devices":
                assert params == {}
                payload = {
                    "devices": [
                        {"id": device, "name": "Matched phone", "platform": "ios",
                         "version": "iOS 18.1", "state": "Booting" if flag("booting") else "Booted"},
                        {"id": other, "name": "Other phone", "platform": "ios",
                         "version": "18.1", "state": "Shutdown"},
                        {"id": "hs_123", "name": "Android phone", "platform": "android", "version": 16},
                    ],
                    "warnings": ["partial Yozumi inventory"] if flag("partial") else [],
                }
            else:
                assert tool == "start_device" and params["id"] in (device, other)
                if flag("start-timeout"):
                    stall()
                payload = {
                    "id": "wrong-target" if flag("wrong-ack") else params["id"],
                    "message": "Opened exact simulator.",
                }
            result = {"isError": False, "content": [{"type": "text", "text": json.dumps(payload)}]}
        print(json.dumps({"jsonrpc": "2.0", "id": request["id"], "result": result}), flush=True)
else:
    record(args)
    raise AssertionError(f"unexpected fixture invocation: {args}")
