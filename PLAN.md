# Macify — план разработки

Одно приложение `macify.exe` (Rust + Tauri 2), которое превращает Windows 11 в macOS Tahoe:
Dock, Menu Bar, Control Center, Dynamic Island, App Switcher (Alt-Tab), Mission Control,
Finder, Spotlight, оконные эффекты и единые настройки в стиле System Settings.

Дата плана: 2026-11-14. Основа: `sources/dock` (vexar), `sources/island` (vexar), `sources/liquid-glass` (свой).

## Статус

| Фаза | Состояние |
|---|---|
| 1. Одно приложение | ✅ 2026-11-14 |
| 2. Движок Liquid Glass | ✅ ядро и Glass Regions, ⚠ бюджет CPU и часть п. 4 — см. «Итоги фазы 2» |
| 3. Settings | ✅ см. «Итоги фазы 3» |
| 4. Dock до паритета | ⚠ частично — см. «Итоги фазы 4» |
| 5–11 | не начаты |

## Итоги фазы 4

Фаза в плане огромная (§3, фаза 4: 7 блоков), а геометрия `dock.rs` целиком заточена под нижний горизонтальный док. Сделано то, что ложится в неё без переписывания, и покрыто тестами там, где логика отделима от отрисовки.

**Сделано (всё в Settings → Desktop & Dock):**
- **Автоскрытие:** док уезжает за край (DComp-трансформ), рабочая область возвращается системе (appbar снимается), при уезде окно не принимает ввод; возврат при касании нижнего края
  или при наведении, скрытие через 0,35 с после ухода курсора. Опрос курсора — таймер `AUTOHIDE_TIMER`, он живёт только пока опция включена.
- **Переключатель магнификации** (сила сохраняется), **«Show suggested and recent apps»** (до 3 непинженых приложений, `recents.txt`, чистая функция `updated_recents` с тестами).
- **Перетаскивание иконок:** перестановка закреплённых (порядок сохраняется в `pins.txt`), вытаскивание вверх = «Remove from Dock» с «пуфом» (упрощённый: расходящееся кольцо вместо облака). Логика слота (`slot_for`) под тестом.
- **Эффект Scale** рядом с Genie (`dock.minimizeEffect`, шейдер `genie.hlsl`, режим в константах).
- Новые настройки: `dock.magnificationEnabled`, `autohide`, `showRecents`, `minimizeEffect`; тест `panels.json` ↔ схема требует, чтобы все были в окне.

**Не сделано (остаётся на отдельные шаги):** позиция слева/справа (нужна полная ротация геометрии дока), несколько мониторов, папки-стеки (Fan/Grid/List), свёрнутые окна-миниатюры
и «Minimize into application icon» как опция, бейджи и прогресс на иконках, стили иконок (Default/Dark/Clear/Tinted), drop файла на иконку приложения, app tray без Windhawk,
Genie для бокового дока, restore окон, свёрнутых до запуска. **Не проверено вживую:** автоскрытие, перетаскивание, Scale — только компиляция и тесты чистой логики.

## Итоги фазы 3

Окно **Settings** (трей → «Settings…», меню логотипа → «System Settings…», «Dock Settings…» в меню дока открывает панель Desktop & Dock). Win32-окно настроек дока удалено.
Панели: General, Appearance, Desktop & Dock, Dynamic Island, Accessibility, About; остальные из §4 добавляются вместе со своими фазами.

- `ui/kit` — kit на **ванильных ES-модулях и CSS без сборки** (отступление от плана, где Svelte): в окружении нет `tauri-cli`, а `cargo build` обязан собирать всё сам.
  Свелте можно подключить позже к тем же токенам и контролам. Есть: toggle, slider со стеклянным бегунком (регион Glass Regions), segmented, pop-up, stepper, color well,
  группы-карточки, alert/sheet, светофорные кнопки, мост к Glass Regions.
- Панели описаны **декларативно** в `ui/settings/panels.json`. Тест в `macify-core` проверяет его против схемы: каждая строка указывает на существующую настройку,
  границы слайдеров не обрезаются, варианты принимаются, **и каждая настройка схемы достижима из окна** (новая настройка без строки в UI валит тест).
- Применение мгновенное: `settings_set` → стор → компоситор и все WebView. Добавлены: `appearance.accentColor`, `settings_reset(section)`, `app_info`, `open_settings`.
- Проверка без вашего рабочего стола: страница прогнана в браузере с заглушкой Tauri (`tools/ui-dev-server.mjs`): переключение темы, слайдер, поиск по панелям, 2 региона стекла.
  **Не проверено вживую:** само окно Tauri (прозрачность, перетаскивание за заголовок, светофорные кнопки, стекло под сайдбаром).

## Итоги фазы 2

