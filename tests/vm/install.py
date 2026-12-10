#!/usr/bin/env python3
"""Verify offline disk installation, cancel, failure recovery, and installed disk boot in QEMU/OVMF."""

import hashlib
import json
import os
import re
import shutil
import socket
import subprocess
import tempfile
import time
import tomllib
from pathlib import Path

from boot import drive, ready_arguments, vm_arguments


class SerialConsole:
    def __init__(self, sock_path, log_path):
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.settimeout(0.25)
        self.sock.connect(str(sock_path))
        self.log = log_path.open("ab")
        self.buffer = bytearray()
        self.cmd_seq = 0

    def close(self):
        try:
            self.sock.close()
        finally:
            self.log.close()

    def _pump(self):
        try:
            chunk = self.sock.recv(4096)
            if chunk:
                self.log.write(chunk)
                self.log.flush()
                self.buffer.extend(chunk)
                return True
        except TimeoutError:
            pass
        return False

    def send(self, text):
        self.sock.sendall(text.encode("utf-8"))

    def wait_for(self, pattern, timeout=60, start_at=0):
        regex = re.compile(pattern) if isinstance(pattern, bytes) else re.compile(pattern.encode("utf-8"))
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            text = bytes(self.buffer[start_at:])
            match = regex.search(text)
            if match:
                return start_at + match.end(), match
            if not self._pump():
                time.sleep(0.05)
        tail = bytes(self.buffer[-2000:]).decode("utf-8", errors="replace")
        raise RuntimeError(f"Timed out waiting for {pattern!r}. Tail:\n{tail}")

    def run(self, command, timeout=180):
        self.cmd_seq += 1
        seq = self.cmd_seq
        begin_marker = f"__ASTRA_BEGIN_{seq}__"
        end_marker = f"__ASTRA_END_{seq}__:"
        start_pos = len(self.buffer)
        self.send(
            f"printf '{begin_marker}\\n'; {command}; printf '\\n{end_marker}%d\\n' $?\n"
        )
        begin_bytes = (begin_marker + "\r\n").encode("utf-8")
        begin_alt = (begin_marker + "\n").encode("utf-8")
        deadline = time.monotonic() + timeout
        begin_idx = None
        end_re = re.compile(re.escape(end_marker.encode("utf-8")) + rb"(\d+)\r?\n")

        while time.monotonic() < deadline:
            chunk = bytes(self.buffer[start_pos:])
            if begin_idx is None:
                pos = chunk.find(begin_bytes)
                if pos != -1:
                    begin_idx = start_pos + pos + len(begin_bytes)
                else:
                    pos = chunk.find(begin_alt)
                    if pos != -1:
                        begin_idx = start_pos + pos + len(begin_alt)
            if begin_idx is not None:
                m = end_re.search(bytes(self.buffer[begin_idx:]))
                if m:
                    output = bytes(self.buffer[begin_idx : begin_idx + m.start()]).decode(
                        "utf-8", errors="replace"
                    )
                    return int(m.group(1)), output.replace("\r\n", "\n")
            if not self._pump():
                time.sleep(0.05)

        tail = bytes(self.buffer[-2500:]).decode("utf-8", errors="replace")
        raise RuntimeError(f"Command timed out ({command}):\n{tail}")


def wait_for_path(path, process, timeout=15):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if path.exists():
            return
        if process.poll() is not None:
            raise RuntimeError(f"QEMU exited early with code {process.returncode}")
        time.sleep(0.1)
    raise RuntimeError(f"Timed out waiting for socket {path}")


def stop_qemu(process):
    if process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=10)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()


def wait_for_poweroff(console, process, timeout=120):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        console._pump()
        if process.poll() is not None:
            return
        time.sleep(0.05)
    raise RuntimeError(f"QEMU did not power off within {timeout} s")


def build_base_cmd(args, ovmf_vars, serial_sock, memory_mib=2048):
    cmd = [args.qemu]
    if args.qemu_data:
        cmd.extend(["-L", str(args.qemu_data)])
    cmd.extend([
        "-machine", "q35,accel=kvm:tcg",
        "-smp", "2", "-m", str(memory_mib),
        "-drive", drive(args.ovmf_code, "if=pflash,format=raw,readonly=on"),
        "-drive", drive(ovmf_vars, "if=pflash,format=raw"),
        "-display", "none", "-monitor", "none", "-nic", "none", "-no-reboot",
        "-serial", f"unix:{serial_sock},server=on,wait=off",
    ])
    return cmd


