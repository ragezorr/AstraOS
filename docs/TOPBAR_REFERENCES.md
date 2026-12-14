# Референсы верхней строки AstraOS

## Кадры macOS 27 Golden Gate

| Сценарий | Что сравнивать | Референсы |
| --- | --- | --- |
| Рабочий стол без открытых меню | Высоту строки, поля от краёв, положение подписей, цвет текста на обоях и интервалы между значками. Слева системное меню и меню активного приложения, справа статусы. | [Рабочий стол](https://media.512pixels.net/downloads/macos-screenshots/27/27-Golden-Gate-Desktop.png) · [Руководство Apple](https://support.apple.com/en-ca/guide/mac-help/mchlws12345m2/27/mac/27) |
| Системное меню и команды приложения | Выделение открытого пункта, ширину меню по содержимому, группы команд, разделители и клавиатурные подсказки. В HIG имя активного приложения выделено полужирным. В macOS 27 символы у команд встречаются реже. | [Apple Menu](https://media.512pixels.net/downloads/macos-screenshots/27/27-Golden-Gate-About-This-Mac-Menu.png) · [Finder](https://media.512pixels.net/downloads/macos-screenshots/27/27-Golden-Gate-Finder-Menu.png) · [Go](https://media.512pixels.net/downloads/macos-screenshots/27/27-Golden-Gate-Go-Menu.png) · [Apple HIG](https://developer.apple.com/design/human-interface-guidelines/the-menu-bar) · [Примечания к macOS 27](https://developer.apple.com/documentation/macos-release-notes/macos-27-release-notes?changes=l_2) |
| Сеть, батарея и часы | Силуэт значков и их оптический вес. В macOS 27 процент заряда может размещаться внутри батареи, а проводное соединение получает собственный значок. Настройки позволяют управлять видимостью статусов и фоном строки. | [Кадр значков батареи и Ethernet](https://arstechnica.com/gadgets/2026/09/macos-27-golden-gate-the-ars-technica-review/#menu-bar-icons) · [Настройки строки меню](https://media.512pixels.net/downloads/macos-screenshots/27/27-Golden-Gate-Settings-Menu-Bar.png) |
| Пункт управления и уведомления | Положение панелей относительно кнопки и правого края, состояние активной кнопки, плотность групп. Пункт управления содержит интерактивные переключатели и слайдеры, часы открывают Центр уведомлений. | [Пункт управления](https://media.512pixels.net/downloads/macos-screenshots/27/27-Golden-Gate-Finder-Control-Center.png) · [Настройка Пункта управления](https://media.512pixels.net/downloads/macos-screenshots/27/27-Golden-Gate-Finder-Control-Center-Edit.png) · [Уведомления](https://media.512pixels.net/downloads/macos-screenshots/27/27-Golden-Gate-Notification-Center.png) |
| Клавиатура | Вход в строку, перемещение между кнопками, открытие меню и выход из него. В AstraOS проверять тот же сценарий через `Super+F2`. | [Доступ к строке меню в macOS 27](https://support.apple.com/en-tm/guide/mac-help/cpmh0038/27/mac/27) · [Навигация по меню с VoiceOver](https://support.apple.com/guide/voiceover/menu-bar-and-control-center-mchlp2748/10/mac/27) |

Исходные скриншоты собраны в галерее 512 Pixels. [Галерея Golden Gate](https://512pixels.net/projects/aqua-screenshot-library/macos-27-golden-gate/#golden-gate)

## Сверка цвета и батареи

- В комплекте Apple есть два варианта строки для обоев разной яркости. Верхние команды, часы и системные значки тёмные на светлом фоне и светлые на тёмном. Это отдельные варианты от светлой и тёмной темы окон. Полезно сверять цвет целого знака и состояние выделения. [Официальный набор Apple для Sketch](https://sketch.com/s/57153a31-3379-4737-8ac6-dbfd6525f052) · [Разбор вариантов строки из комплекта](https://skills.haythamasalama.me/skills/apple-macos-27-design/references/menu-bar-and-dock.md#colours-and-states)
- На крупном плане из обзора релиза цифры заряда помещаются в корпус батареи. [Снимок правой группы macOS 27](https://cdn.arstechnica.net/wp-content/uploads/2026/09/gg-menu-icons.jpeg) · [Описание батареи в обзоре](https://arstechnica.com/gadgets/2026/09/macos-27-golden-gate-the-ars-technica-review/#menu-bar-icons)

## Текущая AstraOS

- Слева знак AstraOS открывает системное меню. Рядом выводится имя активного приложения полужирным (`app-menu` с действиями окна) или кнопка «Приложения» на пустом рабочем столе; в live-сессии добавляется кнопка установки. [Код верхней строки](../crates/astra-shell/src/panel.rs)
- Справа расположены раскладка (бейдж `16 px`), звук, батарея при её наличии (полупрозрачная шкала с цельным числом заряда и молнией при зарядке), сеть (Wi‑Fi или проводной Ethernet), Пункт управления и часы с индикатором «Не беспокоить» и акцентной пилюлей уведомлений. При нехватке места дата сокращается до времени (с сохранением индикатора уведомлений), интервалы сжимаются. [Размещение статусов](../crates/astra-shell/src/panel.rs)
- Строка резервирует 30 логических px. Для прозрачной строки композитор измеряет яркость узкой полосы за панелью (`light` > 0.30, `dark` < 0.14) и передаёт обе маски по её существующей подписке. Левая и правая группы выбирают единую палитру (`Inter Medium`/`SemiBold`); на полутонах и контрастных стыках добавляется мягкая размытая тень под текстом и иконками без локальных «кружков» и сплошных полос. Фон в режиме уменьшенной прозрачности и цвет его текста определяет тема окон. Интервал между областями нажатия справа составляет 2 логических px, перед часами 6 px. [Контраст в композиторе](../crates/astra-compositor/src/panel_contrast.rs) · [Стиль панели AstraOS](../crates/astra-ui/src/widgets.rs)

Исходные кадры на Golden Gate Sunset сохранены в `out/topbar-references/`. Кадры панели с адаптивным контрастом на однотонном и смешанном фоне, фокус часов и кадр при ширине 320 px сохранены в `out/topbar-adaptive/`.

## Очерёдность сравнения

1. Проверить читаемость и визуальное выравнивание правой группы на светлом и тёмном участке обоев. Снять состояния покоя, наведения и фокуса в обеих темах и на узком экране.
2. Проверить кнопки Wi‑Fi и часов с клавиатуры и мыши. Сверить положение открытой панели, подсветку кнопки и возврат фокуса при `Esc`.
3. Для левой части проверить сценарий смены фокуса между «Файлами» и «Терминалом». Референсы Finder и TextEdit показывают разный состав команд активных приложений. [Finder](https://media.512pixels.net/downloads/macos-screenshots/27/27-Golden-Gate-Finder-Menu.png) · [TextEdit](https://media.512pixels.net/downloads/macos-screenshots/27/27-Golden-Gate-TextEdit.png)