**Главное правило: по умолчанию стекло — ровно то, что в `sources/liquid-glass`.** Это не на глаз, а тестом: оригинальный шейдер прототипа
лежит без изменений в `crates/macify-glass/tests/reference/liquid-glass.hlsl`, и `tests/reference.rs` рендерит его и шейдер движка через один конвейер на
110 сценах (9 фигур × regular/clear × 5 фонов, слияние, подсветка от курсора). Худшее среднее расхождение 0,03 из 255. Любой дрейф от прототипа валит тест.
Всё, что я добавил сверху (слайдер Clear↔Tinted, Appearance, Reduce Transparency, Increase Contrast, смещение «Glass frost» дока), на значениях по умолчанию ничего не меняет.

**Что есть.** `macify-glass`: `engine` (фигуры, `Scene`, раскладка cbuffer под тестом), `glass.hlsl`, общий `Pipeline` для окна и для офлайна,
`look` (настройки + тема/прозрачность/контраст Windows → `Look`), `monitors` (мониторы, DPI, HDR), `offscreen` + `lab` (рендер в PNG на WARP, листы Glass Lab),
`backing` (Glass Regions). Док, меню и Control Center переведены на движок. Настройки `appearance` (mode, liquidGlass) и `accessibility` в `settings.json`.
`glass_set_regions` для WebView-окон и страница **Glass Lab** (пункт трея «Glass Lab», либо `MACIFY_OPEN_GLASS_LAB=1`). Тестов в проекте — 51.

**Проверено вживую на реальном шелле** (режим съёмки `MACIFY_CAPTURE_MODE=1`, он делает стекло видимым для скриншота): док со стеклом; подложка под прозрачным WebView
в обычном и в topmost-режиме, строго под окном; применение Appearance, слайдера, Reduce Transparency и Increase Contrast из страницы. Светлая и тёмная темы.

**Не сделано или не проверено.**
- Бюджет «простой ≤ 3% ядра» **не достигнут**: ~7–8,6% (release, по потокам: звонки 1,4%, компоситор 1,25%, главный 1,25%, остров 0,9%, аудио/медиа).
  Сделано одно безопасное: масштаб окна острова кэшируется (раньше блокирующий вызов в главный поток 62 раза в секунду). Опросы Islet (аудио 33 мс, звонки 50 мс) не трогал:
  тайминги там реконструированные, менять их без сверки не стал. «Кадры не длиннее 1,5 интервала дисплея» не измерял.
- Бар по-прежнему без стекла (он прозрачный по замыслу Tahoe; «фон бара» — фаза 6). Меню и Control Center открыты вживую не были: у них, как и раньше, свои D2D-подложки с текстом,
  поэтому они на явном размытии и с `adapt = 0` (текст следует теме, а не фону) — это сознательное отличие от прототипа.
- Несколько мониторов: `Capture::for_monitor`, перевод координат и `monitors::list()` есть, но док и подложки по-прежнему на основном мониторе (док на всех — фаза 4).
  HDR только определяется и пишется в лог; поведение стекла на HDR-мониторе не проверено (мой монитор SDR). Смена DPI — как у исходного дока (пересборка), не проверялась.
- Окно Glass Lab — тестовая страница с `alwaysOnTop`; окна Settings/Finder на этом механизме — фазы 3 и 8.

**Фаза 1 — что есть.** Один `macify.exe` (Tauri на главном потоке, компоситор на своём) показывает док, бар и остров; единый
`%APPDATA%\Macify\settings.json` с импортом `Tahoe\*` и Islet; один трей, один single-instance (`Macify.SingleInstance`), один автозапуск;
`macify-guard.exe`; аварийная комбинация **Ctrl+Alt+Shift+Esc** (держит guard — работает и при зависшем Macify); `cargo test --workspace` — 31 тест.

**Проверено руками (Win11 26200, 3440×1440, release и debug):** `Stop-Process -Force` → таскбар возвращается за ~0,3–0,5 с;
смерть приложения вместе с guard → журнал остаётся, следующий запуск сам откатывает; аварийная комбинация → штатный выход за ~0,7 с;
после любого выхода нет процессов-хвостов и журнал удалён; окна дока, бара, острова и трея создаются и видимы (по геометрии окон).

**Не проверено:** внешний вид дока и бара (их окна исключены из захвата экрана, поэтому автоматически снять нельзя — смотреть глазами);
несколько мониторов, смена DPI, рестарт Explorer (как и у исходного дока — см. раздел 1); откат `MinAnimate` на стенде, где он уже `0`
(содержимое журнала проверено, значение в системе — нет).

**Замер простоя (release, не оптимизировано):** `macify.exe` ≈ 8,6% ядра + WebView2 острова ≈ 3,6%, ≈ 250 МБ всего. Сравнения с исходным
`tahoe.exe` нет — это отправная точка для бюджета ≤ 3% из фазы 2.

