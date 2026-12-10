installer-title = Встановлювач AstraOS
installer-preview-title = Попередній перегляд плану встановлення
installer-target-disk = Цільовий диск: { $device } ({ $model }, { $size }, ID: { $disk-id })
installer-partitions-header = Запланована розмітка GPT:
installer-partition-efi = Розділ 1: EFI System (FAT32, 512 МіБ) -> /boot/efi
installer-partition-root = Розділ 2: Корінь AstraOS (ext4, решта місця) -> /
installer-erase-warning = ПОПЕРЕДЖЕННЯ: Усі наявні дані на { $device } ({ $model }, { $size }, ID: { $disk-id }) буде остаточно стерто.
installer-confirm-prompt = Введіть 'yes', щоб стерти цільовий диск і почати встановлення:
installer-cancelled = Встановлення скасовано до запису на диск. Стан диска: { $state }.
installer-completed = Встановлення на { $device } завершено. Стан диска: { $state }.
installer-failed = Помилка встановлення на етапі { $stage }: { $error }. Стан диска: { $state }.

installer-stage-preflight = Перевірка плану встановлення та цільового диска
installer-stage-partition = Розмітка цільового диска
installer-stage-format = Форматування нових розділів
installer-stage-mount = Монтування цільових файлових систем
installer-stage-extract = Розгортання базового образу системи
installer-stage-configure = Налаштування локалі, користувача та системи
installer-stage-mkinitcpio = Створення образу initramfs
installer-stage-bootloader = Встановлення завантажувача GRUB EFI
installer-stage-finalize = Завершення встановлення та відмонтування диска

installer-disk-state-untouched = не змінено
installer-disk-state-modified-incomplete = змінено (незавершене встановлення)
installer-disk-state-installed = встановлено

installer-reject-too-small = розмір диска менший за мінімальні 8 ГіБ
installer-reject-live-media = на диску розміщена запущена live-система
installer-reject-read-only = диск доступний лише для читання
installer-reject-mounted-partitions = на диску є змонтовані розділи

installer-err-invalid-language = непідтримувана мова: { $value }
installer-err-invalid-locale = некоректна локаль: { $value }
installer-err-invalid-keymap = некоректна розкладка клавіатури: { $value }
installer-err-invalid-timezone = некоректний часовий пояс: { $value }
installer-err-invalid-hostname = некоректна назва вузла: { $value }
installer-err-invalid-username = некоректне або зарезервоване ім'я користувача: { $value }
installer-err-invalid-fullname = некоректне повне ім'я
installer-err-disk-not-found = цільовий диск не знайдено: { $device }
installer-err-disk-mismatch = характеристики цільового диска змінилися після попереднього перегляду: { $device }
installer-err-disk-ineligible = цільовий диск непридатний для встановлення: { $reason }

installer-sidebar-heading = Етапи встановлення
installer-step-language = Мова
installer-step-region = Розкладка та час
installer-step-disk = Цільовий диск
installer-step-user = Обліковий запис
installer-step-confirm = Підтвердження
installer-step-install = Встановлення
installer-step-complete = Перезавантаження

installer-heading-language = Оберіть мову
installer-subtitle-language = Виберіть мову встановлювача та типову мову системи. Інтерфейс оновиться миттєво.
installer-heading-region = Розкладка та часовий пояс
installer-subtitle-region = Налаштуйте розкладку клавіатури та часовий пояс незалежно від мови інтерфейсу.
installer-heading-disk = Оберіть цільовий диск
installer-subtitle-disk = Виберіть окремий диск для AstraOS. Live-носій та диски менші за 8 ГіБ захищено.
installer-heading-user = Створіть обліковий запис
installer-subtitle-user = Задайте назву комп'ютера та дані основного користувача. Пароль передається захищеним каналом.
installer-heading-confirm = Перевірте план встановлення
installer-subtitle-confirm = Перевірте всі параметри та ідентифікатор диска перед початком запису.
installer-heading-install = Встановлення AstraOS
installer-installing-subtitle = Розмітка розділів, розгортання базової системи та встановлення завантажувача.
installer-heading-complete = Встановлення завершено
installer-complete-subtitle = За потреби вийміть інсталяційний носій і перезавантажте комп'ютер у нову систему.
installer-failure-subtitle = Встановлення зупинено через помилку. Перевірте стан цільового диска нижче.

