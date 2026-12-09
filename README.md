# AstraOS

AstraOS — проект лёгкой системы на Arch Linux с собственным рабочим столом на Rust.

[План разработки](docs/ROADMAP.md) · [Архитектура](docs/ARCHITECTURE.md) · [Дизайн](docs/DESIGN.md)

## Сборка пакетов и live ISO

Для сборки в Arch Linux нужны закреплённый Rust toolchain, `archiso`, `grub`, `pkgconf` и библиотеки из `image/archiso/packages.x86_64`. Для графического прогона нужны Python 3, `qemu-system-x86`, `edk2-ovmf` и модули QEMU `qemu-hw-display-virtio-vga`, `qemu-hw-display-virtio-gpu`, `qemu-hw-display-virtio-gpu-pci`. `mkarchiso` использует полномочия root внутри сборочной VM или пользовательское пространство имён с диапазоном UID и GID.

Собрать раздельные `pacman`-пакеты AstraOS (`astra-desktop`, `astra-compositor`, `astra-shell`, `astra-greeter`, `astra-files`, `astra-terminal`, `astra-settings`, `astra-info`, `astra-installer`, `astra-cursor-theme`, `astra-plymouth-theme`) и локальный репозиторий `out/repo/astraos.db.tar.gz`:

```bash
./packages/build-repo.sh
```

Собрать live ISO (автоматически собирает и устанавливает пакеты AstraOS через локальный `pacman`-репозиторий):

```bash
./image/build.sh
python3 tests/vm/graphics.py out/astraos-0.6.0-x86_64.iso --usb --native-ui
```

Сборка создаёт ISO, SHA-256, список версий пакетов и `build.log` в `out/`. Графический тест загружает ISO через OVMF и проверяет открытие, ввод, перемещение и закрытие окна терминала. Журналы, скриншоты и `result.json` находятся в `out/vm/`. Для отдельной проверки загрузки используй `tests/vm/boot.py`.

## Версионность и релизы на GitHub

Ядро AstraOS использует единую SemVer-версию (`Cargo.toml`, `packages/astraos/PKGBUILD`, `image/archiso/profiledef.sh`). Обновление версии и выпуск тега:

```bash
./scripts/bump-version.sh 0.7.0
git commit -am "release: v0.7.0"
git tag -a v0.7.0 -m "AstraOS 0.7.0"
git push origin main --tags
```

При пуше тега `v*.*.*` GitHub Actions (`.github/workflows/release.yml`) проверяет совпадение версий, собирает все раздельные `.pkg.tar.zst`, публикует версионный релиз и обновляет rolling-репозиторий `pacman-x86_64`. Для GPG-подписи пакетов и базы `astraos.db` задай секрет `ASTRA_GPG_PRIVATE_KEY` (и опционально `ASTRA_GPG_KEY_ID`).

## Быстрый запуск для разработки

В существующей Wayland-сессии запускай терминал прямо из Cargo.

```bash
cargo run --locked -p astra-terminal
```

Для проверки поведения приложения под композитором AstraOS запусти вложенную сессию. `Super+Enter` открывает терминал, `Super+Q` закрывает активное окно.

```bash
cargo build --locked -p astra-compositor -p astra-terminal
ASTRA_TERMINAL="$PWD/target/debug/astra-terminal" target/debug/astra-compositor --nested
```

Обработчики протоколов Wayland и перемещения окон адаптированы из примера [Smithay Smallvil](https://github.com/Smithay/smithay/tree/v0.7.0/smallvil). Лицензия находится в `crates/astra-compositor/LICENSE.smallvil`.