**Отступления от плана и находки.**
- Добавлен крейт `macify-compositor` (App + кадровый цикл из `dock/src/main.rs`) — иначе его пришлось бы держать в бинаре Tauri.
- Тестов в исходном доке **14, а не 19** (README дока устарел). Все 14 перенесены; ещё 17 новых — в `macify-core` (стор, импорт, журнал отката, лог).
- **Взаимный блок:** компоситор при `EnumWindows` читал заголовок окна главного потока Tauri (`WM_GETTEXTLENGTH`), а главный поток ждал компоситор.
  Теперь компоситор не заглядывает в окна своего процесса, созданные другими потоками (`apps.rs::collect`; то же на потоке острова).
  **Следствие для фаз 3 и 8:** собственные окна Macify (Settings, Finder), созданные Tauri, надо добавлять в док явно, а не через `EnumWindows`.
- Внутренние идентификаторы Win32 не переименованы: класс окон `Tahoe`, `Tahoe.TrayHost.v1`, `TahoeMotion.*` — на них опирается Windhawk-компаньон
  (app tray). Переименовать вместе с пунктом 4.7 фазы 4. Видимые надписи («Quit Macify», заголовки диалогов) уже переименованы.
- Шрифты SF Pro в сборку не включены (п. 0.3). **`ui/island/sf.js` (контуры SF Symbols) пока лежит в репозитории** — остров без него не работает; заменить своим набором
  до любой публикации (записано в `CREDITS.md`). Иконка приложения — собственная заглушка (`tools/make-icon.ps1`).
- `sources/` в `.gitignore` (там шрифты Apple и чужой код), `liquid-glass` (windows 0.58) переносится в фазе 2.
- `doctest = false` у библиотечных крейтов: в тулчейне на этой машине нет `rustdoc.exe` (остался только `.pdb`, похоже на карантин антивируса).
- Островной `startup` из Islet стал `general.openAtLogin`. Старую запись `Islet` в `HKCU\...\Run` Macify не трогает — если там остался автозапуск
  отдельного Islet, остров будет двоиться.
- Открытый вопрос: два экземпляра, запущенные не мной (родитель `explorer.exe`), работали нормально, но не оставили строк в `macify.log`,
  хотя журнал отката они писали. Причина не найдена; добавлены повторы записи и запасной файл `macify-<pid>.log`.

---

## 0. Что нужно решить до старта

| # | Вопрос | Что предлагаю по умолчанию |
|---|---|---|
| 1 | **Версия macOS.** «Tahoe 27.3» не существует: Tahoe — это macOS **26** (сейчас 26.7.3), а macOS **27** называется **Golden Gate** (сейчас 27.2.1, 27.3 ещё не вышла). В 27 дизайн заметно поменяли: ползунок Liquid Glass clear↔tinted, сайдбары до края окна, меньше иконок в меню, одинаковые радиусы окон. | Базовый скин — **Tahoe 26** (под него сделаны оба исходника). Все размеры, радиусы и кривые выносим в токены, чтобы скин Golden Gate 27 добавлялся файлом, а не переписыванием. Ползунок Liquid Glass из 27 берём сразу. |
| 2 | **Права на код vexar.** MIT-лицензия лежит только в `dock/companion` и прямо оговаривает, что не распространяется на остальной код дока. Islet — это декомпиляция закрытого `Islet.exe` (фронтенд вытащен 1:1). «Credits: vexar» — это не лицензия. | Для личного использования можно начинать. Перед любой публикацией — письменное разрешение vexar на оба проекта. |
| 3 | **Ассеты Apple.** В `island/src-frontend` лежат шрифты SF Pro и контуры SF Symbols (`sf.js`). Их нельзя распространять вне платформ Apple. То же касается обоев, звуков, курсоров и логотипа Apple. | В сборку не кладём. Шрифт: SF Pro, если установлен у пользователя, иначе Inter / Segoe UI Variable (так уже сделано в `dock/src/typography.rs`). Иконки — свой векторный набор (расширяем `dock/src/symbols.rs`). Логотип — свой, с опцией `logo.png`, как сейчас. |
| 4 | **Инъекция в чужие процессы.** Светофорные кнопки и macOS-заголовки в чужих окнах без инъекции DLL сделать нельзя. Инъекция ломает античиты. | Основное приложение — **без инъекций** (как сейчас у дока). Глубокий режим — отдельная опциональная фаза 9B со списком исключений. |

---

## 1. Что уже есть в `sources`

### `dock` — Tahoe Dock (vexar), нативный Rust, ~8 700 строк
- Рендер: D3D11 + Direct2D/DirectWrite + DirectComposition, без WebView. Захват рабочего стола через Windows.Graphics.Capture, стекло — HLSL-шейдер с 6 mip-уровнями.
- Готово: док (магнификация, bounce при запуске и при flash, плитки иконок, корзина, ресайз за разделитель, пины), Menu Bar (лого-меню, имя приложения, File/Edit/View/Window/Help через стандартные шорткаты, статус-иконки, часы), Control Center, popup-меню, Genie для minimize/restore (WinEvent hook + DWM thumbnail + вершинный шейдер), режим скриншота, скрытие при fullscreen, окно настроек на голом Win32.
- **Не доделано:** только основной монитор; смена DPI/монитора и рестарт Explorer не проверены; app tray пустой без Windhawk-компаньона; меню — не настоящие меню приложения; нет позиции слева/справа, автоскрытия, эффекта Scale, папок/стеков, перетаскивания иконок, недавних приложений; окно настроек — стандартные серые контролы.
- Цикл: собственный `PeekMessage`-цикл с рендером между пачками сообщений, состояние в `thread_local`.