def create_disk(path, size_bytes, sentinel=False):
    with path.open("wb") as f:
        if sentinel:
            block = (b"ASTRA_KEEP_SENTINEL_DATA_DO_NOT_OVERWRITE_0123456789ABCDEF" * 70000)[
                : 4 * 1024 * 1024
            ]
            f.write(block)
        f.truncate(size_bytes)


def sha256_head(path, length=4 * 1024 * 1024):
    with path.open("rb") as f:
        return hashlib.sha256(f.read(length)).hexdigest()


def run_live_phase(args, run_dir, target_img, keep_img, small_img, ovmf_vars):
    sock_path = run_dir / "live.sock"
    cmd = build_base_cmd(args, ovmf_vars, sock_path, memory_mib=4096 if args.copy_to_ram else 2048)
    live_usb = None
    if args.copy_to_ram:
        # Boot through GRUB with Archiso's default policy on a writable USB large enough to install onto.
        live_usb = run_dir / "live-usb.img"
        shutil.copyfile(args.iso, live_usb)
        with live_usb.open("r+b") as image:
            image.truncate(12 * 1024**3)
    if args.cd:
        cmd.extend(["-cdrom", str(args.iso.resolve()), "-boot", "order=d,strict=on"])
    else:
        live_drive = "if=none,id=live,format=raw"
        if live_usb is None:
            live_drive += ",readonly=on"
        cmd.extend([
            "-device", "qemu-xhci",
            "-drive", drive(live_usb or args.iso, live_drive),
            "-device", "usb-storage,drive=live,bootindex=1",
            "-boot", "strict=on",
        ])
    cmd.extend([
        "-drive", drive(target_img, "if=none,id=target,format=raw"),
        "-device", "virtio-blk-pci,drive=target,serial=ASTRA-TARGET-01",
        "-drive", drive(keep_img, "if=none,id=keep,format=raw"),
        "-device", "virtio-blk-pci,drive=keep,serial=ASTRA-KEEP-02",
        "-drive", drive(small_img, "if=none,id=small,format=raw"),
        "-device", "virtio-blk-pci,drive=small,serial=ASTRA-SMALL-03",
    ])

    with (run_dir / "qemu-live.log").open("wb") as qemu_log:
        proc = subprocess.Popen(cmd, stdout=qemu_log, stderr=subprocess.STDOUT)
        try:
            wait_for_path(sock_path, proc)
            console = SerialConsole(sock_path, run_dir / "serial-live.log")
            try:
                pos, _ = console.wait_for(rb"AstraOS \d+\.\d+\.\d+ \(UEFI\)", timeout=args.timeout)
                console.wait_for(rb"root@astraos|astraos login:", timeout=60, start_at=pos)
                time.sleep(0.5)
                console.send("set +H\n")
                time.sleep(0.2)
                rc, live_machine_id = console.run("cat /etc/machine-id")
                assert rc == 0, f"failed reading live machine-id: {live_machine_id}"
                live_machine_id = live_machine_id.strip()
                assert len(live_machine_id) == 32, f"unexpected live machine-id: {live_machine_id}"
                if args.copy_to_ram:
                    rc, layout = console.run(
                        "findmnt --mountpoint /run/archiso/copytoram && "
                        "test -f /run/archiso/copytoram/airootfs.sfs && "
                        "! mountpoint -q /run/archiso/bootmnt"
                    )
                    assert rc == 0, f"expected Archiso to copy the image to RAM: {layout}"

                # 1. Disk discovery & safety classification
                rc, disks_toml = console.run("astra-installer disks --format toml")
                assert rc == 0, f"disks command failed: {disks_toml}"
                parsed_disks = tomllib.loads(disks_toml)["disks"]
                by_serial = {d.get("serial"): d for d in parsed_disks}
                target_disk = by_serial["ASTRA-TARGET-01"]
                keep_disk = by_serial["ASTRA-KEEP-02"]
                small_disk = by_serial["ASTRA-SMALL-03"]
                assert target_disk["eligible"] is True, target_disk
                assert keep_disk["eligible"] is True, keep_disk
                assert small_disk["eligible"] is False and "too-small" in small_disk["reject_reasons"], small_disk
                live_disks = [d for d in parsed_disks if d["is_live_media"]]
                if args.copy_to_ram:
                    usb_disks = [d for d in parsed_disks if d["transport"] == "usb"]
                    assert len(usb_disks) == 1, parsed_disks
                    assert usb_disks[0].get("reject_reasons") == ["live-media"], usb_disks[0]
                assert len(live_disks) >= 1 and all(not d["eligible"] for d in live_disks), live_disks
                live_dev = live_disks[0]["device_path"]
                target_dev = target_disk["device_path"]
                small_dev = small_disk["device_path"]

                # 2. Preview rejects live and small disks, succeeds on target disk
                rc, _ = console.run(f"astra-installer preview --disk {live_dev} --username danylo")
                assert rc != 0, "preview must reject live disk"
                rc, _ = console.run(f"astra-installer preview --disk {small_dev} --username danylo")
                assert rc != 0, "preview must reject small disk"
                rc, preview_out = console.run(
                    f"astra-installer preview --disk {target_dev} --language uk --username danylo"
                )
                assert rc == 0, f"preview failed: {preview_out}"
                assert target_disk["disk_id"] in preview_out, preview_out
                assert target_disk["model"] in preview_out, preview_out
                assert "ПОПЕРЕДЖЕННЯ" in preview_out, preview_out

                # 3. Cancel before write (stdin 'n', password via fd 3)
                rc, cancel_out = console.run(
                    f"exec 3<<<'AstraTestPass!42'; printf 'n\\n' | astra-installer install "
                    f"--disk {target_dev} --language uk --username danylo --password-fd 3"
                )
                assert rc == 2, f"expected cancel exit 2, got {rc}: {cancel_out}"
                assert "disk_state=untouched" in cancel_out, cancel_out
                rc, zero_check = console.run(f"cmp -n 2097152 {target_dev} /dev/zero")
                assert rc == 0, f"target disk was modified despite cancel: {zero_check}"

                # 4. Injected failure after write begins + cleanup verification
                rc, fail_out = console.run(
                    f"exec 3<<<'AstraTestPass!42'; ASTRA_INSTALL_FAIL_STAGE=extract "
                    f"astra-installer install --disk {target_dev} --language en --username danylo "
                    f"--yes --password-fd 3 2>&1"
                )
                assert rc != 0, "injected failure unexpectedly succeeded"
                assert "disk_state=modified-incomplete" in fail_out, fail_out
                rc, leftover_mounts = console.run("findmnt | grep astra-install || true")
                assert rc == 0 and leftover_mounts.strip() == "", f"leftover mounts: {leftover_mounts}"
                rc, leftover_dirs = console.run("ls -d /run/astra-install* 2>/dev/null || true")
                assert rc == 0 and leftover_dirs.strip() == "", f"leftover dirs: {leftover_dirs}"

                # 5. Clean re-installation as unprivileged 'astra' user
                install_cmd = (
                    "su -s /bin/bash astra -c "
                    f"\"exec 3<<<'AstraTestPass!42'; astra-installer install "
                    f"--disk {target_dev} --language uk --locale uk_UA.UTF-8 "
                    f"--keymap us,ua --timezone Europe/Kyiv --hostname astra-test "
                    f"--username danylo --full-name 'Danylo Test' --yes --password-fd 3 2>&1\""
                )
                rc, install_out = console.run(install_cmd, timeout=300)
                assert rc == 0, f"clean re-install failed (rc={rc}):\n{install_out}"
                assert "disk_state=installed" in install_out, install_out
                assert "AstraTestPass!42" not in install_out, "password leaked into installer output"

                m = re.search(r"machine_id=([0-9a-f]{32})", install_out)
                assert m, f"missing machine_id in installer output:\n{install_out}"
                installed_machine_id = m.group(1)
                assert installed_machine_id != live_machine_id, "installed machine-id matches live"

                rc, journal_hits = console.run(
                    "journalctl -b --no-pager | grep -F 'AstraTestPass!42' || true"
                )
                assert rc == 0 and journal_hits.strip() == "", f"password leaked to journal: {journal_hits}"

                rc, leftover_mounts = console.run("findmnt | grep astra-install || true")
                assert rc == 0 and leftover_mounts.strip() == "", f"leftover mounts after install: {leftover_mounts}"

                console.send("poweroff\n")
                wait_for_poweroff(console, proc, timeout=120)
                return {
                    "live_machine_id": live_machine_id,
                    "installed_machine_id": installed_machine_id,
                    "target_dev": target_dev,
                    "live_dev": live_dev,
                    "copied_live_image_to_ram": args.copy_to_ram,
                }
            finally:
                console.close()
        finally:
            stop_qemu(proc)


