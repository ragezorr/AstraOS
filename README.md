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

После каждого push в `main` [CI](.github/workflows/ci.yml) проверяет версии, запускает Clippy и тесты. Затем [Release](.github/workflows/release.yml) выбирает следующий номер патча, собирает и проверяет 11 пакетов, публикует тег `vX.Y.Z` и GitHub Release с контрольными суммами SHA-256. ISO собирается отдельно по запросу. В `pacman-x86_64` сначала загружаются пакеты, затем обновляются индексы. Pull request проходит проверки и сборку без публикации.

Тег указывает на отдельный коммит поверх проверенного исходного кода. В нём согласованы версии Cargo, PKGBUILD и профиля ISO. Ветка `main` остаётся на исходном коммите. Например, после `v0.6.1` следующий push выпускает `v0.6.2`. Для воспроизведения конкретной сборки используй её тег. Если публикация оборвалась после отправки тега, перезапусти задание в Actions. Повторный запуск использует тот же номер. Старые версии не заменяют более новый репозиторий.

Для перехода на следующую минорную или мажорную версию укажи номер выше последнего тега перед push. Пример для версии `0.7.0`

```bash
./scripts/bump-version.sh 0.7.0 --with-themes
git commit -am "release: prepare 0.7.0"
git push origin main
```

Для ручной сборки доступен `Release → Run workflow`. По умолчанию сохраняется только артефакт. Публикация без ключа выпускает пакеты и индексы без подписей. Для таких выпусков укажи `SigLevel = Optional TrustedOnly` в секции `[astraos]` файла `/etc/pacman.conf`. Установленная система с подключённым репозиторием обновляется через `sudo pacman -Syu`. [Руководство pacman.conf](https://man.archlinux.org/man/pacman.conf.5.en)

Подписание включается при наличии секрета `ASTRA_GPG_PRIVATE_KEY`. Для защищённого паролем ключа используется `ASTRA_GPG_PASSPHRASE`, для выбора ключа — `ASTRA_GPG_KEY_ID`. Подписанный выпуск содержит открытый ключ `astraos-signing-key.asc`. После сверки отпечатка с владельцем репозитория ключ можно добавить в связку pacman и включить `SigLevel = Required TrustedOnly` для `[astraos]`.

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

## Astra Catalog

Собери приложения и открой каталог в Wayland.

```bash
cargo build --workspace --locked
target/debug/astra-ui-catalog --locale ru
```

В боковой панели находятся разделы. Выпадающий список и стрелки слева и справа переключают примеры и состояния. Тему и язык можно сменить в открытом каталоге. Кнопка масштаба переключает вписывание и 100%, при 100% кадр можно перетащить. В разделе элементов управления кнопка внизу открывает интерактивный стенд.

```bash
target/debug/astra-ui-catalog --list
target/debug/astra-ui-catalog --entry dock-menu --locale uk --theme dark
target/debug/astra-ui-catalog --entry wifi --locale ru --gallery-snapshot out/catalog-wifi.png
```

Общие виджеты рисуются через `astra-ui`. Кадры окон, попапов и меню приложений генерируются их штатными командами `--snapshot`. Каталог передаёт мастеру установки тестовые диски, а файловому менеджеру временную папку с примерами.

Обработчики протоколов Wayland и перемещения окон адаптированы из примера [Smithay Smallvil](https://github.com/Smithay/smithay/tree/v0.7.0/smallvil). Лицензия находится в `crates/astra-compositor/LICENSE.smallvil`.
