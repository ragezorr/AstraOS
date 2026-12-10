#!/usr/bin/env python3
"""Shrink a raw AstraOS 0.5.0 fixture and verify both UEFI entries."""

import json
import re
import shutil
import socket
import subprocess
import tempfile
from pathlib import Path

from boot import drive, ready_arguments, vm_arguments
from graphics import Monitor
from install import SerialConsole, wait_for_path, wait_for_poweroff
from user_journey import (
    PROFILES,
    TEST_PASSWORD,
    run_graphical_install,
    run_installed_session,
    stop_process,
)

OSC = re.compile(r"\x1b\][^\x1b]*\x1b\\")
DISK = "/dev/vda"
SIZE_GIB = 100


def execute(console, run_dir, name, command, timeout=60, allowed=(0,)):
    code, output = console.run(command, timeout=timeout)
    (run_dir / f"{name}.log").write_text(output)
    assert code in allowed, f"{name} exited {code}: {output[-1600:]}"
    return OSC.sub("", output)


def efi_hashes(console, run_dir, name):
    output = execute(
        console, run_dir, name,
        "mkdir -p /mnt/esp && mount -o ro /dev/vda1 /mnt/esp && "
        "(cd /mnt/esp && find EFI -type f ! -path 'EFI/AstraOS-Secondary/*' "
        "-print0 | sort -z | xargs -0 sha256sum) && umount /mnt/esp",
    )
    hashes = re.findall(r"^[a-f0-9]{64}  EFI/.*$", output, re.M)
    assert hashes, "old EFI files not found"
    return hashes


def serial_vm(args, run_dir, target, variables, label, actions, *, live=False):
    with tempfile.TemporaryDirectory(prefix="astra-dual-") as directory:
        serial, qmp = Path(directory) / "serial", Path(directory) / "qmp"
        cmd = [args.qemu]
        if args.qemu_data:
            cmd.extend(["-L", str(args.qemu_data)])
        cmd.extend([
            "-machine", "q35,accel=kvm:tcg", "-smp", "2", "-m", "2048",
            "-drive", drive(args.ovmf_code, "if=pflash,format=raw,readonly=on"),
            "-drive", drive(variables, "if=pflash,format=raw"),
            "-display", "none", "-monitor", "none", "-nic", "none", "-no-reboot",
            "-serial", f"unix:{serial},server=on,wait=off",
            "-qmp", f"unix:{qmp},server=on,wait=off",
            "-vga", "none", "-device", "virtio-vga",
            "-device", "virtio-tablet-pci",
            "-drive", drive(target, "if=none,id=target,format=raw"),
            "-device", "virtio-blk-pci,drive=target,serial=ASTRA-TARGET-01",
        ])
        if live and args.usb:
            cmd.extend([
                "-device", "qemu-xhci",
                "-drive", drive(args.iso, "if=none,id=live,format=raw,readonly=on"),
                "-device", "usb-storage,drive=live,bootindex=1",
                "-boot", "strict=on",
            ])
        elif live:
            cmd.extend(["-cdrom", str(args.iso), "-boot", "order=d,strict=on"])
        with (run_dir / f"qemu-{label}.log").open("wb") as log:
            proc = subprocess.Popen(cmd, stdout=log, stderr=subprocess.STDOUT)
            try:
                wait_for_path(serial, proc)
                wait_for_path(qmp, proc)
                console = SerialConsole(serial, run_dir / f"serial-{label}.log")
                try:
                    result = actions(console)
                    if live:
                        execute(console, run_dir, "sync-live", "sync")
                        with socket.socket(socket.AF_UNIX) as connection:
                            connection.settimeout(10)
                            connection.connect(str(qmp))
                            with connection.makefile("rwb") as stream:
                                Monitor(stream).call("quit")
                    else:
                        console.send("sudo systemctl poweroff --no-wall\n")
                    wait_for_poweroff(console, proc, timeout=100)
                    assert proc.returncode == 0, f"{label} did not exit cleanly"
                    return result
                finally:
                    console.close()
            finally:
                stop_process(proc)