installer-btn-back = Назад
installer-btn-next = Далі
installer-btn-install = Встановити AstraOS
installer-btn-erase-confirm = Стерти й встановити
installer-btn-cancel = Скасувати
installer-btn-refresh = Оновити диски
installer-btn-reboot = Перезавантажити зараз
installer-btn-return-live = Повернутися до live-сесії

installer-label-keymap = Розкладка клавіатури (XKB)
installer-label-timezone = Часовий пояс
installer-keymap-us = Англійська (US) — us
installer-keymap-us-ua = Англійська + Українська — us,ua (Alt+Shift)
installer-keymap-us-ru = Англійська + Російська — us,ru (Alt+Shift)
installer-keymap-ua = Лише українська — ua
installer-keymap-ru = Лише російська — ru

installer-label-eligible = Придатний
installer-label-ineligible = Захищено
installer-label-no-disks = Диски не знайдено. Підключіть диск і натисніть оновлення.
installer-disk-entry = { $device } — { $model } ({ $size })
installer-disk-meta = ID: { $disk-id } · { $transport }

installer-label-fullname = Повне ім'я
installer-placeholder-fullname = Данило Коваленко
installer-label-username = Ім'я користувача
installer-placeholder-username = danylo
installer-label-hostname = Назва комп'ютера (hostname)
installer-placeholder-hostname = astraos
installer-label-password = Пароль
installer-placeholder-password = Щонайменше 4 символи
installer-label-password-confirm = Підтвердження пароля
installer-placeholder-password-confirm = Введіть пароль ще раз
installer-label-admin = Права адміністратора (wheel)

installer-summary-language = Мова системи
installer-summary-keymap = Клавіатура та консоль
installer-summary-timezone = Часовий пояс
installer-summary-account = Користувач і вузол

installer-err-no-disk = Оберіть придатний цільовий диск для продовження.
installer-err-password-short = Пароль має містити щонайменше 4 байти без переносів рядка.
installer-err-password-mismatch = Паролі не збігаються.
installer-err-empty-password = Введіть і підтвердіть пароль облікового запису.
installer-cannot-close-installing = Не можна закрити вікно під час запису на диск.

installer-dialog-erase-title = Стерти цільовий диск і почати встановлення?
installer-dialog-erase-body = Усі дані на { $device } ({ $model }, { $size }, ID: { $disk-id }) буде остаточно видалено. Цю дію неможливо скасувати.

installer-alongside-option = Встановити поруч
installer-alongside-size = Місце для AstraOS (ГіБ)
installer-alongside-size-range = Введіть розмір від { $min } до { $max } ГіБ. Вільне місце в ext4 буде перевірено перед записом.
installer-alongside-unavailable = На цьому диску встановлення поруч недоступне. Виберіть диск GPT із відмонтованими розділами EFI та ext4.
installer-alongside-invalid-size = Введіть припустимий розмір розділу AstraOS.
installer-alongside-summary = { $size } ГіБ для AstraOS
installer-alongside-warning = Зменшити { $device } на { $size } ГіБ, форматувати новий { $root } в ext4 і використати { $efi }. Зробіть резервну копію наявної системи.
installer-dialog-alongside-title = Зменшити розділ і встановити AstraOS?
installer-btn-alongside-confirm = Зменшити й встановити
installer-alongside-confirm-prompt = Введіть «yes», щоб зменшити наявний розділ і розпочати встановлення:
installer-alongside-disk-subtitle = Виберіть цільовий диск. Щоб зберегти наявну систему, виберіть «Встановити поруч».
installer-alongside-complete = Вийміть live-носій і виберіть AstraOS-Secondary в меню завантаження UEFI.
