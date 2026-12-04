"""Disposable local Xcode fixture; no command is forwarded to the real tools."""
import json
import os
from pathlib import Path
import sys
import time

root = Path(sys.argv[0]).parent
args = sys.argv[1:]
device = "12AB4567-1234-5678-9012-1234567890AB"
other = "11111111-2222-3333-4444-555555555555"
new_id = "FFFFFFFF-1111-2222-3333-444444444444"
runtime = "com.apple.CoreSimulator.SimRuntime.iOS-18-1"
context = os.environ["RNTD_FIXTURE_DEVELOPER_DIR"]


def flag(name):
    return (root / name).exists()


def stall():
    (root / "stalled.pid").write_text(str(os.getpid()))
    time.sleep(30)


def update_devices(mutate):
    path = root / "inventory"
    snapshot = json.loads(path.read_text())
    mutate(snapshot["devices"][runtime])
    tmp = root / f"inventory.{os.getpid()}"
    tmp.write_text(json.dumps(snapshot))
    tmp.replace(path)


with (root / "calls").open("a") as f:
    f.write(json.dumps([args, context or None]) + "\n")

if args == ["-p"]:
    assert not context
    print((root / "selected").read_text())
    sys.exit()

assert context == str(root / "Xcode fixture.app" / "Contents" / "Developer")
if args == ["simctl", "list", "-j"]:
    if flag("list-timeout"):
        stall()
    if flag("too-large"):
        print("x" * (2 * 1024 * 1024 + 1))
    if flag("list-error"):
        print("unused stderr", file=sys.stderr)
        sys.exit(1)
    print((root / "inventory").read_text())
elif args == ["simctl", "boot", other]:
    if flag("boot-timeout"):
        stall()
    if flag("boot-error"):
        sys.exit(1)
    if flag("record-state"):
        update_devices(lambda rows: next(row for row in rows if row["udid"] == other).update(state="Booted"))
elif args == ["simctl", "shutdown", device]:
    if flag("shutdown-timeout"):
        stall()
    if flag("record-state"):
        update_devices(lambda rows: next(row for row in rows if row["udid"] == device).update(state="Shutdown"))
elif len(args) == 5 and args[:2] == ["simctl", "create"]:
    assert args[3:] == ["com.apple.CoreSimulator.SimDeviceType.iPhone-16", runtime]
    if flag("create-timeout"):
        stall()
    if flag("record-state"):
        update_devices(lambda rows: rows.append(dict(udid=new_id, name=args[2], state="Shutdown", isAvailable=True)))
    print(device if flag("reused-uuid") else new_id)
elif len(args) == 5 and args[:4] == [
    "-a", str(Path(context) / "Applications" / "Simulator.app"), "--args", "-CurrentDeviceUDID"
]:
    assert args[-1] in (device, other)
    if flag("open-timeout"):
        os.close(sys.stdout.fileno())  # still running after stdout reaches EOF
        stall()
    if flag("open-error"):
        sys.exit(1)
else:
    raise AssertionError(f"unexpected fixture invocation: {args}")
