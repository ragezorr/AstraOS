#!/usr/bin/env python3
"""End-to-end Stage 4 VM test: panel, launcher, quick settings, files+terminal side-by-side,
live Light->Dark theme propagation, NetworkManager, PipeWire/WirePlumber, language change + relogin,
and ext-session-lock-v1 lock/unlock return."""

import json
import os
import shutil
import socket
import subprocess
import tempfile
import time
from pathlib import Path

from boot import drive, ready_arguments, vm_arguments
from graphics import Monitor, wait_for, window_bounds
from user_journey import (
    TEST_PASSWORD,
    WRONG_PASSWORD,
    greeter_signin_visible,
    rgb_at,
    run_graphical_install,
    stop_process,
)

PROFILE = {
    "lang": "en",
    "step1_downs": 0,
    "full_name": "Astra Desktop",
    "username": "astrauser",
    "hostname": "astra-desk",
    "expected_locale": "en_US.UTF-8",
    "expected_xkb": "us",
    "expected_tz": "UTC",
}

FULL_QCODE_MAP = {
    " ": ("spc", False),
    "-": ("minus", False),
    "_": ("minus", True),
    "=": ("equal", False),
    "+": ("equal", True),
    "/": ("slash", False),
    "?": ("slash", True),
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
    "[": ("bracket_left", False),
    "{": ("bracket_left", True),
    "]": ("bracket_right", False),
    "}": ("bracket_right", True),
    "`": ("grave_accent", False),
    "~": ("grave_accent", True),
    "!": ("1", True),
    "@": ("2", True),
    "#": ("3", True),
    "$": ("4", True),
    "%": ("5", True),
    "^": ("6", True),
    "&": ("7", True),
    "*": ("8", True),
    "(": ("9", True),
    ")": ("0", True),
}


def qmp_type_full(monitor, text, *, enter=True):
    for ch in text:
        if ch in FULL_QCODE_MAP:
            qcode, shift = FULL_QCODE_MAP[ch]
            if shift:
                monitor.key("shift", qcode)
            else:
                monitor.key(qcode)
        elif ch.isupper():
            monitor.key("shift", ch.lower())
        else:
            monitor.key(ch)
        time.sleep(0.085)
    time.sleep(0.30)
    if enter:
        monitor.key("ret")
        time.sleep(0.25)


def mean_luma(frame, x0, y0, x1, y1):
    width, height, pixels = frame
    x0 = max(0, min(width - 1, x0))
    x1 = max(x0 + 1, min(width, x1))
    y0 = max(0, min(height - 1, y0))
    y1 = max(y0 + 1, min(height, y1))
    total = 0
    count = 0
    for y in range(y0, y1, 2):
        row = y * width * 3
        for x in range(x0, x1, 2):
            i = row + x * 3
            total += pixels[i] + pixels[i + 1] + pixels[i + 2]
            count += 3
    return total / max(1, count)