def prepare_existing(console, run_dir, timeout):
    console.wait_for(rb"\[root@astraos", timeout=timeout)
    execute(console, run_dir, "grow-gpt", f"sfdisk --relocate gpt-bak-std {DISK}")
    execute(console, run_dir, "grow-partition", f"printf ',+\\n' | sfdisk -N2 {DISK} && udevadm settle")
    execute(console, run_dir, "check-existing", "e2fsck -fy /dev/vda2", allowed=(0, 1))
    execute(console, run_dir, "grow-filesystem", "resize2fs /dev/vda2")
    execute(console, run_dir, "seed-existing",
            "mkdir -p /mnt/original && mount /dev/vda2 /mnt/original && "
            "printf preserve-old-data > /mnt/original/home/astrauser/alongside-sentinel && umount /mnt/original")
    execute(
        console, run_dir, "register-existing",
        r"efibootmgr --create -d /dev/vda -p 1 -L Existing-System -l '\EFI\AstraOS\grubx64.efi'",
    )
    before = execute(console, run_dir, "existing-boot-order", "efibootmgr")
    start_order = re.search(r"^BootOrder: ([0-9A-Fa-f,]+)", before, re.M).group(1)
    before_partition = execute(console, run_dir, "before-partitions", "sfdisk --dump /dev/vda")
    old_uuid = execute(console, run_dir, "existing-uuid", "blkid -s UUID -o value /dev/vda2").strip()
    old_partuuid = execute(console, run_dir, "existing-partuuid", "lsblk -dnro PARTUUID /dev/vda2").strip()
    before_efi = efi_hashes(console, run_dir, "before-efi")

    refusal = execute(console, run_dir, "insufficient-space",
                      f"exec 3<<<'{TEST_PASSWORD}'; astra-installer install --yes --disk /dev/vda "
                      "--alongside-gib 119 --username testuser --password-fd 3", timeout=120, allowed=(1,))
    assert "disk_state=untouched" in refusal and "cannot be shrunk" in refusal, refusal
    assert execute(console, run_dir, "after-refusal", "sfdisk --dump /dev/vda") == before_partition
    assert efi_hashes(console, run_dir, "efi-after-refusal") == before_efi
    live_entry = re.search(r"^BootCurrent: ([0-9A-Fa-f]{4})", before, re.M).group(1)
    execute(console, run_dir, "boot-live-once", f"efibootmgr -n {live_entry}")
    return start_order, old_uuid, old_partuuid, before_efi


def verify_existing(console, run_dir, timeout, baseline):
    start_order, old_uuid, old_partuuid, before_efi = baseline
    pos, _ = console.wait_for(rb"login:", timeout=timeout)
    console.send("astrauser\n")
    pos, _ = console.wait_for(rb"Password:", timeout=12, start_at=pos)
    console.send(TEST_PASSWORD + "\n")
    console.wait_for(rb"\[astrauser@", timeout=15, start_at=pos)
    execute(console, run_dir, "authorize", f"stty -echo; printf '%s\\n' '{TEST_PASSWORD}' | sudo -S -p '' -v")
    old = execute(console, run_dir, "existing-system",
                  "cat ~/alongside-sentinel; astra-info; findmnt -n -o SOURCE /; "
                  "lsblk -dnro UUID,PARTUUID /dev/vda2; sudo efibootmgr")
    assert "preserve-old-data" in old and "AstraOS 0.5.0" in old and "/dev/vda2" in old
    assert old_uuid in old and old_partuuid in old
    boot = re.search(r"^BootCurrent: ([0-9A-Fa-f]{4})", old, re.M).group(1)
    assert boot == start_order.split(",")[0], old
    new = re.search(r"^Boot([0-9A-Fa-f]{4})\*?\s+AstraOS-Secondary\b", old, re.M).group(1)
    current = re.search(r"^BootOrder: ([0-9A-Fa-f,]+)", old, re.M).group(1)
    # OVMF regenerates automatic CD and disk entries after changing the attached devices.
    stable = [boot, "0000", "0001"]
    assert [item for item in current.split(",") if item in stable] == [
        item for item in start_order.split(",") if item in stable
    ], old
    assert current.split(",").index(new) > current.split(",").index(boot), old
    actual_hashes = execute(console, run_dir, "existing-efi-after-install",
                            "sudo sh -c \"cd /boot/efi && find EFI -type f "
                            "! -path 'EFI/AstraOS-Secondary/*' -print0 | sort -z | xargs -0 sha256sum\"")
    assert re.findall(r"^[a-f0-9]{64}  EFI/.*$", actual_hashes, re.M) == before_efi
    size = execute(console, run_dir, "new-partition-size", "lsblk -bndro SIZE /dev/vda3").strip()
    assert int(size) == SIZE_GIB * 1024**3
    execute(console, run_dir, "boot-new-once", f"sudo efibootmgr -n {new}")
    return {"old_data_and_efi_preserved": True, "original_boot_entry": boot, "astra_boot_entry": new}


