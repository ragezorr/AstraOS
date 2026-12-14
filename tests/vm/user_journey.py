#!/usr/bin/env python3
"""Verify 3-language (en/uk/ru) end-to-end graphical installation, greetd login, and session persistence."""

import json
import shutil
import socket
import subprocess
import tempfile
import time
from pathlib import Path

from boot import drive, ready_arguments, vm_arguments
from graphics import Monitor, wait_for, window_bounds

QCODE_MAP = {
    " ": ("spc", False),
    "-": ("minus", False),
    "_": ("minus", True),
    "=": ("equal", False),
    "+": ("equal", True),
    "/": ("slash", False),
    "\\": ("backslash", False),
    "|": ("backslash", True),
    ";": ("semicolon", False),
    ":": ("semicolon", True),
    "'": ("apostrophe", False),
    '"': ("apostrophe", True),
    ",": ("comma", False),
    "<": ("comma", True),
    ".": ("dot", False),
    ">": ("dot", True),
    "$": ("4", True),
    "%": ("5", True),
    "!": ("1", True),
}


def qmp_type(monitor, text, *, enter=True):
    for ch in text:
        if ch in QCODE_MAP:
            qcode, shift = QCODE_MAP[ch]
            if shift:
                monitor.key("shift", qcode)
            else:
                monitor.key(qcode)
        elif ch.isupper():
            monitor.key("shift", ch.lower())
        else:
            monitor.key(ch)
        time.sleep(0.095)
    time.sleep(0.35)
    if enter:
        monitor.key("ret")
        time.sleep(0.25)


PROFILES = [
    {
        "lang": "en",
        "step1_downs": 0,
        "full_name": "Alice Test",
        "username": "alice",
        "hostname": "astra-en",
        "expected_locale": "en_US.UTF-8",
        "expected_xkb": "us",
        "expected_tz": "UTC",
    },
    {
        "lang": "uk",
        "step1_downs": 1,
        "full_name": "Danylo Test",
        "username": "danylo",
        "hostname": "astra-uk",
        "expected_locale": "uk_UA.UTF-8",
        "expected_xkb": "us,ua",
        "expected_tz": "Europe/Kyiv",
    },
    {
        "lang": "ru",
        "step1_downs": 2,
        "full_name": "Ilya Test",
        "username": "ilya",
        "hostname": "astra-ru",
        "expected_locale": "ru_RU.UTF-8",
        "expected_xkb": "us,ru",
        "expected_tz": "Europe/Moscow",
    },
]

TEST_PASSWORD = "AstraPass42"
WRONG_PASSWORD = "WrongPass99"


def stop_process(proc):
    if proc.poll() is None:
        proc.terminate()
        try:
            proc.wait(timeout=8)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()


def wait_for_exit(proc, timeout=90):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if proc.poll() is not None:
            return proc.returncode
        time.sleep(0.25)
    raise RuntimeError(f"QEMU did not exit within {timeout} s")


def base_qmp_cmd(args, variables, serial, qmp_sock, memory_mib=2048):
    cmd = [args.qemu]
    if args.qemu_data:
        cmd.extend(["-L", str(args.qemu_data)])
    cmd.extend([
        "-machine", "q35,accel=kvm:tcg",
        "-smp", "2", "-m", str(memory_mib),
        "-drive", drive(args.ovmf_code, "if=pflash,format=raw,readonly=on"),
        "-drive", drive(variables, "if=pflash,format=raw"),
        "-display", "none", "-nic", "none", "-no-reboot",
        "-serial", f"file:{serial}",
        "-vga", "none",
        "-device", "virtio-vga",
        "-device", "virtio-tablet-pci",
        "-qmp", f"unix:{qmp_sock},server=on,wait=off",
    ])
    return cmd


def rgb_at(frame, x, y):
    width, height, pixels = frame
    cx = max(0, min(width - 1, x))
    cy = max(0, min(height - 1, y))
    idx = (cy * width + cx) * 3
    return pixels[idx], pixels[idx + 1], pixels[idx + 2]


