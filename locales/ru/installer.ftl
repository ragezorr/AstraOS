installer-title = Установщик AstraOS
installer-preview-title = Предварительный просмотр плана установки
installer-target-disk = Целевой диск: { $device } ({ $model }, { $size }, ID: { $disk-id })
installer-partitions-header = Планируемая разметка GPT:
installer-partition-efi = Раздел 1: EFI System (FAT32, 512 МиБ) -> /boot/efi
installer-partition-root = Раздел 2: Корень AstraOS (ext4, оставшееся место) -> /
installer-erase-warning = ВНИМАНИЕ: Все существующие данные на { $device } ({ $model }, { $size }, ID: { $disk-id }) будут безвозвратно удалены.
installer-confirm-prompt = Введите 'yes', чтобы стереть целевой диск и начать установку:
installer-cancelled = Установка отменена до записи на диск. Состояние диска: { $state }.
installer-completed = Установка на { $device } завершена. Состояние диска: { $state }.
installer-failed = Ошибка установки на этапе { $stage }: { $error }. Состояние диска: { $state }.

installer-stage-preflight = Проверка плана установки и целевого диска
installer-stage-partition = Разметка целевого диска
installer-stage-format = Форматирование новых разделов
installer-stage-mount = Монтирование целевых файловых систем
installer-stage-extract = Извлечение базового образа системы
installer-stage-configure = Настройка локали, пользователя и системы
installer-stage-mkinitcpio = Создание образа initramfs
installer-stage-bootloader = Установка загрузчика GRUB EFI
installer-stage-finalize = Завершение установки и размонтирование диска

installer-disk-state-untouched = не изменён
installer-disk-state-modified-incomplete = изменён (установка не завершена)
installer-disk-state-installed = установлена

installer-reject-too-small = размер диска меньше минимальных 8 ГиБ
installer-reject-live-media = на диске находится запущенная live-система
installer-reject-read-only = диск доступен только для чтения
installer-reject-mounted-partitions = на диске есть смонтированные разделы

installer-err-invalid-language = неподдерживаемый язык: { $value }
installer-err-invalid-locale = некорректная локаль: { $value }
installer-err-invalid-keymap = некорректная раскладка клавиатуры: { $value }
installer-err-invalid-timezone = некорректный часовой пояс: { $value }
installer-err-invalid-hostname = некорректное имя узла: { $value }
installer-err-invalid-username = некорректное или зарезервированное имя пользователя: { $value }
installer-err-invalid-fullname = некорректное полное имя
installer-err-disk-not-found = целевой диск не найден: { $device }
installer-err-disk-mismatch = параметры целевого диска изменились после предпросмотра: { $device }
installer-err-disk-ineligible = целевой диск не подходит для установки: { $reason }

installer-sidebar-heading = Этапы установки
installer-step-language = Язык
installer-step-region = Раскладка и время
installer-step-disk = Целевой диск
installer-step-user = Учётная запись
installer-step-confirm = Подтверждение
installer-step-install = Установка
installer-step-complete = Перезагрузка

installer-heading-language = Выберите язык
installer-subtitle-language = Выберите язык установщика и язык системы по умолчанию. Интерфейс обновится сразу.
installer-heading-region = Раскладка и часовой пояс
installer-subtitle-region = Настройте раскладку клавиатуры и часовой пояс независимо от языка интерфейса.
installer-heading-disk = Выберите целевой диск
installer-subtitle-disk = Выберите отдельный диск для AstraOS. Live-носитель и диски меньше 8 ГиБ защищены.
installer-heading-user = Создайте учётную запись
installer-subtitle-user = Укажите имя компьютера и данные основного пользователя. Пароль передаётся по защищённому каналу.
installer-heading-confirm = Проверьте план установки
installer-subtitle-confirm = Убедитесь в верности параметров и идентификатора диска перед началом записи.
installer-heading-install = Установка AstraOS
installer-installing-subtitle = Разметка разделов, извлечение базовой системы и установка загрузчика.
installer-heading-complete = Установка завершена
installer-complete-subtitle = При необходимости извлеките установочный носитель и перезагрузите компьютер в новую систему.
installer-failure-subtitle = Установка остановлена из-за ошибки. Проверьте состояние целевого диска ниже.