def install_with_stale_entry(console, run_dir):
    # Some firmware leaves a BootOrder ID behind when a boot device disappears.
    before = execute(console, run_dir, "before-stale-entry", "efibootmgr")
    order = re.search(r"^BootOrder: ([0-9A-Fa-f,]+)", before, re.M).group(1)
    assert "2002" not in order.split(",") and not re.search(r"^Boot2002\b", before, re.M), before
    execute(
        console, run_dir, "seed-stale-entry",
        r"efibootmgr --create-only --bootnum 2002 -d /dev/vda -p 1 -L Missing-Device -l '\EFI\missing.efi'"
        f" && efibootmgr --bootorder {order},2002"
        " && rm /sys/firmware/efi/efivars/Boot2002-8be4df61-93ca-11d2-aa0d-00e098032b8c",
    )
    before = execute(console, run_dir, "stale-entry-present", "efibootmgr")
    assert f"BootOrder: {order},2002\n" in before and not re.search(r"^Boot2002\b", before, re.M), before
    profile = PROFILES[0]
    output = execute(
        console, run_dir, "install-with-stale-entry",
        f"exec 3<<<'{TEST_PASSWORD}'; astra-installer install --yes --disk {DISK} "
        f"--alongside-gib {SIZE_GIB} --hostname {profile['hostname']} "
        f"--username {profile['username']} --full-name '{profile['full_name']}' --password-fd 3",
        timeout=240,
    )
    assert "disk_state=installed" in output, output
    after = execute(console, run_dir, "after-stale-entry-install", "efibootmgr")
    new = re.search(r"^Boot([0-9A-Fa-f]{4})\*?\s+AstraOS-Secondary\b", after, re.M).group(1)
    assert f"BootOrder: {order},2002,{new}\n" in after, after
    return {"stale_entry_preserved": True, "astra_appended": True}


def main():
    parser = vm_arguments(__doc__)
    parser.add_argument("--existing-disk", required=True, type=Path,
                        help="raw 0.5.0 installation with the disposable astrauser test account")
    parser.add_argument("--stale-boot-entry", action="store_true",
                        help="install via CLI with a missing BootOrder entry before verifying both boots")
    args = ready_arguments(parser)
    if not args.existing_disk.is_file():
        parser.error("expected a raw image file, never a block device")
    run_dir = Path(tempfile.mkdtemp(prefix="alongside-", dir=args.artifacts)).resolve()
    target = run_dir / "shared.img"
    variables = run_dir / "OVMF_VARS.fd"
    shutil.copyfile(args.ovmf_vars, variables)
    subprocess.run(["cp", "--sparse=always", "--reflink=auto", args.existing_disk, target], check=True)
    with target.open("r+b") as disk:
        disk.truncate(120 * 1024**3)
    result = {"passed": False, "requested_gib": SIZE_GIB}
    try:
        def prepare(console):
            baseline = prepare_existing(console, run_dir, args.timeout)
            if args.stale_boot_entry:
                execute(console, run_dir, "clear-live-boot-next", "efibootmgr --delete-bootnext")
                result["installer"] = install_with_stale_entry(console, run_dir)
            return baseline

        baseline = serial_vm(args, run_dir, target, variables, "prepare", prepare, live=True)
        result["insufficient_space_left_disk_untouched"] = True
        profile = {**PROFILES[0], "alongside_gib": SIZE_GIB, "expected_root": "/dev/vda3"}
        if not args.stale_boot_entry:
            result["installer"] = run_graphical_install(
                args, run_dir, profile, target, variables, use_boot_next=args.usb,
            )
        result["existing"] = serial_vm(args, run_dir, target, variables, "existing",
                                       lambda console: verify_existing(console, run_dir, args.timeout, baseline))
        result["astra"] = run_installed_session(args, run_dir, profile, target, variables)
        result["passed"] = True
    except Exception as error:
        result["error"] = str(error)
    finally:
        (run_dir / "result.json").write_text(json.dumps(result, indent=2) + "\n")
        target.unlink(missing_ok=True)
    print(f"{'Alongside installation passed' if result['passed'] else result['error']} — {run_dir}")
    return 0 if result["passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