### `island` — Islet (vexar), Tauri 2 + WebView2
- Фронтенд (оригинал, 1:1): `island.js` (~80 КБ, ваниль), `spring.js` (точный решатель пружин + таблица `Springs`), CSS. Активности: media, call, timer, recording, shelf, volume, battery, caps, privacy, output.
- Бэкенд (`src-tauri`, ~1 400 строк) — **реконструкция по декомпиляции**: 15 команд, 20 событий. Потоки `shell`, `audio`, `media` (SMTC), `calls`.
- **Не доделано:** заряд Bluetooth-наушников, иконки файлов в shelf, точные пороги и тайминги. Окно жёстко 1920×340 на основном мониторе.

### `liquid-glass` — свой шейдер, нативный Rust, ~700 строк
- Оверлей на весь экран, захват через DXGI Desktop Duplication, до 16 фигур (капсула, круг, сквиркл, звезда, blob, кольцо…), SDF с суперэллипсными углами, слияние фигур (`merge radius`), варианты regular/clear, подсветка от курсора, поворот источника света.
- Шейдер богаче того, что стоит в доке (в доке — упрощённая версия с другим layout uniform-буфера).

### Расхождения, которые надо свести
| Что | dock | island | liquid-glass | В Macify |
|---|---|---|---|---|
| `windows` crate | 0.62 | 0.62 | 0.58 | 0.62 |
| Edition | 2024 | 2021 | 2021 | 2024, Rust ≥ 1.88 |
| Захват | WGC | — | Desktop Duplication | WGC (dirty-rect, по монитору), DDA как запасной |
| Настройки | `%APPDATA%\Tahoe\settings.ini` | `settings.json` | — | один `settings.json` + миграция обоих |
| Пружины | `dock.rs::spring` (k=440, c=34) | `spring.js` (response/damping) | своя в `Shape::step` | один крейт `macify-motion` |
| Автозапуск | нет | `HKCU\…\Run` | нет | один переключатель |
| Трей-иконка | нет | есть | есть | одна |

---

## 2. Архитектура

### 2.1 Главное решение: гибрид «нативный композитор + WebView»
Tauri сам по себе не может дать настоящее преломляющее стекло и стабильные 120 fps для дока — WebView2 не видит пиксели под окном. Поэтому:

- **Нативный слой (Rust, D3D11/DComp)** — всё, что постоянно на экране и должно быть стеклом: Dock, Menu Bar, popup-меню, Control Center, Genie, App Switcher, Mission Control, подложки стекла.
- **WebView (Tauri-окна)** — всё, где много вёрстки и текста: Settings, Finder, Dynamic Island (уже веб), Spotlight, Quick Look.
- **Мост «Glass Regions»**: WebView-окно прозрачное, под ним нативное окно-подложка, которое рисует стекло. Фронтенд сообщает форму командой `glass_set_regions(window, [{rect, radius, variant, tint}])` — это обобщение уже существующего `set_hit_rect` из Islet. Подложка делается **владельцем** (owner) WebView-окна, поэтому Windows сам держит их Z-порядок склеенным.

### 2.2 Потоки
| Поток | Что на нём | Почему |
|---|---|---|
| main | цикл Tauri (tao), WebView-окна, трей | Tauri требует главный поток |
| compositor | окна дока/бара/меню/свитчера, свой `PeekMessage`-цикл и кадровый цикл из `dock/src/main.rs` | код дока построен на `thread_local` и привязке окон к потоку — переносится почти без изменений |
| capture | WGC-сессии по мониторам | кадры приходят независимо от UI |
| input | `WH_KEYBOARD_LL` / `WH_MOUSE_LL` (Alt-Tab, hot corners, шорткаты) | хук не должен ждать рендер, иначе Windows его снимет |
| workers | audio, media (SMTC), calls, индексация для Spotlight/Finder | уже так в Islet |

Связь: `compositor ← PostMessage(WM_SETTINGS_CHANGED и т.п.)`, `webview ← app.emit(...)`, `webview → invoke(...)`.

