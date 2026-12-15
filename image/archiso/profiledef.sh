iso_name="astraos"
iso_label="ASTRAOS_LIVE"
iso_publisher="AstraOS"
iso_application="AstraOS development live image"
iso_version="0.6.18"
install_dir="astraos"
arch="x86_64"
bootmodes=('uefi.grub')
pacman_conf="pacman.conf"
airootfs_image_type="squashfs"
airootfs_image_tool_options=(-comp zstd -Xcompression-level 5)
file_permissions=(
    ["/usr/share/astraos/live/90-astra-live-installer"]="0:0:440"
)
