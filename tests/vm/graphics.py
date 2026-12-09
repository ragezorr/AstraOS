#!/usr/bin/env python3
"""Verify the graphical live session with QMP input and framebuffer captures."""

import json
import shutil
import socket
import subprocess
import tempfile
import time
from pathlib import Path

from boot import ready_arguments, vm_arguments, vm_command


def wait_for(predicate, description, timeout=10):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if result := predicate():
            return result
        time.sleep(0.25)
    raise RuntimeError(f"Timed out waiting for {description}")


class Monitor:
    def __init__(self, stream):
        self.stream = stream
        stream.readline()
        self.call("qmp_capabilities")

    def call(self, command, **arguments):
        request = {"execute": command, "arguments": arguments}
        self.stream.write(json.dumps(request).encode() + b"\n")
        self.stream.flush()
        while line := self.stream.readline():
            reply = json.loads(line)
            if "error" in reply:
                raise RuntimeError(reply["error"]["desc"])
            if "return" in reply:
                return reply["return"]
        raise RuntimeError("QMP disconnected")

    def key(self, *keys):
        self.call("send-key", keys=[{"type": "qcode", "data": key} for key in keys], **{"hold-time": 45})

    def text(self, text, *, enter=True):
        names = {" ": "spc", ";": "semicolon", "-": "minus", "=": "equal"}
        for character in text:
            if character.isupper():
                self.key("shift", character.lower())
            else:
                self.key(names.get(character, character))
            time.sleep(0.075)
        if enter:
            self.key("ret")

    def pointer(self, width, height, x, y, button=None):
        events = [
            {"type": "abs", "data": {"axis": axis, "value": position * 32767 // max(1, extent - 1)}}
            for axis, position, extent in [("x", x, width), ("y", y, height)]
        ]
        if button is not None:
            events.append({"type": "btn", "data": {"button": "left", "down": button}})
        self.call("input-send-event", events=events)

    def pixels(self, filename):
        self.call("screendump", filename=str(filename))
        with filename.open("rb") as file:
            assert file.readline().strip() == b"P6", "QEMU produced an unexpected image format"
            width, height = map(int, file.readline().split())
            assert file.readline().strip() == b"255"
            return width, height, file.read()


def window_bounds(desktop, frame):
    width, height, pixels = frame
    if desktop[:2] != frame[:2]:
        return None
    columns = [0] * width
    rows = [0] * height
    for index in range(0, len(pixels), 3):
        if abs(pixels[index] - desktop[2][index]) > 40:
            y, x = divmod(index // 3, width)
            columns[x] += 1
            rows[y] += 1
    xs = [x for x, count in enumerate(columns) if count > 25]
    ys = [y for y, count in enumerate(rows) if count > 25]
    if len(xs) > 220 and len(ys) > 130:
        return xs[0], ys[0], xs[-1], ys[-1]
    return None


def test_tabs_and_clipboard(monitor, sample, bounds, display, red_background):
    left, top = bounds[:2]
    width, height = display
    original = monitor.pixels(sample)[2]

    def tab_strip(pixels):
        return b"".join(
            pixels[(y * width + left + 285) * 3:(y * width + left + 505) * 3:3]
            for y in range(top + 12, top + 40)
        )

    original_strip = tab_strip(original)

    def second_tab_visible():
        strip = tab_strip(monitor.pixels(sample)[2])
        return sum(
            abs(before - after) > 25
            for before, after in zip(original_strip, strip, strict=True)
        ) > 100

    monitor.key("ctrl", "shift", "t")
    wait_for(second_tab_visible, "a second terminal tab")
    monitor.text("PS1=;clear")
    command = "tput setab 1;clear"
    monitor.text(command, enter=False)
    x, y = left + 17, top + 73
    end_x = x + 9 * (len(command) - 1)
    monitor.pointer(width, height, x, y)
    time.sleep(0.15)
    monitor.pointer(width, height, x, y, True)
    time.sleep(0.15)
    monitor.pointer(width, height, end_x, y)
    time.sleep(0.15)
    monitor.pointer(width, height, end_x, y, False)
    monitor.key("ctrl", "shift", "c")
    time.sleep(0.25)
    monitor.key("ctrl", "u")
    time.sleep(0.12)
    monitor.key("ctrl", "shift", "v")
    time.sleep(0.25)
    monitor.key("ret")
    wait_for(red_background, "copied shell input to run after pasting")
    monitor.key("ctrl", "shift", "w")
    wait_for(lambda: not second_tab_visible(), "the second tab to close")


def wait_for_desktop_clean(monitor, run_dir):
    sample = run_dir / "probe.ppm"
    prev = monitor.pixels(sample)
    monitor.call("screendump", filename=str(run_dir / "live-installer.png"), format="png")
    monitor.key("meta_l", "q")

    def settled():
        cur = monitor.pixels(sample)
        diff = sum(
            1
            for i in range(0, len(cur[2]), 9)
            if abs(cur[2][i] - prev[2][i]) > 40
        )
        return diff > 15000 and max(cur[2][len(cur[2]) // 2 : len(cur[2]) // 2 + 3]) < 120

    wait_for(settled, "live installer to close and reveal AstraOS wallpaper")
    time.sleep(0.3)


def exercise(monitor, run_dir, native_ui):
    wait_for_desktop_clean(monitor, run_dir)
    base = monitor.pixels(run_dir / "desktop.ppm")
    width, height = base[:2]
    sample = run_dir / "probe.ppm"
    monitor.key("meta_l", "ret")
    original = wait_for(lambda: window_bounds(base, monitor.pixels(sample)), "a terminal window")
    monitor.call("screendump", filename=str(run_dir / "terminal.png"), format="png")

    monitor.text("tput setab 1;clear")
    left, top, right, bottom = original
    center = ((top + bottom) // 2 * width + (left + right) // 2) * 3

    def red_background():
        red, green, blue = monitor.pixels(sample)[2][center:center + 3]
        return red > 130 and red > 2 * green and red > 2 * blue

    wait_for(red_background, "shell output after keyboard input")
    monitor.call("screendump", filename=str(run_dir / "input.png"), format="png")
    monitor.text("tput sgr0;clear")
    if native_ui:
        test_tabs_and_clipboard(monitor, sample, original, (width, height), red_background)
    monitor.text("free -m")
    time.sleep(0.5)
    monitor.call("screendump", filename=str(run_dir / "memory.png"), format="png")
    x, y = right - 76, top + 20
    monitor.pointer(width, height, x, y)
    time.sleep(0.15)
    monitor.pointer(width, height, x, y, True)
    for step in range(1, 6):
        monitor.pointer(width, height, x + 20 * step, y + 16 * step)
        time.sleep(0.08)
    monitor.pointer(width, height, x + 100, y + 80, False)

    def moved_window():
        bounds = window_bounds(base, monitor.pixels(sample))
        return bounds if bounds and bounds[0] > left + 45 and bounds[1] > top + 35 else None

    moved = wait_for(moved_window, "the window to move after dragging its header")
    monitor.call("screendump", filename=str(run_dir / "moved.png"), format="png")
    monitor.key("meta_l", "q")
    wait_for(lambda: not window_bounds(base, monitor.pixels(sample)), "the window to close")
    return {"output": [width, height], "original_window": original, "moved_window": moved}


def main():
    parser = vm_arguments(__doc__)
    parser.add_argument("--native-ui", action="store_true", help="also check Astra UI tabs, selection and clipboard")
    args = ready_arguments(parser)
    run_dir = Path(tempfile.mkdtemp(prefix="graphics-", dir=args.artifacts)).resolve()
    serial = run_dir / "serial.log"
    serial.touch()
    variables = run_dir / "OVMF_VARS.fd"
    shutil.copyfile(args.ovmf_vars, variables)
    result = {"passed": False}
    started = time.monotonic()

    with tempfile.TemporaryDirectory(prefix="astra-qmp-") as directory, (run_dir / "qemu.log").open("wb") as log:
        address = Path(directory) / "qmp.sock"
        command = vm_command(args, variables, serial)
        command += ["-vga", "none", "-device", "virtio-vga", "-device", "virtio-tablet-pci", "-qmp", f"unix:{address},server=on,wait=off"]
        process = subprocess.Popen(command, stdout=log, stderr=subprocess.STDOUT)
        try:
            wait_for(address.exists, "QMP to start")
            with socket.socket(socket.AF_UNIX) as connection:
                connection.settimeout(10)
                connection.connect(str(address))
                with connection.makefile("rwb") as stream:
                    monitor = Monitor(stream)
                    try:
                        wait_for(lambda: b"AstraOS Wayland ready (DRM)" in serial.read_bytes(), "DRM desktop", args.timeout)
                        wait_for(lambda: b"AstraOS Installer ready" in serial.read_bytes(), "live installer window", 30)
                        result["boot_seconds"] = round(time.monotonic() - started, 2)
                        result.update(exercise(monitor, run_dir, args.native_ui))
                        result["tabs_and_clipboard"] = args.native_ui
                        result["passed"] = True
                    finally:
                        if not result["passed"] and process.poll() is None:
                            monitor.call("screendump", filename=str(run_dir / "failure.png"), format="png")
        except (AssertionError, OSError, RuntimeError) as error:
            result["error"] = str(error)
        finally:
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()
            result["qemu_exit"] = process.returncode

    (run_dir / "result.json").write_text(json.dumps(result, indent=2) + "\n")
    print(f"{'Graphical session passed' if result['passed'] else result['error']} — {run_dir}")
    return 0 if result["passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