def run_installed_boot_phase(args, run_dir, target_img, ovmf_vars, installed_machine_id, label):
    sock_path = run_dir / f"{label}.sock"
    cmd = build_base_cmd(args, ovmf_vars, sock_path)
    cmd.extend([
        "-drive", drive(target_img, "if=none,id=disk,format=raw"),
        "-device", "virtio-blk-pci,drive=disk,bootindex=1,serial=ASTRA-TARGET-01",
        "-boot", "strict=on",
    ])

    with (run_dir / f"qemu-{label}.log").open("wb") as qemu_log:
        proc = subprocess.Popen(cmd, stdout=qemu_log, stderr=subprocess.STDOUT)
        try:
            wait_for_path(sock_path, proc)
            console = SerialConsole(sock_path, run_dir / f"serial-{label}.log")
            try:
                pos, _ = console.wait_for(rb"astra-test login:", timeout=args.timeout)
                if label == "installed-fresh-nvram":
                    return {"fresh_nvram_login": True}

                # Wrong password must be rejected
                console.send("danylo\n")
                pos, _ = console.wait_for(r"(Password|Пароль):", timeout=15, start_at=pos)
                console.send("WrongPassword!99\n")
                pos, _ = console.wait_for(r"(Login incorrect|Некоректний вхід)", timeout=20, start_at=pos)
                pos, _ = console.wait_for(r"astra-test (login|користувач):", timeout=20, start_at=pos)

                # Valid login
                console.send("danylo\n")
                pos, _ = console.wait_for(r"(Password|Пароль):", timeout=15, start_at=pos)
                console.send("AstraTestPass!42\n")
                console.wait_for(rb"\[danylo@astra-test", timeout=20, start_at=pos)
                time.sleep(0.3)
                console.send("set +H\n")
                time.sleep(0.2)

                checks = [
                    ("hostname", "uname -n && cat /etc/hostname", lambda out: out.strip().splitlines() == ["astra-test", "astra-test"]),
                    ("machine_id", "cat /etc/machine-id", lambda out: out.strip() == installed_machine_id),
                    ("root_fs", "findmnt -n -o FSTYPE /", lambda out: out.strip() == "ext4"),
                    ("efi_fs", "findmnt -n -o FSTYPE /boot/efi", lambda out: out.strip() == "vfat"),
                    ("fstab", "cat /etc/fstab", lambda out: "UUID=" in out and "/boot/efi" in out),
                    ("locale_conf", "cat /etc/locale.conf", lambda out: out.strip() == "LANG=uk_UA.UTF-8"),
                    ("locale_a", "locale -a", lambda out: "uk_UA.utf8" in out and "en_US.utf8" in out),
                    ("localtime", "readlink -f /etc/localtime", lambda out: out.strip() == "/usr/share/zoneinfo/Europe/Kyiv"),
                    (
                        "system_toml",
                        "cat /etc/astraos/system.toml",
                        lambda out: 'language = "uk"' in out
                        and 'locale = "uk_UA.UTF-8"' in out
                        and 'xkb_layout = "us,ua"' in out
                        and 'timezone = "Europe/Kyiv"' in out,
                    ),
                    ("groups", "id", lambda out: "wheel" in out and "seat" in out),
                    ("no_live_user", "! id astra 2>/dev/null", lambda _out: True),
                    (
                        "no_live_files",
                        "! test -e /etc/sudoers.d/90-astra-live-installer "
                        "&& ! test -e /etc/systemd/system/astra-live-ready.service "
                        "&& ! test -e /etc/systemd/system/astra-live-graphical.service "
                        "&& ! test -e /etc/systemd/system/astra-live-setup.service "
                        "&& ! test -e /etc/systemd/system/astra-live-serial.service "
                        "&& ! test -e /etc/mkinitcpio.conf.d/archiso.conf "
                        "&& ! test -e /usr/share/astraos/live "
                        "&& ! test -e /usr/share/applications/astra-installer.desktop",
                        lambda _out: True,
                    ),
                    ("pacman_offline", "pacman -Q base linux grub greetd networkmanager pipewire wireplumber", lambda out: "linux " in out and "grub " in out and "greetd " in out and "networkmanager " in out and "pipewire " in out and "wireplumber " in out),
                    ("astra_info", "astra-info", lambda out: bool(re.fullmatch(r"AstraOS \d+\.\d+\.\d+ \(UEFI\)", out.strip()))),
                    ("greetd_cfg", "cat /etc/greetd/config.toml", lambda out: "/usr/bin/astra-greeter-session" in out and 'user = "greeter"' in out),
                    ("appearance_toml", "cat /etc/astraos/appearance.toml", lambda out: 'theme = "light"' in out),
                    ("greetd_enabled", "systemctl is-enabled greetd.service", lambda out: out.strip() == "enabled"),
                    ("nm_enabled", "systemctl is-enabled NetworkManager.service", lambda out: out.strip() == "enabled"),
                    ("greeter_groups", "id greeter", lambda out: "seat" in out and "video" in out),
                    (
                        "sudo_root",
                        "printf '%s\\n' 'AstraTestPass!42' | sudo -S -p '' id -u 2>/dev/null",
                        lambda out: re.sub(r"\x1b\][^\x1b]*\x1b\\", "", out).strip() == "0",
                    ),
                    ("no_install_tmp", "ls -d /run/astra-install* /tmp/*astra-install* /var/tmp/*astra-install* 2>/dev/null || true", lambda out: out.strip() == ""),
                ]

                verified = {}
                for name, cmd_str, predicate in checks:
                    rc, out = console.run(cmd_str)
                    assert rc == 0, f"check {name} failed (rc={rc}): {out}"
                    assert predicate(out), f"check {name} predicate failed: {out!r}"
                    verified[name] = out.strip()

                console.send("printf '%s\\n' 'AstraTestPass!42' | sudo -S -p '' poweroff\n")
                wait_for_poweroff(console, proc, timeout=120)
                return verified
            finally:
                console.close()
        finally:
            stop_qemu(proc)