### 2.3 Структура репозитория
```
macify/
  Cargo.toml                 # workspace
  crates/
    macify-core/             # настройки (схема, миграции, debounce-сохранение), шина событий,
                             # single-instance, логи, автозапуск, watchdog-протокол
    macify-glass/            # liquid-glass: устройство D3D11, WGC-захват, glass.hlsl, SDF-фигуры,
                             # варианты regular/clear/tinted, Glass Regions, capture_mode
    macify-motion/           # пружины (порт spring.js + dock spring), кривые, токены, reduce motion
    macify-winshell/         # окна/приложения/иконки (apps.rs), скрытие таскбара, appbar,
                             # shell hook, WinEvent, tray-хост, хуки ввода, виртуальные столы
    macify-dock/             # dock.rs, tile.rs, genie.rs/.hlsl
    macify-menubar/          # bar.rs, popup.rs, control.rs, symbols.rs
    macify-compositor/       # поток композитора: App + кадровый цикл из dock/src/main.rs, spawn()/quit()
    macify-switcher/         # App Switcher (новое)
    macify-spaces/           # Mission Control, Hot Corners, тайлинг (новое)
    macify-island/           # audio, media, calls, shelf, explicit из Islet
    macify-files/            # бэкенд Finder: IFileOperation, миниатюры, поиск, теги (новое)
  app/src-tauri/             # бинарь macify.exe: запуск потоков, команды, окна, трей
  app/guard/                 # macify-guard.exe: watchdog (см. 2.5)
  ui/
    kit/                     # дизайн-система Tahoe: токены + компоненты
    settings/  finder/  island/  spotlight/  quicklook/
  skins/tahoe-26.toml        # размеры, радиусы, цвета, пружины
  sources/                   # исходники vexar как справочник, не трогаем
  PLAN.md  CREDITS.md
```
Фронтенд: Vite + TypeScript + Svelte 5 для Settings/Finder/Spotlight. Island остаётся на ванильном JS — переписывать 80 КБ рабочего кода незачем.

### 2.4 Настройки — одно хранилище
- `macify-core::Settings` — одна типизированная структура с секциями (`dock`, `menu_bar`, `island`, `finder`, `switcher`, `appearance`, …), `serde`, `sanitized()` как в доке.
- Файл `%APPDATA%\Macify\settings.json`, запись с задержкой 250 мс (как сейчас).
- Первая загрузка импортирует `%APPDATA%\Tahoe\settings.ini`, `pins`, `logo.png` и `settings.json` от Islet.
- Одна команда `settings_set(path, value)` → валидация → сохранение → `PostMessage` композитору → `emit("settings")` всем WebView. Изменения применяются сразу, без кнопки «Применить».

### 2.5 Безопасность системы
Macify прячет таскбар, выключает системную анимацию сворачивания и меняет рабочую область. Если процесс упадёт, всё это надо вернуть.
- `macify-guard.exe` — крошечный процесс без окна: ждёт handle основного процесса и при аварийном завершении возвращает таскбар, `SPI_SETANIMATION`, work area, обработчик папок.
- Глобальная «аварийная» комбинация (например Ctrl+Alt+Shift+Esc): выйти и всё вернуть.
- Всё, что меняет систему (реестр, обработчик папок), записывается в журнал отката и возвращается при выходе и при удалении.

---

## 3. Фазы

Размер: **S** — дни, **M** — 1–2 недели, **L** — 3–5 недель, **XL** — больше. Порядок — рекомендуемый.

### Фаза 1. Одно приложение (L)
1. `git init`, workspace, перенос кода в крейты без изменения поведения; `windows` 0.62 везде.
2. Tauri-бинарь стартует поток композитора с доком и баром; Island — Tauri-окно в том же процессе.
3. Общие настройки + миграция; один трей, один single-instance, один автозапуск.
4. `macify-guard` и аварийная комбинация.
5. Перенос 19 тестов дока, CI-команда `cargo test --workspace`.

**Готово, когда:** один `macify.exe` показывает док, бар и остров; старые настройки подхватились; при `taskkill /f` таскбар возвращается.

### Фаза 2. Движок Liquid Glass (L)
1. `macify-glass` на базе своего шейдера: SDF-фигуры, суперэллипсные углы, слияние, подсветка от курсора. Док и бар переводятся на него.
2. Варианты по Apple HIG: **regular** (blur + адаптация яркости), **clear** (+ затемнение 35% на ярком фоне), **tinted**; ползунок clear↔tinted.
3. Адаптация светлое/тёмное по яркости фона под элементом (зачаток есть в `shell.rs::bright`).
4. Один захват на монитор, общий для всех поверхностей; поддержка нескольких мониторов, смены DPI, HDR-проверка.
5. Glass Regions для WebView-окон.
6. Accessibility: Reduce Transparency (стекло → матовая заливка), Increase Contrast (обводки).
7. Бюджет: простой ≤ 3% одного ядра, анимации без кадров длиннее 1,5 интервала дисплея, захват останавливается, когда стекло не видно.

**Готово, когда:** одна и та же капсула выглядит одинаково в доке, в меню и под WebView; тест-страница «Glass Lab» показывает все варианты на светлом и тёмном фоне.

### Фаза 3. Settings в стиле System Settings (L)
1. `ui/kit`: окно с сайдбаром и поиском, toggle, slider со стеклянным бегунком, segmented control, pop-up button, stepper, color well, группы-карточки, sheet, alert, светофорные кнопки.
2. Панели и credits — см. раздел 4.
3. Удаление Win32-окна настроек из `dock/src/settings.rs` (структура `DockSettings` и её тесты остаются).