def lock_unlock_visible(frame):
    """Detect the centered astra-shell --lock Unlock button (#0088FF/#0091FF)."""
    width, height, _ = frame
    cx = width // 2
    for y in range(height // 2 + 30, height // 2 + 160, 4):
        for x in range(cx - 100, cx + 101, 10):
            r, g, b = rgb_at(frame, x, y)
            if r < 40 and g > 105 and b > 210:
                return True
    return False


def lock_error_visible(frame):
    """Detect the red AlertKind::Error icon inside the lock card."""
    width, height, _ = frame
    cx = width // 2
    for y in range(height // 2 + 20, height // 2 + 125, 2):
        for x in range(cx - 175, cx - 120, 2):
            r, g, b = rgb_at(frame, x, y)
            if r > 185 and g < 90 and b < 95:
                return True
    return False


def desktop_qmp_cmd(args, variables, serial, qmp_sock, disk_img):
    cmd = [args.qemu]
    if args.qemu_data:
        cmd.extend(["-L", str(args.qemu_data)])
    cmd.extend([
        "-machine", "q35,accel=kvm:tcg",
        "-smp", "2", "-m", "2048",
        "-drive", drive(args.ovmf_code, "if=pflash,format=raw,readonly=on"),
        "-drive", drive(variables, "if=pflash,format=raw"),
        "-display", "none", "-no-reboot",
        "-serial", f"file:{serial}",
        "-vga", "none",
        "-device", "virtio-vga",
        "-device", "virtio-tablet-pci",
        "-device", "intel-hda",
        "-device", "hda-duplex",
        "-nic", "user,model=virtio-net-pci",
        "-drive", drive(disk_img, "if=none,id=target,format=raw"),
        "-device", "virtio-blk-pci,drive=target,serial=ASTRA-DESK-01,bootindex=1",
        "-qmp", f"unix:{qmp_sock},server=on,wait=off",
    ])
    return cmd


def run_installed_desktop_checks(args, disk_img, run_dir):
    variables = run_dir / "OVMF_VARS_desktop.fd"
    shutil.copyfile(args.ovmf_vars, variables)
    serial = run_dir / "desktop-serial.log"
    serial.touch()
    sample = run_dir / "probe.ppm"
    metrics = {}

    with tempfile.TemporaryDirectory(prefix="astra-desk-qmp-") as qmp_dir, (
        run_dir / "desktop-qemu.log"
    ).open("wb") as log:
        qmp_sock = Path(qmp_dir) / "qmp.sock"
        cmd = desktop_qmp_cmd(args, variables, serial, qmp_sock, disk_img)
        started = time.monotonic()
        proc = subprocess.Popen(cmd, stdout=log, stderr=subprocess.STDOUT)
        try:
            wait_for(qmp_sock.exists, "desktop QMP socket", 30)
            with socket.socket(socket.AF_UNIX) as sock:
                sock.settimeout(20)
                sock.connect(str(qmp_sock))
                with sock.makefile("rwb") as stream:
                    mon = Monitor(stream)

                    # 1. Cold boot to astra-greeter
                    wait_for(
                        lambda: greeter_signin_visible(mon.pixels(sample)),
                        "astra-greeter after cold boot",
                        120,
                    )
                    metrics["cold_boot_greeter_s"] = round(time.monotonic() - started, 2)
                    mon.call("screendump", filename=str(run_dir / "01-greeter.png"), format="png")

                    # 2. Login via greetd into desktop with astra-shell top panel
                    login_t0 = time.monotonic()
                    qmp_type_full(mon, TEST_PASSWORD)
                    wait_for(
                        lambda: not greeter_signin_visible(mon.pixels(sample)),
                        "greeter to hand off to desktop",
                        30,
                    )
                    wait_for(
                        lambda: mean_luma(mon.pixels(sample), 400, 4, 880, 36) > 160,
                        "astra-shell light top panel to render",
                        30,
                    )
                    metrics["login_to_panel_s"] = round(time.monotonic() - login_t0, 2)
                    mon.call("screendump", filename=str(run_dir / "02-desktop-panel.png"), format="png")
                    base_frame = mon.pixels(run_dir / "desktop-base.ppm")

                    # 3. Launcher overlay via Super+Space then Esc
                    mon.key("meta_l", "spc")
                    wait_for(
                        lambda: mean_luma(mon.pixels(sample), 460, 100, 820, 380) > 150,
                        "launcher overlay to appear",
                        15,
                    )
                    mon.call("screendump", filename=str(run_dir / "03-launcher.png"), format="png")
                    mon.key("esc")
                    time.sleep(0.6)

                    # 4. Open terminal via Super+Return and check NetworkManager + PipeWire/WirePlumber + RAM
                    mon.key("meta_l", "ret")
                    term_bounds = wait_for(
                        lambda: window_bounds(base_frame, mon.pixels(sample)),
                        "astra-terminal window",
                        20,
                    )
                    time.sleep(0.8)

                    # Check NetworkManager, PipeWire/WirePlumber volume + mute, and create test folder
                    qmp_type_full(mon, "mkdir -p ~/Test_Kyiv_2026 && echo AstraOK > ~/Test_Kyiv_2026/note.txt")
                    qmp_type_full(mon, "nmcli -t -f STATE general > /tmp/nm.txt; nmcli -t -f DEVICE,TYPE device >> /tmp/nm.txt")
                    qmp_type_full(mon, "wpctl get-volume @DEFAULT_AUDIO_SINK@ > /tmp/pw0.txt 2>&1; wpctl set-volume @DEFAULT_AUDIO_SINK@ 0.55 && wpctl set-mute @DEFAULT_AUDIO_SINK@ 1 && wpctl get-volume @DEFAULT_AUDIO_SINK@ > /tmp/pw.txt && wpctl set-mute @DEFAULT_AUDIO_SINK@ 0")
                    qmp_type_full(mon, "grep -qi connected /tmp/nm.txt && grep -q 0.55 /tmp/pw.txt && grep -q MUTED /tmp/pw.txt && (tput setab 2; clear) || (tput setab 1; clear)")

                    w, h = base_frame[:2]
                    cx = (term_bounds[0] + term_bounds[2]) // 2
                    cy = (term_bounds[1] + term_bounds[3]) // 2

                    def term_color():
                        px = mon.pixels(sample)[2]
                        idx = (cy * w + cx) * 3
                        r, g, b = px[idx], px[idx + 1], px[idx + 2]
                        if g > 110 and g > r + 40 and g > b + 40:
                            return "green"
                        if r > 130 and r > g + 50 and r > b + 50:
                            return "red"
                        return None

                    status = wait_for(term_color, "NetworkManager + PipeWire/WirePlumber check result", 35)
                    mon.call("screendump", filename=str(run_dir / "04-services-check.png"), format="png")
                    if status != "green":
                        qmp_type_full(mon, "tput sgr0; clear; cat /tmp/nm.txt; echo ---; cat /tmp/pw0.txt; cat /tmp/pw.txt; wpctl status | head -n 15")
                        time.sleep(1.2)
                        mon.call("screendump", filename=str(run_dir / "04-services-debug.png"), format="png")
                        raise RuntimeError("NetworkManager or PipeWire/WirePlumber check failed inside installed VM")
                    metrics["network_and_audio"] = True

                    # 5. Open astra-files alongside astra-terminal & test live Light -> Dark theme propagation
                    qmp_type_full(mon, "tput sgr0; clear; free -m; cat /tmp/nm.txt; cat /tmp/pw.txt")
                    time.sleep(0.5)
                    qmp_type_full(mon, "astra-files ~/Test_Kyiv_2026 &")
                    time.sleep(1.5)
                    mon.call("screendump", filename=str(run_dir / "05-side-by-side-light.png"), format="png")
                    light_panel_luma = mean_luma(mon.pixels(sample), 400, 4, 880, 36)
                    metrics["light_panel_luma"] = round(light_panel_luma, 1)

                    # Open a fresh focused terminal and switch appearance.toml live to dark + reduced_motion
                    mon.key("meta_l", "ret")
                    time.sleep(0.9)
                    qmp_type_full(mon, "mkdir -p ~/.config/astraos")
                    qmp_type_full(mon, 'printf "theme = \\"dark\\"\\nreduced_motion = true\\nreduced_transparency = false\\n" > ~/.config/astraos/appearance.toml')
                    wait_for(
                        lambda: mean_luma(mon.pixels(sample), 400, 4, 880, 36) < 75,
                        "open panel & windows to switch live to dark theme",
                        15,
                    )
                    time.sleep(0.6)
                    mon.call("screendump", filename=str(run_dir / "06-side-by-side-dark.png"), format="png")
                    dark_panel_luma = mean_luma(mon.pixels(sample), 400, 4, 880, 36)
                    metrics["dark_panel_luma"] = round(dark_panel_luma, 1)
                    metrics["live_theme_switch"] = light_panel_luma > 160 and dark_panel_luma < 75

                    # 6. Quick Settings sheet via astra-shell --ctl quick-settings, then Esc
                    qmp_type_full(mon, "astra-shell --ctl quick-settings")
                    time.sleep(1.2)
                    mon.call("screendump", filename=str(run_dir / "06b-quick-settings.png"), format="png")
                    mon.key("esc")
                    time.sleep(0.6)

                    # 7. Session Lock (Super+L): wrong password stays locked, valid password unlocks back to desktop
                    mon.key("meta_l", "l")
                    wait_for(
                        lambda: lock_unlock_visible(mon.pixels(sample)),
                        "ext-session-lock-v1 lock screen card",
                        15,
                    )
                    mon.call("screendump", filename=str(run_dir / "07-lock-screen.png"), format="png")

                    # Wrong password rejected while locked
                    qmp_type_full(mon, WRONG_PASSWORD)
                    wait_for(
                        lambda: lock_error_visible(mon.pixels(sample)),
                        "wrong-password alert on lock screen",
                        15,
                    )
                    mon.call("screendump", filename=str(run_dir / "08-lock-wrong-pass.png"), format="png")

                    # Valid password unlocks cleanly back to desktop
                    qmp_type_full(mon, TEST_PASSWORD)
                    wait_for(
                        lambda: not lock_unlock_visible(mon.pixels(sample)),
                        "lock screen to unlock back to desktop",
                        20,
                    )
                    time.sleep(0.8)
                    mon.call("screendump", filename=str(run_dir / "09-after-unlock.png"), format="png")
                    metrics["lock_and_unlock"] = True

                    # 8. Language switch (en -> uk) + Logout via astra-shell --ctl logout -> Relogin -> verify LANG & XKB & persisted file
                    qmp_type_full(mon, 'printf "LANG=uk_UA.UTF-8\\nXKB_DEFAULT_LAYOUT=us,ua\\nXKB_DEFAULT_OPTIONS=grp:alt_shift_toggle\\n" > ~/.config/astraos/session.env')
                    qmp_type_full(mon, "astra-shell --ctl logout")
                    wait_for(
                        lambda: greeter_signin_visible(mon.pixels(sample)),
                        "greetd to return to astra-greeter after logout",
                        30,
                    )
                    mon.call("screendump", filename=str(run_dir / "10-relogin-greeter.png"), format="png")

                    # Log back in
                    qmp_type_full(mon, TEST_PASSWORD)
                    wait_for(
                        lambda: not greeter_signin_visible(mon.pixels(sample)),
                        "relogin into UK desktop",
                        30,
                    )
                    time.sleep(1.5)
                    mon.key("meta_l", "ret")
                    time.sleep(1.0)
                    qmp_type_full(mon, 'test "$LANG" = "uk_UA.UTF-8" && test "$XKB_DEFAULT_LAYOUT" = "us,ua" && grep -q AstraOK ~/Test_Kyiv_2026/note.txt && (tput setab 2; clear) || (tput setab 1; clear)')
                    status2 = wait_for(term_color, "UK language & file persistence after relogin", 25)
                    mon.call("screendump", filename=str(run_dir / "11-after-relogin-uk.png"), format="png")
                    if status2 != "green":
                        raise RuntimeError("Language switch or file persistence check failed after relogin")
                    metrics["language_switch_and_relogin"] = True

        finally:
            stop_process(proc)

    return metrics


def main():
    parser = vm_arguments(__doc__)
    args = ready_arguments(parser)
    run_dir = Path(tempfile.mkdtemp(prefix="desktop-", dir=args.artifacts)).resolve()
    result = {"passed": False, "iso": str(args.iso)}
    started = time.monotonic()

    try:
        disk_img = run_dir / "desktop-disk.img"
        ovmf_vars = run_dir / "OVMF_VARS_live.fd"
        shutil.copyfile(args.ovmf_vars, ovmf_vars)
        subprocess.run(["truncate", "-s", "12G", str(disk_img)], check=True)
        install_metrics = run_graphical_install(args, run_dir, PROFILE, disk_img, ovmf_vars)
        result["install"] = install_metrics
        desktop_metrics = run_installed_desktop_checks(args, disk_img, run_dir)
        result["desktop"] = desktop_metrics
        result["passed"] = True
    except Exception as err:
        result["error"] = str(err)
    finally:
        result["total_seconds"] = round(time.monotonic() - started, 2)
        disk_img = run_dir / "desktop-disk.img"
        if disk_img.exists():
            try:
                os.remove(disk_img)
            except OSError:
                pass

    (run_dir / "result.json").write_text(json.dumps(result, indent=2) + "\n")
    print(f"{'Stage 4 desktop VM test PASSED' if result['passed'] else result.get('error')} — {run_dir}")
    return 0 if result["passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