def session_screen_card_bottom(height):
    return height - max(height // 10, 68)


def session_submit_visible(frame):
    """Detect the accent button at the right of the bottom-center session card."""
    width, height, _ = frame
    cx = width // 2
    bottom = session_screen_card_bottom(height)
    for y in range(bottom - 130, bottom - 20, 4):
        colors = (rgb_at(frame, x, y) for x in range(cx + 100, cx + 151, 5))
        if sum(b >= 140 and b - g >= 53 and g - r >= 60 for r, g, b in colors) >= 6:
            return True
    return False


def session_error_visible(frame):
    """Detect the red icon in the alert at the bottom of the session card."""
    width, height, _ = frame
    cx = width // 2
    bottom = session_screen_card_bottom(height)
    for y in range(bottom - 84, bottom - 12, 2):
        for x in range(cx - 150, cx - 125, 2):
            r, g, b = rgb_at(frame, x, y)
            if r > 185 and g < 90 and b < 95:
                return True
    return False


def desktop_center_dark(frame):
    width, height, _ = frame
    return max(rgb_at(frame, width // 2, height // 2)) < 120


def wait_for_step_active(monitor, sample, win_x, win_y, step_index, timeout=15):
    """Wait until sidebar badge circle for step_index (0-based) turns #0088FF."""
    cx = win_x + 29
    cy = win_y + 46 + 42 + step_index * 34 + 15

    def active():
        frame = monitor.pixels(sample)
        r, g, b = rgb_at(frame, cx, cy)
        return r < 40 and g > 105 and b > 210

    wait_for(active, f"installer step {step_index + 1} active", timeout=timeout)


def wait_for_confirm_dialog(monitor, sample, win_x, win_y, timeout=15):
    """Wait until the modal dialog scrim dims the installer header area."""
    px = win_x + 40
    py = win_y + 20

    def dimmed():
        r, g, b = rgb_at(monitor.pixels(sample), px, py)
        return max(r, g, b) < 200

    wait_for(dimmed, "confirmation dialog scrim", timeout=timeout)


def wait_for_installer_step7(monitor, sample, win_x, win_y, timeout=360):
    """Wait until the bright blue Reboot button appears on Step 7 of astra-installer."""
    btn_x = win_x + 216 + 28 + 110
    btn_y = win_y + 46 + 20 + 38 + 24 + 125

    def step7_visible():
        frame = monitor.pixels(sample)
        for dy in (-10, 0, 12, 24):
            r, g, b = rgb_at(frame, btn_x, btn_y + dy)
            if r < 40 and g > 105 and b > 210:
                return True
        return False

    wait_for(step7_visible, "graphical installation completion screen", timeout=timeout)


def run_graphical_install(args, run_dir, profile, target_img, ovmf_vars, *, use_boot_next=False):
    lang = profile["lang"]
    serial = run_dir / f"serial-live-{lang}.log"
    serial.touch()
    sample = run_dir / f"probe-live-{lang}.ppm"
    result = {}

    with tempfile.TemporaryDirectory(prefix=f"astra-uj-live-{lang}-") as tmpdir, (
        run_dir / f"qemu-live-{lang}.log"
    ).open("wb") as qemu_log:
        qmp_sock = Path(tmpdir) / "qmp.sock"
        # With enough memory Archiso copies the image from USB to RAM by default.
        cmd = base_qmp_cmd(args, ovmf_vars, serial, qmp_sock, memory_mib=4096 if args.usb else 2048)
        cmd.extend([
            "-drive", drive(target_img, "if=none,id=target,format=raw"),
            "-device", "virtio-blk-pci,drive=target,serial=ASTRA-TARGET-01",
        ])
        if args.usb:
            # The alongside fixture uses UEFI BootNext to leave the existing BootOrder intact.
            usb = "usb-storage,drive=live"
            if not use_boot_next:
                usb += ",bootindex=1"
            cmd.extend([
                "-device", "qemu-xhci",
                "-drive", drive(args.iso, "if=none,id=live,format=raw,readonly=on"),
                "-device", usb,
            ])
            if not use_boot_next:
                cmd.extend(["-boot", "strict=on"])
        else:
            cmd.extend(["-cdrom", str(args.iso), "-boot", "order=d,strict=on"])
        proc = subprocess.Popen(cmd, stdout=qemu_log, stderr=subprocess.STDOUT)
        try:
            wait_for(lambda: qmp_sock.exists() or proc.poll() is not None, "live QMP socket")
            assert proc.poll() is None, f"live QEMU exited early: {proc.returncode}"
            with socket.socket(socket.AF_UNIX) as conn:
                conn.settimeout(15)
                conn.connect(str(qmp_sock))
                with conn.makefile("rwb") as stream:
                    monitor = Monitor(stream)
                    wait_for(
                        lambda: b"AstraOS Wayland ready (DRM)" in serial.read_bytes(),
                        f"DRM desktop ({lang})",
                        timeout=args.timeout,
                    )
                    wait_for(
                        lambda: b"AstraOS Installer ready" in serial.read_bytes(),
                        f"AstraOS Installer window ({lang})",
                        timeout=30,
                    )
                    time.sleep(0.4)
                    width, height, _ = monitor.pixels(sample)
                    win_x = (width - 900) // 2
                    win_y = (height - 640) // 2
                    next_x = win_x + 900 - 28 - 78
                    footer_y = win_y + 640 - 32

                    # Step 1: Language selection
                    for _ in range(profile["step1_downs"]):
                        monitor.key("down")
                        time.sleep(0.15)
                    monitor.call(
                        "screendump",
                        filename=str(run_dir / f"installer-step1-{lang}.png"),
                        format="png",
                    )
                    monitor.key("ret")
                    time.sleep(0.35)

                    # Step 2: Keyboard & Timezone (defaults match selected language)
                    monitor.pointer(width, height, next_x, footer_y)
                    time.sleep(0.1)
                    monitor.pointer(width, height, next_x, footer_y, True)
                    time.sleep(0.08)
                    monitor.pointer(width, height, next_x, footer_y, False)
                    time.sleep(0.35)

                    # Step 3: Target Disk (first eligible disk pre-selected)
                    if "alongside_gib" in profile:
                        x, y = win_x + 260, win_y + 144
                        monitor.pointer(width, height, x, y, True)
                        time.sleep(0.12)
                        monitor.pointer(width, height, x, y, False)
                        time.sleep(0.25)
                        qmp_type(monitor, str(profile["alongside_gib"]), enter=False)
                    monitor.call(
                        "screendump",
                        filename=str(run_dir / f"installer-step3-{lang}.png"),
                        format="png",
                    )
                    monitor.pointer(width, height, next_x, footer_y)
                    time.sleep(0.1)
                    monitor.pointer(width, height, next_x, footer_y, True)
                    time.sleep(0.08)
                    monitor.pointer(width, height, next_x, footer_y, False)
                    time.sleep(0.35)

                    # Step 4: User Account (Full Name focused initially)
                    qmp_type(monitor, profile["full_name"], enter=False)
                    monitor.key("tab")
                    time.sleep(0.2)
                    qmp_type(monitor, profile["username"], enter=False)
                    monitor.key("tab")
                    time.sleep(0.2)
                    monitor.key("ctrl", "a")
                    time.sleep(0.12)
                    monitor.key("backspace")
                    time.sleep(0.15)
                    qmp_type(monitor, profile["hostname"], enter=False)
                    monitor.key("tab")
                    time.sleep(0.2)
                    qmp_type(monitor, TEST_PASSWORD, enter=False)
                    monitor.key("tab")
                    time.sleep(0.25)
                    qmp_type(monitor, TEST_PASSWORD, enter=False)
                    time.sleep(0.6)
                    monitor.call(
                        "screendump",
                        filename=str(run_dir / f"installer-step4-{lang}.png"),
                        format="png",
                    )
                    monitor.pointer(width, height, next_x, footer_y)
                    time.sleep(0.15)
                    monitor.pointer(width, height, next_x, footer_y, True)
                    time.sleep(0.1)
                    monitor.pointer(width, height, next_x, footer_y, False)

                    # Step 5: Confirmation + Destructive Modal Dialog
                    wait_for_step_active(monitor, sample, win_x, win_y, 4, timeout=15)
                    time.sleep(0.25)
                    monitor.call(
                        "screendump",
                        filename=str(run_dir / f"installer-confirm-{lang}.png"),
                        format="png",
                    )
                    monitor.key("ret")
                    wait_for_confirm_dialog(monitor, sample, win_x, win_y, timeout=15)
                    time.sleep(0.3)
                    monitor.call(
                        "screendump",
                        filename=str(run_dir / f"installer-dialog-{lang}.png"),
                        format="png",
                    )
                    # Dialog focuses Cancel first -> Tab moves to Erase & Install
                    monitor.key("tab")
                    time.sleep(0.25)
                    monitor.key("ret")

                    # Step 6 -> Step 7: Wait for installation completion & reboot
                    wait_for_installer_step7(monitor, sample, win_x, win_y, timeout=360)
                    monitor.call(
                        "screendump",
                        filename=str(run_dir / f"installer-complete-{lang}.png"),
                        format="png",
                    )
                    monitor.key("ret")
                    rc = wait_for_exit(proc, timeout=90)
                    result["install_reboot_exit"] = rc
                    return result
        except Exception:
            if proc.poll() is None:
                try:
                    with socket.socket(socket.AF_UNIX) as conn:
                        conn.settimeout(3)
                        conn.connect(str(qmp_sock))
                        with conn.makefile("rwb") as stream:
                            Monitor(stream).call(
                                "screendump",
                                filename=str(run_dir / f"failure-live-{lang}.png"),
                                format="png",
                            )
                except OSError:
                    pass
            raise
        finally:
            stop_process(proc)


def wait_for_greeter_error(monitor, sample, timeout=15):
    wait_for(
        lambda: session_error_visible(monitor.pixels(sample)),
        "greeter error alert after wrong password",
        timeout=timeout,
    )


def run_installed_session(args, run_dir, profile, target_img, ovmf_vars):
    lang = profile["lang"]
    serial = run_dir / f"serial-installed-{lang}.log"
    serial.touch()
    sample = run_dir / f"probe-inst-{lang}.ppm"
    result = {}
    started = time.monotonic()

    with tempfile.TemporaryDirectory(prefix=f"astra-uj-inst-{lang}-") as tmpdir, (
        run_dir / f"qemu-installed-{lang}.log"
    ).open("wb") as qemu_log:
        qmp_sock = Path(tmpdir) / "qmp.sock"
        cmd = base_qmp_cmd(args, ovmf_vars, serial, qmp_sock)
        cmd.extend([
            "-drive", drive(target_img, "if=none,id=disk,format=raw"),
            "-device", "virtio-blk-pci,drive=disk,bootindex=1,serial=ASTRA-TARGET-01",
            "-boot", "strict=on",
        ])
        proc = subprocess.Popen(cmd, stdout=qemu_log, stderr=subprocess.STDOUT)
        try:
            wait_for(lambda: qmp_sock.exists() or proc.poll() is not None, "installed QMP socket")
            assert proc.poll() is None, f"installed QEMU exited early: {proc.returncode}"
            with socket.socket(socket.AF_UNIX) as conn:
                conn.settimeout(15)
                conn.connect(str(qmp_sock))
                with conn.makefile("rwb") as stream:
                    monitor = Monitor(stream)

                    # Wait for greeter login card to appear over wallpaper
                    wait_for(
                        lambda: session_submit_visible(monitor.pixels(sample)),
                        f"astra-greeter card ({lang})",
                        timeout=args.timeout,
                    )
                    result["cold_boot_seconds"] = round(time.monotonic() - started, 2)
                    time.sleep(0.3)
                    monitor.call(
                        "screendump",
                        filename=str(run_dir / f"greeter-{lang}.png"),
                        format="png",
                    )

                    # 1. Wrong password must show error and stay on greeter
                    qmp_type(monitor, WRONG_PASSWORD, enter=True)
                    wait_for_greeter_error(monitor, sample, timeout=20)
                    monitor.call(
                        "screendump",
                        filename=str(run_dir / f"greeter-error-{lang}.png"),
                        format="png",
                    )
                    assert session_submit_visible(monitor.pixels(sample)), (
                        "greeter vanished on wrong password"
                    )

                    # 2. Correct password logs in via greetd and hands off VT1 to user compositor
                    qmp_type(monitor, TEST_PASSWORD, enter=True)
                    wait_for(
                        lambda: (
                            not session_submit_visible(monitor.pixels(sample))
                            and desktop_center_dark(monitor.pixels(sample))
                        ),
                        f"greetd VT1 handoff to user session ({lang})",
                        timeout=30,
                    )
                    time.sleep(1.0)
                    desktop = monitor.pixels(run_dir / f"desktop-{lang}.ppm")

                    # 3. Launch astra-terminal via Super+Return and verify saved locale & XKB layout
                    monitor.key("meta_l", "ret")
                    bounds = wait_for(
                        lambda: window_bounds(desktop, monitor.pixels(sample)),
                        f"astra-terminal window in user session ({lang})",
                        timeout=20,
                    )
                    time.sleep(0.5)
                    result["terminal_bounds"] = list(bounds)
                    monitor.call(
                        "screendump",
                        filename=str(run_dir / f"session-terminal-{lang}.png"),
                        format="png",
                    )

                    verify_cmd = (
                        f"printf '%s\\n' '{TEST_PASSWORD}' | sudo -S sh -c "
                        f"'printf \"ASTRA_VERIFY_%s lang=%s xkb=%s\\n\" "
                        f"\"{lang}\" \"'$LANG'\" \"'$XKB_DEFAULT_LAYOUT'\" > /dev/ttyS0'"
                    )
                    qmp_type(monitor, verify_cmd, enter=True)
                    expected_line = (
                        f"ASTRA_VERIFY_{lang} lang={profile['expected_locale']} "
                        f"xkb={profile['expected_xkb']}"
                    ).encode("utf-8")
                    wait_for(
                        lambda: expected_line in serial.read_bytes(),
                        f"verified session env ({expected_line!r})",
                        timeout=25,
                    )
                    result["verified_env"] = expected_line.decode("utf-8")
                    if expected_root := profile.get("expected_root"):
                        qmp_type(
                            monitor,
                            f"printf '%s\\n' '{TEST_PASSWORD}' | sudo -S sh -c 'findmnt -n -o SOURCE / > /dev/ttyS0'",
                        )
                        wait_for(lambda: expected_root.encode() in serial.read_bytes(),
                                 f"mounted {expected_root} as root", timeout=15)
                        result["verified_root"] = expected_root

                    # 4. Clean poweroff from inside the graphical terminal
                    qmp_type(
                        monitor,
                        f"printf '%s\\n' '{TEST_PASSWORD}' | sudo -S poweroff",
                        enter=True,
                    )
                    result["poweroff_exit"] = wait_for_exit(proc, timeout=90)
                    return result
        except Exception:
            if proc.poll() is None:
                try:
                    with socket.socket(socket.AF_UNIX) as conn:
                        conn.settimeout(3)
                        conn.connect(str(qmp_sock))
                        with conn.makefile("rwb") as stream:
                            Monitor(stream).call(
                                "screendump",
                                filename=str(run_dir / f"failure-installed-{lang}.png"),
                                format="png",
                            )
                except OSError:
                    pass
            raise
        finally:
            stop_process(proc)


def main():
    args = ready_arguments(vm_arguments(__doc__))
    run_dir = Path(tempfile.mkdtemp(prefix="user-journey-", dir=args.artifacts)).resolve()
    result = {"passed": False, "languages": {}}
    started = time.monotonic()

    try:
        for profile in PROFILES:
            lang = profile["lang"]
            target_img = run_dir / f"target-{lang}.img"
            target_img.write_bytes(b"")
            with target_img.open("r+b") as f:
                f.truncate(12 * 1024 * 1024 * 1024)
            ovmf_vars = run_dir / f"OVMF_VARS_{lang}.fd"
            shutil.copyfile(args.ovmf_vars, ovmf_vars)
            try:
                install_res = run_graphical_install(args, run_dir, profile, target_img, ovmf_vars)
                session_res = run_installed_session(args, run_dir, profile, target_img, ovmf_vars)
                result["languages"][lang] = {
                    "install": install_res,
                    "session": session_res,
                }
            finally:
                if target_img.exists():
                    target_img.unlink()
        result["passed"] = True
    except Exception as error:
        result["error"] = str(error)

    result["seconds"] = round(time.monotonic() - started, 2)
    (run_dir / "result.json").write_text(json.dumps(result, indent=2) + "\n")
    print(
        f"{'User journey (en/uk/ru) passed' if result['passed'] else result['error']} "
        f"({result['seconds']} s) — {run_dir}"
    )
    return 0 if result["passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