def main():
    parser = vm_arguments(__doc__)
    parser.add_argument("--cd", action="store_true", help="boot the ISO as a virtual CD-ROM")
    parser.add_argument("--copy-to-ram", action="store_true", help="exercise the default RAM copy from a writable USB")
    args = ready_arguments(parser)
    if args.cd and (args.usb or args.copy_to_ram):
        parser.error("--cd cannot be used with --usb or --copy-to-ram")
    run_dir = Path(tempfile.mkdtemp(prefix="install-", dir=args.artifacts)).resolve()
    target_img = run_dir / "target.img"
    keep_img = run_dir / "keep.img"
    small_img = run_dir / "small.img"
    create_disk(target_img, 12 * 1024 * 1024 * 1024, sentinel=False)
    create_disk(keep_img, 10 * 1024 * 1024 * 1024, sentinel=True)
    create_disk(small_img, 2 * 1024 * 1024 * 1024, sentinel=False)
    keep_before = sha256_head(keep_img)

    ovmf_vars = run_dir / "OVMF_VARS.fd"
    shutil.copyfile(args.ovmf_vars, ovmf_vars)

    result = {"passed": False, "keep_sha256_before": keep_before}
    started = time.monotonic()
    try:
        live_summary = run_live_phase(args, run_dir, target_img, keep_img, small_img, ovmf_vars)
        keep_after = sha256_head(keep_img)
        assert keep_before == keep_after, "second disk content changed during installation!"
        result["keep_sha256_after"] = keep_after
        result["live"] = live_summary

        boot_summary = run_installed_boot_phase(
            args,
            run_dir,
            target_img,
            ovmf_vars,
            live_summary["installed_machine_id"],
            "installed",
        )
        result["installed_boot"] = boot_summary

        fresh_vars = run_dir / "OVMF_VARS_fresh.fd"
        shutil.copyfile(args.ovmf_vars, fresh_vars)
        fresh_summary = run_installed_boot_phase(
            args,
            run_dir,
            target_img,
            fresh_vars,
            live_summary["installed_machine_id"],
            "installed-fresh-nvram",
        )
        result["fresh_nvram_boot"] = fresh_summary
        result["passed"] = True
    except Exception as error:
        result["error"] = str(error)
    finally:
        for img in (target_img, keep_img, small_img, run_dir / "live-usb.img"):
            img.unlink(missing_ok=True)

    result["seconds"] = round(time.monotonic() - started, 2)
    (run_dir / "result.json").write_text(json.dumps(result, indent=2) + "\n")
    print(f"{'Offline install suite passed' if result['passed'] else result['error']} ({result['seconds']} s) — {run_dir}")
    return 0 if result["passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
