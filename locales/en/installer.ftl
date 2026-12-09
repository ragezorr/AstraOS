installer-title = AstraOS Installer
installer-preview-title = Installation Plan Preview
installer-target-disk = Target disk: { $device } ({ $model }, { $size }, ID: { $disk-id })
installer-partitions-header = Planned GPT partition layout:
installer-partition-efi = Partition 1: EFI System (FAT32, 512 MiB) -> /boot/efi
installer-partition-root = Partition 2: AstraOS Root (ext4, remaining space) -> /
installer-erase-warning = WARNING: All existing data on { $device } ({ $model }, { $size }, ID: { $disk-id }) will be permanently erased.
installer-confirm-prompt = Type 'yes' to erase the target disk and start installation:
installer-cancelled = Installation cancelled before writing to disk. Disk state: { $state }.
installer-completed = Installation completed on { $device }. Disk state: { $state }.
installer-failed = Installation failed at stage { $stage }: { $error }. Disk state: { $state }.

installer-stage-preflight = Verifying installation plan and target disk
installer-stage-partition = Partitioning target disk
installer-stage-format = Formatting EFI and root partitions
installer-stage-mount = Mounting target filesystems
installer-stage-extract = Extracting base system image
installer-stage-configure = Configuring locale, user, and system settings
installer-stage-mkinitcpio = Generating initial ramdisk
installer-stage-bootloader = Installing GRUB EFI bootloader
installer-stage-finalize = Finalizing installation and unmounting target

installer-disk-state-untouched = untouched
installer-disk-state-modified-incomplete = modified-incomplete
installer-disk-state-installed = installed

installer-reject-too-small = disk is smaller than the minimum 8 GiB requirement
installer-reject-live-media = disk hosts the running live system
installer-reject-read-only = disk is read-only
installer-reject-mounted-partitions = disk has mounted partitions

installer-err-invalid-language = unsupported language: { $value }
installer-err-invalid-locale = invalid locale: { $value }
installer-err-invalid-keymap = invalid keyboard layout: { $value }
installer-err-invalid-timezone = invalid timezone: { $value }
installer-err-invalid-hostname = invalid hostname: { $value }
installer-err-invalid-username = invalid or reserved username: { $value }
installer-err-invalid-fullname = invalid full name
installer-err-disk-not-found = target disk not found: { $device }
installer-err-disk-mismatch = target disk metadata changed since preview: { $device }
installer-err-disk-ineligible = target disk is not eligible: { $reason }

installer-sidebar-heading = Installation Steps
installer-step-language = Language
installer-step-region = Keyboard & Timezone
installer-step-disk = Target Disk
installer-step-user = User Account
installer-step-confirm = Confirmation
installer-step-install = Installation
installer-step-complete = Reboot

installer-heading-language = Choose your language
installer-subtitle-language = Select the installer and default system language. The interface updates immediately.
installer-heading-region = Keyboard & timezone
installer-subtitle-region = Configure keyboard layout and timezone independently from the interface language.
installer-heading-disk = Select target disk
installer-subtitle-disk = Choose a dedicated disk for AstraOS. Live media and disks under 8 GiB are protected.
installer-heading-user = Create your account
installer-subtitle-user = Set up the computer name and primary user account. Passwords are masked and sent securely.
installer-heading-confirm = Review installation plan
installer-subtitle-confirm = Verify every setting and disk identifier before writing to disk.
installer-heading-install = Installing AstraOS
installer-installing-subtitle = Formatting partitions, extracting the base system, and installing the bootloader.
installer-heading-complete = Installation complete
installer-complete-subtitle = Remove the installation medium if needed and reboot into your new AstraOS desktop.
installer-failure-subtitle = Installation stopped due to an error. Check the target disk state below.

installer-btn-back = Back
installer-btn-next = Next
installer-btn-install = Install AstraOS
installer-btn-erase-confirm = Erase & Install
installer-btn-cancel = Cancel
installer-btn-refresh = Refresh disks
installer-btn-reboot = Reboot now
installer-btn-return-live = Return to live session

installer-label-keymap = Keyboard layout (XKB)
installer-label-timezone = Timezone
installer-keymap-us = English (US) — us
installer-keymap-us-ua = English + Ukrainian — us,ua (Alt+Shift)
installer-keymap-us-ru = English + Russian — us,ru (Alt+Shift)
installer-keymap-ua = Ukrainian only — ua
installer-keymap-ru = Russian only — ru

installer-label-eligible = Eligible
installer-label-ineligible = Protected
installer-label-no-disks = No disks detected. Attach a virtual or physical disk and refresh.
installer-disk-entry = { $device } — { $model } ({ $size })
installer-disk-meta = ID: { $disk-id } · { $transport }

installer-label-fullname = Full name
installer-placeholder-fullname = Alex Novak
installer-label-username = Username
installer-placeholder-username = alex
installer-label-hostname = Computer name (hostname)
installer-placeholder-hostname = astraos
installer-label-password = Password
installer-placeholder-password = At least 4 characters
installer-label-password-confirm = Confirm password
installer-placeholder-password-confirm = Re-enter password
installer-label-admin = Administrator privileges (wheel)

installer-summary-language = System language
installer-summary-keymap = Keyboard & console
installer-summary-timezone = Timezone
installer-summary-account = User & hostname

installer-err-no-disk = Select an eligible target disk to continue.
installer-err-password-short = Password must be at least 4 characters and contain no line breaks.
installer-err-password-mismatch = Passwords do not match.
installer-err-empty-password = Enter and confirm a password for the account.
installer-cannot-close-installing = Cannot close window while writing to disk.

installer-dialog-erase-title = Erase target disk and install?
installer-dialog-erase-body = All data on { $device } ({ $model }, { $size }, ID: { $disk-id }) will be permanently destroyed. This action cannot be undone.