**Готово, когда:** все существующие настройки дока и острова меняются из нового окна и применяются мгновенно.

### Фаза 4. Dock до полного паритета (L)
Таблица паритета — в разделе 4.1. Крупные блоки:
1. Позиция слева/справа/снизу; автоскрытие с выездом; несколько мониторов.
2. Перетаскивание: перестановка с раздвиганием, вытаскивание с «poof», drop файла на иконку приложения, drop в корзину.
3. Правая часть дока: папки-стеки (Fan / Grid / List), свёрнутые окна-миниатюры (если выключено «Minimize into application icon»), недавние приложения.
4. Эффект Scale рядом с Genie; Genie для бокового дока; restore для окон, свёрнутых до запуска Macify.
5. Бейджи (счётчик из taskbar overlay icon), прогресс на иконке (`ITaskbarList3`-данные), меню иконки с Options → Keep in Dock / Open at Login / Show in Finder, список окон и jump list.
6. Стили иконок Default / Dark / Clear / Tinted (расширение `tile.rs`).
7. App tray без Windhawk (исследование: UIA по системному overflow против собственного хоста `Shell_TrayWnd`, который уже начат в `tray.rs`).

### Фаза 5. App Switcher — Alt-Tab как Cmd-Tab (M)
1. `WH_KEYBOARD_LL` на потоке input, перехват Alt+Tab, Alt+Shift+Tab, Alt+`.
2. HUD: стеклянная панель по центру, **приложения, а не окна**, в порядке последнего использования, выделение-плитка, имя под выбранной иконкой.
3. Поведение macOS: быстрый тап — мгновенный переход к предыдущему приложению без HUD; удержание — HUD с задержкой; Tab / Shift+Tab / ← → / мышь; **Q** — закрыть приложение, **H** — скрыть, **↑/↓** — окна приложения (App Exposé), **Esc** — отмена; отпускание Alt — активация.
4. Alt+` — перебор окон текущего приложения.
5. Опция «переносить вперёд все окна приложения» (как в macOS) или только последнее.
6. Ограничение: хук не видит ввод, когда в фокусе окно с правами администратора. Решение — запуск Macify через задание планировщика с повышенными правами (опция в настройках).

### Фаза 6. Menu Bar, Control Center, уведомления (L)
1. Настоящие меню приложения: `HMENU` для классических Win32 → UI Automation для остальных → текущие «шорткатные» меню как запасной вариант.
2. Прозрачный бар Tahoe + опция «Show menu bar background»; автоскрытие (Always / On Desktop Only / In Full Screen Only / Never).
3. Статус-иконки: перетаскивание с зажатым Alt, скрытие, батарея, Wi-Fi-список, Bluetooth, Focus, раскладка, Spotlight, настраиваемые часы.
4. Control Center: редактируемая сетка (Edit Controls, размеры модулей), Now Playing из SMTC, яркость, Night Light, перетаскивание модуля в бар.
5. Индикаторы приватности (микрофон/камера) — данные уже собирает `island/calls.rs`.
6. Notification Center и виджеты — исследование (`UserNotificationListener` требует package identity). Запасной вариант: клик по часам открывает системный центр.

### Фаза 7. Mission Control, Spaces, тайлинг, Hot Corners (L)
1. Mission Control: живые миниатюры (DWM thumbnails), разлёт окон, полоса Spaces сверху, группировка по приложению.
2. Spaces поверх виртуальных столов Windows (документированный `IVirtualDesktopManager` + недокументированный COM для переключения — риск поломки при обновлениях Windows).
3. App Exposé, Show Desktop (клик по обоям раздвигает окна).
4. Тайлинг как в macOS: перетаскивание к краям, к бару — на весь экран, отступы, удержание Alt; действие двойного клика по заголовку (Fill / Zoom / Minimize / No Action).
5. Hot Corners с модификаторами.
6. Stage Manager — после всего остального, отдельным решением.

### Фаза 8. Finder (XL)
Собственный файловый менеджер, а не перекраска Explorer.
1. Окно: стеклянный сайдбар (Favorites / Locations / Tags), тулбар со стеклянными группами, вкладки, path bar, status bar, панель предпросмотра.
2. Виды: Icons, List, Columns, Gallery; сортировка, группировка, «Keep folders on top».
3. Операции через `IFileOperation` (системный прогресс, undo, корзина); миниатюры через `IShellItemImageFactory`; слежение за папками; поиск через Windows Search.
4. Quick Look по пробелу с анимацией вылета из иконки; Get Info; переименование по Enter; теги с цветными точками; цвет и значок папки (как в Tahoe).
5. Контекстное меню в стиле macOS + пункт «Show more options» с родным shell-меню.
6. Finder Settings: General, Tags, Sidebar, Advanced.
7. Интеграция (опции, обратимо): Win+E открывает Finder; Finder как обработчик папок; иконка Finder первой в доке.
8. Рабочий стол (скрытие иконок Explorer, свои иконки и стеки) — второй очередью.