installer-btn-back = Назад
installer-btn-next = Далее
installer-btn-install = Установить AstraOS
installer-btn-erase-confirm = Стереть и установить
installer-btn-cancel = Отмена
installer-btn-refresh = Обновить диски
installer-btn-reboot = Перезагрузить сейчас
installer-btn-return-live = Вернуться в live-сессию

installer-label-keymap = Раскладка клавиатуры (XKB)
installer-label-timezone = Часовой пояс
installer-keymap-us = Английская (US) — us
installer-keymap-us-ua = Английская + Украинская — us,ua (Alt+Shift)
installer-keymap-us-ru = Английская + Русская — us,ru (Alt+Shift)
installer-keymap-ua = Только украинская — ua
installer-keymap-ru = Только русская — ru

installer-label-eligible = Подходит
installer-label-ineligible = Защищён
installer-label-no-disks = Диски не обнаружены. Подключите диск и обновите список.
installer-disk-entry = { $device } — { $model } ({ $size })
installer-disk-meta = ID: { $disk-id } · { $transport }

installer-label-fullname = Полное имя
installer-placeholder-fullname = Илья Соколов
installer-label-username = Имя пользователя
installer-placeholder-username = ilya
installer-label-hostname = Имя компьютера (hostname)
installer-placeholder-hostname = astraos
installer-label-password = Пароль
installer-placeholder-password = Не менее 4 символов
installer-label-password-confirm = Подтверждение пароля
installer-placeholder-password-confirm = Повторите пароль
installer-label-admin = Права администратора (wheel)

installer-summary-language = Язык системы
installer-summary-keymap = Клавиатура и консоль
installer-summary-timezone = Часовой пояс
installer-summary-account = Пользователь и узел

installer-err-no-disk = Выберите подходящий целевой диск для продолжения.
installer-err-password-short = Пароль должен содержать не менее 4 байт без переносов строки.
installer-err-password-mismatch = Пароли не совпадают.
installer-err-empty-password = Введите и подтвердите пароль учётной записи.
installer-cannot-close-installing = Нельзя закрыть окно во время записи на диск.

installer-dialog-erase-title = Стереть целевой диск и начать установку?
installer-dialog-erase-body = Все данные на { $device } ({ $model }, { $size }, ID: { $disk-id }) будут безвозвратно удалены. Это действие нельзя отменить.

installer-alongside-option = Установить рядом
installer-alongside-size = Место для AstraOS (ГиБ)
installer-alongside-size-range = Введите размер от { $min } до { $max } ГиБ. Свободное место в ext4 будет проверено перед записью.
installer-alongside-unavailable = На этом диске установка рядом недоступна. Выберите диск GPT с размонтированными разделами EFI и ext4.
installer-alongside-invalid-size = Введите допустимый размер раздела AstraOS.
installer-alongside-summary = { $size } ГиБ для AstraOS
installer-alongside-warning = Уменьшить { $device } на { $size } ГиБ, форматировать новый { $root } в ext4 и использовать { $efi }. Сделайте резервную копию текущей системы.
installer-dialog-alongside-title = Уменьшить раздел и установить AstraOS?
installer-btn-alongside-confirm = Уменьшить и установить
installer-alongside-confirm-prompt = Введите «yes», чтобы уменьшить существующий раздел и начать установку:
installer-alongside-disk-subtitle = Выберите целевой диск. Чтобы сохранить текущую систему, выберите «Установить рядом».
installer-alongside-complete = Извлеките live-носитель и выберите AstraOS-Secondary в меню загрузки UEFI.
