#!/usr/bin/env python3
"""Boot the live ISO through OVMF and wait for the Rust userspace diagnostic."""

import argparse
import json
import re
import shutil
import subprocess
import tempfile
import time
from pathlib import Path


READY = re.compile(rb"AstraOS \d+\.\d+\.\d+ \(UEFI\)")
OVMF = Path("/usr/share/edk2/x64")


def drive(path, options):
    return f"file={str(path.resolve()).replace(',', ',,')},{options}"


def vm_command(args, variables, serial):
    command = [args.qemu]
    if args.qemu_data:
        command.extend(["-L", str(args.qemu_data)])
    command.extend([
        "-machine", "q35,accel=kvm:tcg",
        "-smp", "2", "-m", "2048",
        "-drive", drive(args.ovmf_code, "if=pflash,format=raw,readonly=on"),
        "-drive", drive(variables, "if=pflash,format=raw"),
        "-display", "none", "-monitor", "none", "-nic", "none", "-no-reboot",
        "-serial", f"file:{serial}",
    ])
    if args.usb:
        command.extend([
            "-device", "qemu-xhci",
            "-drive", drive(args.iso, "if=none,id=live,format=raw,readonly=on"),
            "-device", "usb-storage,drive=live,bootindex=1",
            "-boot", "strict=on",
        ])
    else:
        command.extend(["-cdrom", str(args.iso.resolve()), "-boot", "order=d"])
    return command


def boot(args, run_dir):
    serial = run_dir / "serial.log"
    serial.touch()
    variables = run_dir / "OVMF_VARS.fd"
    shutil.copyfile(args.ovmf_vars, variables)
    command = vm_command(args, variables, serial)

    deadline = time.monotonic() + args.timeout
    with (run_dir / "qemu.log").open("wb") as qemu_log:
        process = subprocess.Popen(command, stdout=qemu_log, stderr=subprocess.STDOUT)
        try:
            match = None
            while time.monotonic() < deadline:
                match = READY.search(serial.read_bytes())
                if match or process.poll() is not None:
                    break
                time.sleep(0.25)
            match = match or READY.search(serial.read_bytes())
            if match:
                message = match.group().decode("ascii")
            elif process.poll() is not None:
                message = "QEMU exited before the live userspace reported ready"
            else:
                message = "Timed out waiting for the live userspace"
        finally:
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()

    return {"passed": match is not None, "message": message, "qemu_exit": process.returncode}


def vm_arguments(description):
    parser = argparse.ArgumentParser(description=description)
    parser.add_argument("iso", type=Path)
    parser.add_argument("--ovmf-code", type=Path, default=OVMF / "OVMF_CODE.4m.fd")
    parser.add_argument("--ovmf-vars", type=Path, default=OVMF / "OVMF_VARS.4m.fd")
    parser.add_argument("--qemu", default="qemu-system-x86_64")
    parser.add_argument("--qemu-data", type=Path)
    parser.add_argument("--usb", action="store_true", help="boot the hybrid ISO as a read-only USB drive")
    parser.add_argument("--artifacts", type=Path, default=Path("out/vm"))
    parser.add_argument("--timeout", type=int, default=120)
    return parser


def ready_arguments(parser):
    args = parser.parse_args()
    if args.timeout < 1:
        parser.error("timeout must be positive")
    for path in (args.iso, args.ovmf_code, args.ovmf_vars):
        if not path.is_file():
            parser.error(f"file not found: {path}")

    args.artifacts.mkdir(parents=True, exist_ok=True)
    return args


def main():
    args = ready_arguments(vm_arguments(__doc__))
    run_dir = Path(tempfile.mkdtemp(prefix="boot-", dir=args.artifacts)).resolve()
    started = time.monotonic()
    try:
        result = boot(args, run_dir)
    except OSError as error:
        result = {"passed": False, "message": str(error), "qemu_exit": None}
    result["seconds"] = round(time.monotonic() - started, 2)
    (run_dir / "result.json").write_text(json.dumps(result, indent=2) + "\n")
    print(f"{result['message']} ({result['seconds']} s) — {run_dir}")
    return 0 if result["passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