### Фаза 9. Spotlight и Apps (M)
Alt+Space (настраивается): приложения, файлы, действия, калькулятор, история буфера — как вкладки Spotlight в Tahoe. Вид «Apps» заменяет Launchpad.

### Фаза 10. Окна и система
- **10A, без инъекций (M):** анимации открытия/закрытия через оверлей (механизм Genie уже умеет «снимать» окно), цвет акцента и выделения, тема Light/Dark/Auto с синхронизацией в Windows, свои курсоры, обои и звуки в духе Tahoe, экран «About This PC».
- **10B, опционально, с инъекцией (XL, экспериментально):** светофорные кнопки, радиусы и тени окон. Выключено по умолчанию, список исключений, автоотключение для игр и процессов с античитом.

### Фаза 11. Сведение анимаций и выпуск (L)
1. Аудит по каталогу из раздела 5: покадровое сравнение с записью настоящей macOS.
2. Устойчивость: рестарт Explorer, сон/пробуждение, смена монитора и DPI, RDP, fullscreen-игры.
3. Установщик (Tauri NSIS + WebView2 bootstrap), автообновление с Forgejo-релизов, деинсталлятор с полным откатом.
4. Локализация: UI на английском (как названия в macOS), затем RU/UK.

---

## 4. Настройки

Сайдбар окна Settings: **General · Appearance · Menu Bar · Control Center · Desktop & Dock · Dynamic Island · App Switcher · Mission Control & Hot Corners · Windows · Finder · Spotlight · Accessibility · About**.

### 4.1 Desktop & Dock — паритет с macOS
| Настройка macOS (Desktop & Dock) | В Tahoe Dock сейчас | Macify |
|---|---|---|
| Size | есть (60–160%) | переносим |
| Magnification | есть (1.00–2.20×) | переносим + выключатель |
| Position on screen (Left / Bottom / Right) | нет | фаза 4 |
| Minimize windows using (Genie / Scale) | только Genie вкл/выкл | фаза 4 |
| Window title bar double-click action | нет | фаза 7 |
| Minimize windows into application icon | всегда да | фаза 4 |
| Automatically hide and show the Dock | нет | фаза 4 |
| Animate opening applications | есть (bounce) | переносим |
| Show indicators for open applications | есть | переносим |
| Show suggested and recent apps in Dock | нет | фаза 4 |
| Tiling: края экрана, menu bar, Alt, отступы | нет | фаза 7 |
| Mission Control: группировка, Spaces, шорткаты | нет | фаза 7 |
| Hot Corners | нет | фаза 7 |
| Show Desktop по клику на обои | нет | фаза 7 |
| *Доп. от vexar:* Hover influence range, Icon spacing, Glass frost, Window animation duration, Show app names on hover | есть | сохраняем в группе «Advanced» |

Внизу панели: **«Dock and window effects based on Tahoe Dock by vexar»**.

### 4.2 Appearance
Appearance (Auto / Light / Dark) · Liquid Glass (ползунок Clear ↔ Tinted) · Theme color · Text highlight color · Icon & widget style (Default / Dark / Clear / Tinted) · Folder color · Sidebar icon size · Tint window background with wallpaper color · шрифт интерфейса (SF Pro, если установлен).

### 4.3 Dynamic Island
Из Islet: Hide when idle · Hide system volume popup · Show calls · Show in fullscreen · Artwork glow · Explicit badge · Compact style (Inline / Stacked / Minimal). Новое: выбор монитора, вкл/выкл каждой активности, положение относительно бара.
Внизу панели: **«Dynamic Island based on Islet by vexar»**.

### 4.4 Остальные панели
- **General:** Open at login, запуск с повышенными правами, аварийная комбинация, импорт/экспорт настроек, обновления.
- **Menu Bar:** автоскрытие, фон бара, состав и порядок иконок, формат часов, свой логотип.
- **Control Center:** модули и их размеры.
- **App Switcher:** вкл/выкл перехват Alt-Tab, задержка HUD, размер иконок, «все окна вперёд», Alt+`.
- **Windows:** эффекты открытия/закрытия, длительность, глубокий режим (10B) и исключения.
- **Finder:** General / Tags / Sidebar / Advanced, Win+E, обработчик папок.
- **Accessibility:** Reduce Motion, Reduce Transparency, Increase Contrast.
- **About:** версия, **Credits: vexar — Tahoe Dock и Islet**, свой Liquid Glass, Abdullah Masood (поведенческий референс minimize-анимации, указан в `companion/NOTICE.txt`), лицензии зависимостей.

Credits также в `CREDITS.md` и в пункте лого-меню «About Macify».

---

## 5. Анимации

Apple не публикует кривые и длительности — в HIG только принципы (краткость, отменяемость, уважение Reduce Motion). Поэтому точность берём измерением:
1. Референс-записи настоящей macOS 26 (120 fps) на каждую анимацию из каталога.
2. Покадровый разбор → параметры пружины (`response`, `damping`) или кривая → запись в `skins/tahoe-26.toml`.
3. Dev-страница **Motion Lab**: референс и Macify рядом, замедление, наложение.
4. Каждая анимация прерываема и имеет вариант для Reduce Motion (так уже сделано в доке).

| Область | Анимации | Состояние |
|---|---|---|
| Dock | магнификация, bounce запуска, bounce внимания, появление/исчезновение иконки, подписи | есть, сверить |
| Dock | раздвигание при перетаскивании, poof, автоскрытие, раскрытие стека Fan/Grid, индикатор | новое |
| Окна | Genie minimize/restore | есть, сверить; добавить боковой док |
| Окна | Scale, открытие, закрытие, zoom/fill, вход в fullscreen | новое |
| Меню | открытие, мигание выбранного пункта и затухание, переход между соседними меню, подменю | частично (`popup.rs`) |
| Control Center | раскрытие из иконки, морфинг модуля в детальный вид, стеклянный бегунок | частично (`control.rs`) |
| Island | все морфы compact ↔ expanded, пузырь, halo, waveform | есть (оригинальный фронтенд), сверить пороги |
| App Switcher | появление HUD, перемещение выделения, исчезновение | новое |
| Mission Control | разлёт окон, полоса Spaces, смена Space, Show Desktop | новое |
| Finder | Quick Look из иконки, открытие папки, spring-loading, переименование, вкладки | новое |
| Контролы | toggle, slider (бегунок превращается в стекло), segmented, sheet, alert, popover | новое, в `ui/kit` |
| Spotlight | появление, рост списка результатов | новое |

Единый источник пружин — `macify-motion`: порт `spring.js::solve` на Rust плюс экспорт тех же токенов в CSS `linear()` для WebView, чтобы нативная и веб-часть двигались одинаково.

---

## 6. Чего достичь нельзя или трудно

| Ограничение | Причина | Что делаем |
|---|---|---|
| Заголовки и кнопки чужих окон | нужен код внутри чужого процесса | фаза 10B, опционально |
| Стекло не попадает в запись экрана | окна исключены из захвата, иначе стекло снимает само себя | режим скриншота из дока сохраняем |
| DRM-видео чёрное в Genie и стекле | защита контента Windows | принять |
| Alt-Tab поверх окон администратора | UIPI | запуск с повышенными правами |
| Ctrl+Alt+Del, экран блокировки, UAC | защищённый рабочий стол | не трогаем |
| Память | WebView2 добавляет ~150–250 МБ | Settings/Finder создаются по требованию и уничтожаются при закрытии; постоянно живёт только Island |
| Spaces | недокументированный COM | изоляция в одном модуле, отключение при несовместимой сборке Windows |
| «Каждая анимация 1:1» | у Apple закрытые параметры | измерение по записям, Motion Lab |

---

## 7. Проверка качества
- Юнит-тесты: настройки и миграции, пружины, геометрия дока, протоколы (база — 19 тестов дока).
- Эталонные кадры шейдера стекла (рендер в текстуру → сравнение с PNG).
- Тест-матрица: 100/150/200% DPI, 60/120/144 Гц, 1–3 монитора, светлая/тёмная тема, Windows 11 23H2/24H2/25H2.
- Ручной сценарий восстановления после падения перед каждым релизом.

---

## 8. Источники
- Apple: [Change Desktop & Dock settings](https://support.apple.com/guide/mac-help/change-desktop-dock-settings-mchlp1119/mac), [Change Appearance settings (macOS 26)](https://support.apple.com/guide/mac-help/change-appearance-settings-mchlp1225/26/mac/26), [Use Control Center](https://support.apple.com/guide/mac-help/quickly-change-settings-mchl50f94f8f/26/mac/26)
- Apple Developer: [Adopting Liquid Glass](https://developer.apple.com/documentation/technologyoverviews/adopting-liquid-glass), [HIG — Materials](https://developer.apple.com/design/human-interface-guidelines/materials), [HIG — Motion](https://developer.apple.com/design/human-interface-guidelines/motion), [WWDC25 219 — Meet Liquid Glass](https://developer.apple.com/videos/play/wwdc2025/219/), [WWDC25 310 — AppKit and the new design](https://developer.apple.com/videos/play/wwdc2025/310/)
- Версии: [9to5Mac — macOS 27.2.1 Golden Gate, Tahoe 26.7.3](https://9to5mac.com/2026/11/09/apple-releases-macos-27-2-1-golden-gate-tahoe-26-7-3-and-sequoia-15-8-3/), [9to5Mac — изменения дизайна в Golden Gate](https://9to5mac.com/2026/06/09/macos-27-golden-gate-includes-these-changes-that-tahoe-critics-will-appreciate/)
