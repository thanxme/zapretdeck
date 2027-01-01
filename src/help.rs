//! Built-in offline user manual: application usage and how each module works.
//! Text lives in code so it is always available offline and switches language
//! together with the UI.

pub struct Topic {
    pub id: &'static str,
    pub category_ru: &'static str,
    pub category_en: &'static str,
    pub title_ru: &'static str,
    pub title_en: &'static str,
    pub body_ru: &'static str,
    pub body_en: &'static str,
}

pub fn topics() -> &'static [Topic] {
    &TOPICS
}

pub fn title(t: &Topic, ru: bool) -> &'static str {
    if ru {
        t.title_ru
    } else {
        t.title_en
    }
}

pub fn category(t: &Topic, ru: bool) -> &'static str {
    if ru {
        t.category_ru
    } else {
        t.category_en
    }
}

pub fn body(t: &Topic, ru: bool) -> &'static str {
    if ru {
        t.body_ru
    } else {
        t.body_en
    }
}

/// Case-insensitive search over category, title and body. All words in the
/// query must occur somewhere in the topic.
pub fn matches_query(t: &Topic, query: &str, ru: bool) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    let haystack = format!(
        "{}\n{}\n{}",
        category(t, ru),
        title(t, ru),
        body(t, ru)
    )
    .to_lowercase();
    q.split_whitespace().all(|word| haystack.contains(word))
}

static TOPICS: [Topic; 13] = [
    Topic {
        id: "quick_start",
        category_ru: "Основы",
        category_en: "Basics",
        title_ru: "Быстрый старт",
        title_en: "Quick start",
        body_ru: r#"# Что такое ZapretDeck
ZapretDeck — менеджер для Windows, который объединяет управление обходом DPI-блокировок через zapret, локальный Telegram-прокси, проверку DPI-детектором, обновления, резервные копии и проверку целостности файлов. Приложение не заменяет zapret, а помогает правильно настроить, запустить и обслуживать его.

## Первый запуск
- Менеджер работает с папкой zapret, в которой лежит файл ZapretDeck.exe. Если файлы zapret не найдены, Главное предложит скачать официальный архив.
- Для запуска службы Windows и работы драйвера WinDivert нужны права администратора. Без них доступны чтение состояния, нативный Telegram-прокси, DPI-детектор и часть настроек.
- При первом запуске открывается мастер настройки: папка zapret → проверка окружения → выбор стратегии → включение обхода → Telegram-прокси (по желанию) → «Интерфейс и запуск» (тема, автозапуск, ярлык). Мастер можно пропустить и запустить заново в «Настройки приложения → Настройка и обслуживание».\n- На первом экране мастер проверяет, доступно ли обновление zapret, и показывает кнопку «Профиль и отчёт для поддержки…»: она открывает мастер «Настройка и обслуживание» (сохранить или импортировать профиль, подготовить отчёт для поддержки).
- Язык RU/EN и тема переключаются в верхней панели. Доступны четыре темы: стандартные нейтральные «Светлая» и «Тёмная» и тематические с фоновыми артами «Лунная принцесса» (тёмная) и «Тушь и красный» (светлая); выбрать тему можно карточками с превью в разделе «Настройки приложения → Интерфейс» или на последнем шаге мастера. Значок солнца/луны переключает светлую и тёмную тему внутри выбранного семейства. Масштаб интерфейса 100–150% находится в разделе «Настройки приложения → Интерфейс».
- Левое меню сворачивается в узкую панель иконок и разворачивается обратно кнопкой с тремя полосками в левом верхнем углу; состояние запоминается.

## С чего начать
- На Главном проверьте статус обхода; выберите стратегию в разделе «Стратегии» и запустите её вручную или как службу Windows.
- Подбор стратегии — если обход не работает или вы хотите найти лучший вариант для вашего провайдера, запустите тесты стратегий.
- Списки — добавьте свои домены в обход или исключения, если нужных сайтов нет в официальных списках.
- Telegram-прокси — отдельный локальный MTProto-прокси для Telegram Desktop, если Telegram работает нестабильно.
- DPI-детектор — проверьте, что именно ограничивает провайдер: DNS, домены, TCP, SNI или доступ к Telegram.
- В левом меню расположены разделы: Главное, Сторож соединения, Стратегии, Подбор стратегии, Списки, Настройки zapret, Telegram-прокси и DPI-детектор. Внизу закреплены «Настройки приложения» и компактная строка с путём к папке zapret. Подразделы открываются чипами в верхней части страницы.
- Сторож соединения — фоновые проверки, автоперезапуск обхода и (по желанию) подбор новой стратегии; вынесен в отдельный пункт левого меню сразу под «Главное».
- Настройки zapret — журнал zapret, обновления и бэкапы, целостность файлов, скрытие WinDivert и расположение zapret.
- Настройки приложения — запуск и окно, интерфейс, журнал приложения, обновление ZapretDeck, настройка и обслуживание (мастер настройки, перенос профиля и отчёт для поддержки), сброс и удаление данных.

## Где хранятся данные
- Настройки, уведомления, история обновлений, журналы и резервные копии списков: %APPDATA%\ZapretDeck.
- Журналы: %APPDATA%\ZapretDeck\logs (zapret.log, app.log, tgproxy.log, dpi.log).
- Резервные копии zapret: рядом с папкой zapret, в папках вида «<имя zapret> backup <дата>».
- Пользовательские списки: в папке lists внутри папки zapret.
- Результаты тестов стратегий: utils\test results внутри папки zapret.

## Полезно знать
- Приложение не отправляет телеметрию. Сеть используется для проверки обновлений, загрузки списков и модулей с GitHub, проверок DPI-детектора и работы Telegram-прокси.
- Справка открывается кнопкой «?» в верхней панели рядом с колокольчиком или клавишей F1. Окно справки не блокирует работу приложения; закрывается по Esc, F1 или крестику.
"#,
        body_en: r#"# What ZapretDeck is
ZapretDeck is a Windows manager that brings together control of DPI bypass through zapret, a local Telegram proxy, DPI detector checks, updates, backups and file integrity. It does not replace zapret; it helps you configure, run and maintain it.

## First launch
- The manager works with a zapret folder containing ZapretDeck.exe. If zapret files are not found, Overview offers to download the official archive.
- Administrator rights are required to install/run the Windows service and manage the WinDivert driver. Without them, status reading, the native Telegram proxy, the DPI detector and some settings remain available.
- The setup wizard opens on first launch: zapret folder → environment check → strategy selection → enabling the bypass → Telegram proxy (optional) → “Appearance and startup” (theme, autostart, shortcut). The wizard can be skipped and re-run in “App settings → Setup and maintenance”.\n- On its first screen the wizard checks whether a newer zapret release is available and shows the “Profile and support report…” button, which opens the “Setup and maintenance” wizard (save or import a profile, prepare a support report).
- The RU/EN language and the theme are switched in the top bar. Four themes are available: the standard neutral “Light” and “Dark” and the themed artwork skins “Moon Princess” (dark) and “Ink & Red” (light); pick one with the preview cards in “App settings → Interface” or on the last step of the wizard. The sun/moon icon swaps light and dark inside the selected family. Interface scale 100–150% is in “App settings → Interface”.
- The left menu collapses into a narrow icon rail and expands back with the three-line button in the top-left corner; the state is remembered.

## Where to start
- Check the bypass status in Overview; choose a strategy in the “Strategies” section and start it manually or as a Windows service.
- Strategy finder — if the bypass does not work or you want the best option for your provider, run strategy tests.
- Lists — add your own domains to the bypass or exclusions if the official lists do not cover them.
- Telegram proxy — a separate local MTProto proxy for Telegram Desktop when Telegram is unstable.
- DPI detector — find out what exactly your provider limits: DNS, domains, TCP, SNI or access to Telegram.
- The left menu contains Overview, Strategies, Strategy finder, Lists, zapret settings, Telegram proxy and DPI detector. App settings and a compact zapret folder path row are pinned at the bottom. Subsections open with chips at the top of each page.
- Connection watchdog — background checks, automatic bypass restart and optional strategy reselect; lives in the top-level “Connection watchdog” page right under Overview.
- Сторож соединения — фоновые проверки, автоперезапуск обхода и (по желанию) подбор новой стратегии; вынесен в отдельный пункт левого меню сразу под «Главное».
- zapret settings — zapret log, updates and backups, file integrity, WinDivert hiding and zapret location.
- App settings — launch and window, interface, application log, ZapretDeck update, setup and maintenance (setup wizard, profile transfer and support report), reset and data removal.

## Where data is stored
- Settings, notifications, update history, logs and list backups: %APPDATA%\ZapretDeck.
- Logs: %APPDATA%\ZapretDeck\logs (zapret.log, app.log, tgproxy.log, dpi.log).
- zapret backups: next to the zapret folder, in folders named “<zapret name> backup <date>”.
- User lists: in the lists folder inside the zapret folder.
- Strategy test results: utils\test results inside the zapret folder.

## Good to know
- The app sends no telemetry. Network access is used for update checks, GitHub lists/modules, DPI detector checks and the Telegram proxy.
- Help opens with the “?” button in the top bar next to the bell or with F1. The help window is non-modal; close it with Esc, F1 or the close button.
"#,
    },
    Topic {
        id: "zapret_how",
        category_ru: "Основы",
        category_en: "Basics",
        title_ru: "Как работает zapret",
        title_en: "How zapret works",
        body_ru: r#"# DPI и обход
DPI (Deep Packet Inspection) — глубокая проверка пакетов, которую используют провайдеры и сети для анализа и ограничения трафика. Система смотрит на содержимое и признаки соединений: домены, SNI в TLS, QUIC, TCP-параметры и другое.

zapret — набор утилит для Windows, который перехватывает пакеты через драйвер WinDivert и применяет методы обхода DPI: фрагментацию, изменение TTL, десинхронизацию TCP, отправку fake-пакетов и другие приёмы. Это не VPN и не прокси: трафик идёт напрямую, но отправляется так, чтобы DPI не распознал соединение как блокируемое.

## Из чего состоит zapret
- WinDivert (WinDivert.dll, WinDivert64.sys) — драйвер перехвата сетевых пакетов. Он является частью zapret и может вызывать ложные срабатывания антивирусов.
- winws.exe / winws2.exe — основной процесс обхода, который запускается с параметрами выбранной стратегии.
- Стратегии — файлы .bat в корне папки zapret (например, general.bat и его варианты). В них заданы методы обхода, порты, списки и другие параметры.
- service.bat — служебный скрипт управления службой Windows «zapret», списками и статусом.
- lists — списки доменов (hostlist) и IP-адресов (ipset), по которым zapret решает, какой трафик обрабатывать.
- utils — вспомогательные скрипты, тесты, игровой фильтр, настройки YouTube WS-фильтра.

## Как запускается обход
- Вручную: запускается отдельный процесс winws с выбранной стратегией. Он работает, пока процесс жив; после перезагрузки Windows обход нужно запускать снова.
- Как служба Windows: стратегия устанавливается как служба «zapret» и может запускаться автоматически вместе с Windows. Менеджер при этом можно закрыть или свернуть в трей.
- Одновременно должен работать один вариант обхода. При смене стратегии, режима IPSet, игрового фильтра или списков менеджер останавливает и заново запускает обход тем же способом.

## Списки и фильтры
- Hostlist (list-general.txt, list-google.txt и пользовательские списки) определяет домены, для которых применяется обход. Поддомены учитываются автоматически; знак ^ в начале отключает сопоставление поддоменов.
- IPSet (ipset-all.txt, ipset-exclude.txt) определяет IP-адреса и подсети. Режим IPSet в Главном: «Выключен» — список не используется, «По списку» — используются адреса из ipset-all.txt, «Все адреса» — обход применяется ко всем адресам (доступно в новых версиях).
- Игровой фильтр расширяет обход на TCP/UDP-порты игр и приложений (диапазон 1024–65535). В старых версиях доступен только вариант «выключен/включён», в новых — режимы «Выключен», «TCP + UDP», «TCP» и «UDP».
- YouTube WS-фильтр (если поддерживается версией) добавляет методы для YouTube: ws-fake, ws-disorder, ws-disorder2 или отключён.

## Важно понимать
- Универсальной стратегии нет: результат зависит от провайдера, региона, оборудования и текущих правил блокировки. Если стратегия перестала работать, обновите zapret и списки или подберите другую стратегию.
- Обход не шифрует трафик и не скрывает ваш IP. Он не помогает при полном отсутствии интернета или ограничениях, требующих других методов.
- Антивирус или защитник Windows может блокировать WinDivert или службу. Добавьте папку zapret в исключения, если доверяете источнику файлов.
"#,
        body_en: r#"# DPI and bypass
DPI (Deep Packet Inspection) is deep packet analysis used by providers and networks to inspect and restrict traffic. It looks at connection contents and patterns: domains, TLS SNI, QUIC, TCP parameters and more.

zapret is a set of Windows tools that intercepts packets through the WinDivert driver and applies DPI bypass methods: fragmentation, TTL changes, TCP desynchronization, fake packets and other techniques. It is not a VPN or a proxy: traffic still goes directly, but is sent so that DPI does not recognize it as blocked traffic.

## What zapret consists of
- WinDivert (WinDivert.dll, WinDivert64.sys) — the packet interception driver. It is part of zapret and may trigger antivirus false positives.
- winws.exe / winws2.exe — the main bypass process started with the selected strategy parameters.
- Strategies — .bat files in the zapret root folder (for example, general.bat and its variants). They define bypass methods, ports, lists and other parameters.
- service.bat — the helper script that manages the Windows service “zapret”, lists and status.
- lists — domain lists (hostlist) and IP lists (ipset) that tell zapret which traffic to process.
- utils — helper scripts, tests, game filter and YouTube WS filter settings.

## How the bypass starts
- Manually: a separate winws process is started with the selected strategy. It runs while the process is alive; after a Windows restart it must be started again.
- As a Windows service: the strategy is installed as the “zapret” service and can start automatically with Windows. The manager can then be closed or minimized to tray.
- Only one bypass should run at a time. When the strategy, IPSet mode, game filter or lists change, the manager stops and restarts the bypass in the same way it was running.

## Lists and filters
- Hostlist (list-general.txt, list-google.txt and user lists) defines domains that use the bypass. Subdomains are included automatically; a leading ^ disables subdomain matching.
- IPSet (ipset-all.txt, ipset-exclude.txt) defines IP addresses and subnets. IPSet mode in Overview: “Disabled” — the list is not used, “From list” — use addresses from ipset-all.txt, “All addresses” — apply bypass to all addresses (available in newer versions).
- Game filter extends the bypass to TCP/UDP game and app ports (fixed range 1024–65535). Older versions offer only “disabled/enabled”; newer ones offer the modes “Disabled”, “TCP + UDP”, “TCP” and “UDP”.
- YouTube WS filter (if supported by the version) adds YouTube methods: ws-fake, ws-disorder, ws-disorder2 or disabled.

## Important
- There is no universal strategy: results depend on your provider, region, equipment and current blocking rules. If a strategy stops working, update zapret and lists or select another strategy.
- The bypass does not encrypt traffic or hide your IP. It cannot help with a complete lack of internet or restrictions that require other methods.
- Antivirus or Windows Defender may block WinDivert or the service. Add the zapret folder to exclusions if you trust the file source.
"#,
    },
    Topic {
        id: "strategies",
        category_ru: "Основы",
        category_en: "Basics",
        title_ru: "Стратегии и тесты",
        title_en: "Strategies and tests",
        body_ru: r#"# Стратегии
Стратегия — это .bat-файл с параметрами запуска winws: методами обхода, портами, списками и другими настройками. Файлы стратегий лежат в корне папки zapret. Названия вроде general.bat, general (ALT).bat обозначают разные наборы методов; какой из них лучше подходит вашему провайдеру, показывают тесты.

## Запуск вручную или службой
- В разделе «Стратегии»: выберите файл в списке и нажмите «Включить стратегию» или «Установить службой».
- Ручной запуск работает как отдельный процесс winws. Он удобен для проверки, но не запускается автоматически после перезагрузки Windows.
- Служба Windows «zapret» запускает выбранную стратегию автоматически (в том числе при старте Windows) и работает без открытого менеджера. Установка службы требует прав администратора.
- Остановить обход можно кнопкой «Остановить обход» в разделе «Главное» или на странице «Стратегии». Она останавливает и службу, и отдельный процесс winws.
- При смене стратегии, режима IPSet, игрового фильтра, YouTube WS-фильтра или списков запущенный обход перезапускается автоматически.

## Память стратегий по сетям
- Приложение определяет текущую сеть: Wi-Fi по имени сети (SSID), Ethernet и раздачу с телефона — по адаптеру и шлюзу; VPN и виртуальные адаптеры не учитываются.
- На странице «Стратегии» карточка «Сеть» показывает текущую сеть и закреплённую за ней стратегию. Выделите стратегию в списке и нажмите «Запомнить выбранную», чтобы закрепить её за этой сетью; «Открепить» снимает закрепление, «Все сети…» открывает список сохранённых сетей (переименование, смена стратегии, удаление).
- Переключатель «Переключать стратегию при смене сети» включает автопереключение: если при подключении к сети с закреплённой стратегией обход запущен (службой или вручную) и работает другая стратегия, он переключится на закреплённую тем же способом. Остановленный обход при смене сети не запускается; переключение откладывается, пока идут тесты, обновления или открыт диалог.
- Лучшая стратегия, найденная автоматическим подбором (по расписанию или по триггеру мониторинга), сохраняется для текущей сети. В окне результатов ручного теста есть кнопка «Запомнить для сети …».
- Имена сетей и соответствия хранятся только на этом компьютере в %APPDATA%\ZapretDeck\network-strategies.json и никуда не отправляются; в общий журнал приложения имена сетей не записываются.

## Подбор стратегии
Раздел «Подбор стратегии» помогает найти рабочую стратегию для вашего подключения.
- Тесты проверяют доступность сайтов и признаки DPI-ограничений для разных стратегий. Во время теста обход временно останавливается, поэтому не запускайте тесты во время игр, созвонов и важных загрузок.
- Доступны «Общий тест» (HTTP + DPI), «HTTP-тест» и «DPI-тест». Результаты сохраняются в utils\test results, а история прогонов — в журнале тестов.
- Автоподбор стратегий может запускаться по расписанию (каждые 1, 3, 6, 12 или 24 часа) или по триггеру мониторинга сторожа; в обоих случаях он применяет лучшую найденную стратегию. Режим выбирается в списке «Когда запускать».
- Триггер мониторинга смотрит историю сторожа за 24 часа: подбор запускается, когда доступность ниже 99 % (не менее 30 проверок) или набралось 3 сбоя. «Следить за соединением» и «Вести историю мониторинга» при включении триггера включаются автоматически (выключение любого из них выключает автоподбор по триггеру); нужны запущенный обход и обычный режим наблюдения (без паузы и починки). Повторно — не чаще раза в 12 часов; любой автоматический общий тест (в том числе подбор сторожа) тоже начинает этот 12-часовой отсчёт. Во время теста обход останавливается, поэтому он не запускается, если идёт другой тест, обновление или открыт диалог. Если для вашей версии zapret тесты не поддерживаются, раздел скрыт.
- Лучший результат применяется тем же способом, которым работал обход до теста: служба остаётся службой, ручной запуск — ручным. Если обход не был запущен, лучшая стратегия устанавливается как служба.
- Очистка результатов удаляет отчёты test_results_*.txt и журнал прогонов; по умолчанию файлы перемещаются в корзину и могут быть восстановлены.

## Если стратегия не работает
- Проверьте, что обход действительно запущен: Главное → Статус.
- Обновите списки IPSet/hosts и версию zapret.
- Проверьте режим IPSet: при «Выключен» список ipset-all.txt не используется, при «По списку» используется только он.
- Убедитесь, что сайт не попал в list-exclude-user.txt или ipset-exclude-user.txt.
- Проверьте целостность файлов: возможно, файлы zapret повреждены или заменены.
- Конфликтовать могут VPN, другой прокси, сторонний winws/winws2, антивирус или служба другого экземпляра zapret. Диагностика на Главном помогает найти конфликты.
"#,
        body_en: r#"# Strategies
A strategy is a .bat file with winws launch parameters: bypass methods, ports, lists and other settings. Strategy files live in the zapret root folder. Names like general.bat or general (ALT).bat mean different sets of methods; tests show which one fits your provider best.

## Starting manually or as a service
- In the “Strategies” section: select a file in the list and press “Enable strategy” or “Install as service”.
- Manual launch runs a separate winws process. It is handy for testing but does not start automatically after a Windows restart.
- The Windows service “zapret” starts the selected strategy automatically (including at Windows startup) and works without the manager window open. Installing the service requires administrator rights.
- Stop the bypass with “Stop bypass” in the “Overview” section or on the “Strategies” page. It stops both the service and a standalone winws process.
- Changing the strategy, IPSet mode, game filter, YouTube WS filter or lists restarts a running bypass automatically.

## Per-network strategy memory
- The app detects the current network: Wi-Fi by its name (SSID), Ethernet and phone tethering by adapter and gateway; VPNs and virtual adapters are ignored.
- On the “Strategies” page the “Network” card shows the current network and the strategy pinned to it. Select a strategy in the list and press “Remember selected” to pin it to this network; “Unpin” removes the pin and “All networks…” opens the list of saved networks (rename, change strategy, delete).
- The “Switch strategy when the network changes” toggle enables automatic switching: when a network with a pinned strategy is connected and the bypass is running (as a service or manually) with another strategy, it switches to the pinned one the same way. A stopped bypass is never started by a network change; the switch is deferred while tests, updates or a dialog are in progress.
- The best strategy found by automatic selection (on a schedule or by the monitoring trigger) is saved for the current network automatically. The manual test result dialog has a “Remember for …” button.
- Network names and pins are stored on this computer only in %APPDATA%\ZapretDeck\network-strategies.json and are never sent anywhere; network names are not written to the shared application log.

## Strategy finder
The “Strategy finder” section helps you find a working strategy for your connection.
- Tests check website availability and DPI restriction signs for different strategies. The bypass is stopped temporarily during a test, so do not run tests during games, calls or important downloads.
- “Full test” (HTTP + DPI), “HTTP test” and “DPI test” are available. Results are saved to utils\test results, and the run journal keeps test history.
- Strategy auto-selection can run on a schedule (every 1, 3, 6, 12 or 24 hours) or by the watchdog monitoring trigger; either way it applies the best strategy found. The mode is chosen in the “When to run” list.
- The monitoring trigger uses the watchdog history for 24 hours: selection starts when availability is below 99% (at least 30 checks) or 3 checks failed. Turning on the trigger turns on “Watch the connection” and “Keep monitoring history” automatically (turning either of them off turns the trigger-based auto-selection off); the bypass must be running and the watchdog must be in its normal monitoring phase (not paused or repairing). It runs at most once per 12 hours; any automatic full test (including the watchdog reselect) also starts this 12-hour cooldown. A test stops the bypass, so it is postponed while another test, update or dialog is in progress. If your zapret version does not support tests, the section is hidden.
- The best result is applied the same way the bypass was running before the test: a service stays a service, a manual launch stays manual. If the bypass was not running, the best strategy is installed as a service.
- Clearing results removes test_results_*.txt reports and the run journal; by default files go to the Recycle Bin and can be restored.

## If a strategy does not work
- Make sure the bypass is actually running: Overview → Status.
- Update IPSet/hosts lists and the zapret version.
- Check the IPSet mode: “Disabled” does not use ipset-all.txt, “From list” uses only that list.
- Make sure the site is not in list-exclude-user.txt or ipset-exclude-user.txt.
- Check file integrity: zapret files may be damaged or replaced.
- VPNs, another proxy, third-party winws/winws2, antivirus or another zapret instance service may conflict. Diagnostics on Overview helps find conflicts.
"#,
    },
    Topic {
        id: "lists",
        category_ru: "Основы",
        category_en: "Basics",
        title_ru: "Пользовательские списки",
        title_en: "User lists",
        body_ru: r#"# Назначение
Пользовательские списки позволяют дополнить официальные списки zapret своими доменами и IP-адресами. Они лежат в папке lists внутри папки zapret.

## Три файла
- list-general-user.txt — домены, которые нужно дополнительно обрабатывать обходом.
- list-exclude-user.txt — домены, которые не нужно обрабатывать обходом (например, банки, госуслуги, игры).
- ipset-exclude-user.txt — IP-адреса и подсети, исключённые из обхода.

Официальные списки (list-general.txt, list-google.txt, list-exclude.txt, ipset-exclude.txt, ipset-all.txt) обновляются вместе с zapret или через кнопки обновления списков. Редактор в разделе «Списки» их не изменяет.

## Формат записей
- Одна запись в строке. Строки, начинающиеся с #, являются комментариями.
- Домены: например, example.com. Поддомены учитываются автоматически. Знак ^ в начале (например, ^example.com) отключает сопоставление поддоменов. Не используйте http://, пути, @, порты и пробелы.
- IP-адреса: IPv4 или IPv6, при необходимости с маской: 203.0.113.10 или 203.0.113.0/24.
- Пустой файл сохранить нельзя: оставьте хотя бы одну запись или комментарий # Never leave this file empty.
- Значения domain.example.abc и 203.0.113.113/32 — примеры-заглушки из официального архива. Они ничего не меняют; замените их на нужные адреса или оставьте, если список пока пуст.
- Одинаковые записи в одном списке не нужны; редактор предупреждает о дублях.

## Редактирование и сохранение
- Списки редактируются прямо в полях карточек, как в Блокноте: ввод, вставка, удаление и комментарии работают как в обычном текстовом редакторе.
- Кнопка «Развернуть» / «Свернуть» под полем разворачивает его на весь текст или возвращает компактную высоту. В свёрнутом виде поле прокручивается полосой справа, как журналы: колесо мыши работает над правой полосой, а над остальной частью поля прокручивает страницу.
- «Сохранить» сохраняет один список, Ctrl+S или «Сохранить все» — все изменённые списки. Кнопка «Отменить правки» возвращает версию файла с диска после подтверждения.
- Сохранение атомарное: UTF-8 без BOM, переводы строк CRLF, завершающий перевод строки. Перед сохранением предыдущая версия файла копируется в %APPDATA%\ZapretDeck\list-backups.
- После сохранения изменения вступают в силу только после перезапуска обхода. Если обход запущен, в карточке списка появляется предложение перезапустить его.
- При изменении файла вне приложения (например, в Блокноте) неизменённое поле перезагрузится автоматически. Если у вас есть несохранённые правки, появится выбор: «Загрузить с диска» или «Оставить мои изменения».
- Несохранённые правки защищены: при уходе из раздела или закрытии приложения появится подтверждение, а автоматическое обновление не применяется, пока правки не сохранены или не отменены.

## Файл hosts
- В «Главное» → «Обновить hosts» можно скачать официальный список записей и открыть диалог «Обновление файла hosts». В нём показано, сколько записей будет добавлено и какие именно строки новые; уже существующие записи не дублируются.
- «Добавить записи» дописывает только отсутствующие в hosts записи, не меняя остальное содержимое. «Заменить полностью» заменяет файл hosts скачанным списком целиком. «Вручную» открывает скачанные записи в Блокноте и файл hosts в Проводнике и ничего не записывает.
- Перед любой записью текущий файл hosts сохраняется в %APPDATA%\ZapretDeck\backups\hosts\hosts-ГГГГММДД-ЧЧММСС-<причина>.bak (причины: add, replace, restore); хранятся последние 10 копий. Если копию сохранить не удалось, файл hosts не изменяется. Сама запись атомарная и требует прав администратора.
- Кнопка «Откатить hosts…» в диалоге (видна, когда есть резервные копии) открывает список копий с датой, причиной и размером. Перед восстановлением текущий hosts сохраняется как копия restore, затем файл заменяется содержимым выбранной копии байт в байт; откат тоже можно отменить.
- Фоновая проверка актуальности списка hosts только читает файл и ничего не меняет; сам файл hosts изменяется только по нажатию кнопки в диалоге.
- Если в hosts есть записи youtube.com / youtu.be, приложение предупреждает о них: такие записи могут мешать обходу.

## Связанные настройки
- Режим IPSet в разделе «Главное» → «Настройки фильтров» определяет, используется ли ipset-all.txt.
- Если нужный домен уже есть в list-exclude-user.txt или его IP в ipset-exclude-user.txt, обход не будет его обрабатывать — проверьте исключения.
"#,
        body_en: r#"# Purpose
User lists let you extend the official zapret lists with your own domains and IP addresses. They live in the lists folder inside the zapret folder.

## Three files
- list-general-user.txt — domains that should additionally be processed by the bypass.
- list-exclude-user.txt — domains that should not be processed by the bypass (for example, banks, government services, games).
- ipset-exclude-user.txt — IP addresses and subnets excluded from the bypass.

Official lists (list-general.txt, list-google.txt, list-exclude.txt, ipset-exclude.txt, ipset-all.txt) are updated together with zapret or through the list update buttons. The editor in the “Lists” section does not change them.

## Entry format
- One entry per line. Lines starting with # are comments.
- Domains: for example, example.com. Subdomains are included automatically. A leading ^ (for example, ^example.com) disables subdomain matching. Do not use http://, paths, @, ports or spaces.
- IP addresses: IPv4 or IPv6, optionally with a prefix: 203.0.113.10 or 203.0.113.0/24.
- An empty file cannot be saved: keep at least one entry or the comment # Never leave this file empty.
- Values domain.example.abc and 203.0.113.113/32 are example placeholders from the official archive. They change nothing; replace them with real entries or keep them while the list is unused.
- Duplicate entries in one list are unnecessary; the editor warns about duplicates.

## Editing and saving
- Lists are edited directly in the card fields, like in Notepad: typing, pasting, deleting and comments work as in a plain text editor.
- The “Expand” / “Collapse” button below the field expands it to the full text or returns it to compact height. In collapsed mode the field scrolls with the right-hand band like the logs: the wheel scrolls the field over the right band and the page over the rest of the field.
- “Save” saves one list; Ctrl+S or “Save all” saves all changed lists. “Discard changes” reloads the file version from disk after confirmation.
- Saving is atomic: UTF-8 without BOM, CRLF line endings, trailing newline. Before saving, the previous file version is copied to %APPDATA%\ZapretDeck\list-backups.
- After saving, changes take effect only after the bypass is restarted. When the bypass is running, the list card offers to restart it.
- If a file changes outside the app (for example, in Notepad), an unchanged editor reloads automatically. If you have unsaved edits, you can choose “Load from disk” or “Keep my changes”.
- Unsaved edits are protected: leaving the section or closing the app asks for confirmation, and automatic updates are not applied while edits are unsaved or unresolved.

## hosts file
- Overview → “Update hosts file” downloads the official list of entries and opens the “Hosts file update” dialog. It shows how many entries will be added and which lines are new; existing entries are not duplicated.
- “Append entries” adds only the missing entries without changing the rest of the file. “Replace completely” replaces the hosts file with the downloaded list. “Manually” opens the downloaded entries in Notepad and the hosts file in Explorer and writes nothing.
- Before any write the current hosts file is saved to %APPDATA%\ZapretDeck\backups\hosts\hosts-YYYYMMDD-HHMMSS-<reason>.bak (reasons: add, replace, restore); the latest 10 copies are kept. If the backup cannot be written, hosts is not changed. The write itself is atomic and requires administrator rights.
- The “Roll back hosts…” button in the dialog (shown when backups exist) opens the list of copies with date, reason and size. Before restoring, the current hosts file is saved as a restore copy, then replaced with the selected copy byte for byte; the rollback itself can be undone too.
- The background freshness check only reads the hosts file and changes nothing; hosts is modified only when a button is pressed in the dialog.
- If hosts contains youtube.com / youtu.be entries, the app warns about them: such entries may interfere with the bypass.

## Related settings
- IPSet mode in Overview → Filter settings decides whether ipset-all.txt is used.
- If a domain is in list-exclude-user.txt or its IP is in ipset-exclude-user.txt, the bypass will not process it — check your exclusions.
"#,
    },
    Topic {
        id: "telegram_proxy",
        category_ru: "Модули",
        category_en: "Modules",
        title_ru: "Telegram-прокси",
        title_en: "Telegram proxy",
        body_ru: r#"# Что это и зачем
Telegram-прокси в ZapretDeck — локальный MTProto-прокси для Telegram Desktop. Он принимает подключения от Telegram на вашем компьютере и передаёт трафик к серверам Telegram через WebSocket (часто через Cloudflare). Это помогает, когда прямое подключение к Telegram замедлено или нестабильно. Компонент отдельный: он не входит в zapret и не является VPN для всего интернета.

## Как это работает
- Telegram Desktop подключается к локальному адресу (обычно 127.0.0.1 и выбранный порт) с секретом из ссылки tg://proxy?....
- Прокси упаковывает MTProto-трафик в защищённое WebSocket-соединение и отправляет его через домены Cloudflare/CF Proxy. Если WebSocket недоступен, используется резервный CF Proxy fallback. Для медиа можно включить HTTP/2.
- Список DC → IP задаёт, каким IP-адресам Telegram соответствуют дата-центры (DC) при подключении.
- Telegram-прокси не заменяет VPN и не делает трафик анонимным: Telegram и провайдер по-прежнему видят ваше подключение. Не передавайте ссылку и секрет посторонним.

## Движок и официальный клиент
- Встроенный движок (Rust) работает сразу, не требует установки отдельного клиента, поддерживает основные настройки и журнал; переключателя движка нет — раздел «Подключение» всегда относится к встроенному прокси.
- Официальный клиент tg-ws-proxy от Flowseal (GitHub, лицензия MIT) — отдельное приложение: скачивается по кнопке в %APPDATA%\ZapretDeck\tgws. ZapretDeck только скачивает его, открывает и удаляет; запуск, настройки и обновления — в самом клиенте. При запуске он создаёт собственный значок в трее.
- Кнопки «Скачать и установить», «Открыть официальный модуль» и «Удалить официальный клиент» находятся в отдельном разделе «Официальный модуль» — он доступен всегда.

## Как подключить Telegram
- Проверьте хост, порт, секрет и DC → IP. Обычно достаточно оставить значения по умолчанию. Для официального клиента скачайте его в разделе «Официальный модуль», нажмите «Открыть официальный модуль» и настройте прокси в самом клиенте.
- Нажмите «Запустить». Статус должен стать «работает».
- Нажмите «Скопировать ссылку» и вставьте её в Telegram Desktop, либо нажмите «Открыть в Telegram». Ссылка имеет вид tg://proxy?server=...&port=...&secret=....
- В Telegram Desktop также можно открыть Настройки → Продвинутые настройки → Тип соединения → Прокси и добавить MTProto-прокси вручную с теми же хостом, портом и секретом.
- Для отключения нажмите «Остановить» и отключите прокси в Telegram Desktop.

## Настройки
- Хост, порт и секрет: секрет состоит из 32 шестнадцатеричных символов; кнопка «Сгенерировать» создаёт новый. После изменения секрета ссылку в Telegram нужно обновить.
- CF Proxy fallback: использовать Cloudflare-прокси, когда WebSocket недоступен. Обычно оставляйте включённым.
- HTTP/2 для медиа: ускоряет медиа-соединения через CF Proxy; требует включённого CF Proxy fallback.
- Свои домены CF Proxy и домены Cloudflare Worker: списки доменов для резервных подключений; обычно работают автоматические значения.
- Буфер (KB), размер пула, журнал (MB): технические параметры производительности; менять их стоит только при необходимости.
- Тестовые DC, без TLS (порт 80), подробный журнал: отладочные параметры, обычно не требуются.
- «Сохранить основные настройки» и «Применить дополнительные» сохраняют настройки; запущенный прокси перезапускается автоматически.

## Если не работает
- Проверьте, что прокси запущен, а Telegram подключён к созданному локальному прокси, а не к старой записи.
- Порт может быть занят другим прокси или программой. Нажмите «Остановить другой TgWsProxy…», смените порт или закройте программу, использующую его.
- Проверьте интернет и доступность Cloudflare, правильность DC → IP и секрета.
- Посмотрите журнал Telegram-прокси (раздел «Журнал Telegram-прокси»): в карточке журнала есть режимы «События» и «Весь вывод», запись на диск и очистка. Для официального клиента подробный журнал создаётся им самим в его папке.
- Если Telegram не подключается после смены движка или настроек, перезапустите прокси и заново скопируйте ссылку в Telegram.
- Если в журнале появляются сообщения «bad client handshake (wrong secret or protocol)», Telegram использует другой секрет или порт: приложение покажет предупреждение — заново откройте ссылку кнопкой «Открыть в Telegram» в разделе «Подключение» и подтвердите настройки в Telegram.
"#,
        body_en: r#"# What it is and why
The Telegram proxy in ZapretDeck is a local MTProto proxy for Telegram Desktop. It accepts Telegram connections on your computer and forwards traffic to Telegram servers over WebSocket (often through Cloudflare). This helps when a direct connection to Telegram is slow or unstable. It is a separate component: it is not part of zapret and is not a VPN for the whole internet.

## How it works
- Telegram Desktop connects to a local address (usually 127.0.0.1 and the selected port) with the secret from a tg://proxy?... link.
- The proxy wraps MTProto traffic in a secure WebSocket connection and sends it through Cloudflare/CF Proxy domains. If WebSocket is unavailable, the CF Proxy fallback is used. HTTP/2 can be enabled for media.
- The DC → IP list maps Telegram data centers (DCs) to their IP addresses for connections.
- The Telegram proxy does not replace a VPN and does not make traffic anonymous: Telegram and your provider still see your connection. Do not share the link and secret with strangers.

## Engine and official client
- The built-in Rust engine works immediately, needs no separate client and supports the main settings and logging; there is no engine switch — the “Connection” section always controls the built-in proxy.
- The Official client tg-ws-proxy by Flowseal (GitHub, MIT license) is a separate application downloaded by button into %APPDATA%\ZapretDeck\tgws. ZapretDeck only downloads, opens and removes it; launching, settings and updates are handled by the client itself. When started, it creates its own tray icon.
- The “Download and install”, “Open official module” and “Remove official client” buttons live in a separate “Official module” section, which is always available.

## Connecting Telegram
- Check the host, port, secret and DC → IP. Defaults usually work. For the official client, download it in the “Official module” section, press “Open official module” and configure the proxy in the client itself.
- Press “Start”. The status should become “running”.
- Press “Copy link” and paste it into Telegram Desktop, or press “Open in Telegram”. The link looks like tg://proxy?server=...&port=...&secret=....
- In Telegram Desktop you can also open Settings → Advanced settings → Connection type → Proxy and add an MTProto proxy manually with the same host, port and secret.
- To disconnect, press “Stop” and disable the proxy in Telegram Desktop.

## Settings
- Host, port and secret: the secret is 32 hexadecimal characters; the “Generate” button creates a new one. After changing the secret, update the link in Telegram.
- CF Proxy fallback: use the Cloudflare proxy when WebSocket is unavailable. Usually keep it enabled.
- HTTP/2 for media: speeds up media connections through CF Proxy; requires CF Proxy fallback.
- Custom CF Proxy domains and Cloudflare Worker domains: domain lists for fallback connections; automatic values usually work.
- Buffer (KB), pool size, log (MB): technical performance settings; change them only if needed.
- Test DCs, no TLS (port 80), verbose log: debugging options, normally not needed.
- “Save basic settings” and “Apply advanced” save settings; a running proxy restarts automatically.

## If it does not work
- Make sure the proxy is running and Telegram uses the created local proxy, not an old entry.
- The port may be busy with another proxy or app. Press “Stop the other TgWsProxy…”, change the port or close the app using it.
- Check the internet, Cloudflare availability, DC → IP values and the secret.
- Check the Telegram proxy log (the “Telegram proxy log” section): the log card has “Events” and “All output” modes, disk logging and clearing. For the official client, its detailed log is written by the client itself in its own folder.
- If Telegram does not connect after changing the engine or settings, restart the proxy and copy the link into Telegram again.
- If the log shows “bad client handshake (wrong secret or protocol)”, Telegram is using a different secret or port: the app shows a warning — reopen the link with “Open in Telegram” in “Connection” and confirm the settings in Telegram.
"#,
    },
    Topic {
        id: "dpi_detector",
        category_ru: "Модули",
        category_en: "Modules",
        title_ru: "DPI-детектор",
        title_en: "DPI detector",
        body_ru: r#"# Что проверяет DPI-детектор
DPI-детектор помогает понять, как провайдер обрабатывает ваш трафик и какие ограничения действуют. Он выполняет набор сетевых проверок и сохраняет отчёт с вердиктом.

## Основные проверки
- 0. Сеть и система: внешние IPv4/IPv6, провайдер, сеть и страна (Team Cymru), системный DNS и его DoH, резолвер роутера, запущенные обходы DPI/VPN.
- 1. Доступность DNS: UDP/53, DoH, DoT по провайдерам, реальный резолвер (egress), подмена резолвера и ответов, FakeIP.
- 2. Домены: доступность по HTTP, TLS 1.2 и TLS 1.3, DNS-статус (DNS FAIL, заглушка провайдера, локальный IP, Fake-IP).
- 3. TCP 16–20 KB: 10 keep-alive-запросов с заголовком X-Pad (до ~40 КБ); обрыв после 14–36 КБ считается DETECTED.
- 4. Подбор белых SNI: для AS с обнаруженными обрывами перебираются SNI из встроенного списка (батчами по 5, до 3 рабочих SNI на AS); учитываются бан и рейт-лимит.
- 5. Telegram: TCP-пинг пяти дата-центров, скачивание ~31 МБ и загрузка ~10 МБ.

## Движок и официальный модуль
- Все проверки выполняет встроенный движок на Rust. Они повторяют проверки официального модуля Runnin4ik/dpi-detector 4.2.4 (MIT, github.com/Runnin4ik/dpi-detector): те же шаги, пороги, статусы и легенда; файлы данных (config.yml, domains.txt, tcp16.json, whitelist_sni.txt) взяты из того же выпуска.
- Официальный модуль Runnin4ik/dpi-detector — отдельная консольная программа с интерактивным меню (нужна Windows 10 1809 или новее). ZapretDeck скачивает её с GitHub по кнопке (с проверкой SHA-256), открывает в отдельном окне и удаляет; запуск проверок и настройки — в самом модуле. Отчёт модуля приложение не разбирает.
- Официальный модуль не нужен для проверок. Раздел «Официальный модуль» внизу страницы доступен всегда: там можно скачать модуль, открыть его или удалить.

## Как запускать
- Откройте раздел «DPI-детектор» и выберите проверки (тесты 0–5).
- При необходимости укажите свои домены, прокси, таймауты подключения и чтения, параллельность, IPv6, подробный журнал.
- Нажмите «Запустить проверку». Во время проверки идёт сетевой трафик: не запускайте её во время игр и созвонов и учитывайте ограничения вашего интернета.
- Остановить проверку можно кнопкой «Остановить проверку».

## Как читать результаты
- Итоговый вердикт показывает, обнаружены ли признаки DPI-ограничений и насколько серьёзна ситуация.
- В таблице DNS видно доступность DoH, DoT и UDP у каждого провайдера, реальный резолвер (egress) и долю подменённых ответов; подмена резолвера и FakeIP выделены отдельно.
- В проверке доменов под таблицей показываются заметки DNS-резолвера: Fake-IP, заглушки провайдера, локальные IP и DNS FAIL.
- Недоступные домены, SNI или обрывы TCP 16–20 KB указывают на ограничения, для которых нужен работающий обход zapret или другая стратегия.
- Проблемы Telegram (дата-центры, скачивание или загрузка) указывают на фильтрацию медиа-трафика; поможет Telegram-прокси или смена сети.
- Кнопка «Легенда обозначений» раскрывает расшифровку статусов по группам: TLS / DPI, TCP / Соединение, DNS, HTTP / Блокировки, TCP 16–20 KB, Прочее, Telegram и белые SNI — в том же составе, что и в официальном модуле.
- Текстовые отчёты и история проверок сохраняются в данных приложения; их можно очистить.

## Рекомендации и мастер исправлений
- Над результатами показывается компактная карточка «Мастер исправлений»: число шагов, описание, кнопка «Провести по шагам…», ссылки «Повторить проверку» и «Журнал действий». Отдельного списка «Что делать» нет: все рекомендации, предупреждения, причины и кнопки исправления показываются по шагам внутри мастера.
- Рекомендации: включить DoH при подмене резолвера/ответов или недоступности UDP DNS; запустить обход или подобрать стратегию при недоступных доменах, обрывах TCP 16–20 KB или найденных рабочих SNI; открыть Telegram‑прокси при проблемах Telegram; обновить hosts при устаревшем списке или конфликтующих записях youtube.com; посмотреть список процессов при запущенных WARP/VPN/прокси (ZapretDeck не закрывает чужие процессы — только показывает их); перезапустить приложение с правами администратора, если их не хватает.
- Fake-IP (диапазон 198.18.0.0/15) показывается как предупреждение: в этом режиме проверка DNS видит не настоящие адреса, поэтому DoH не предлагается — для точной диагностики отключите прокси/Fake-IP на время проверки.
- Системные изменения (DNS, hosts) выполняются только после подтверждения с точным списком «было → станет» и предупреждением о рисках. Для WARP/VPN и ручного DNS автоматического исправления нет.
- Кнопка «Провести по шагам…» открывает «Мастер исправлений»: слева список шагов (выполнено, текущий, пропущен), справа причина, что изменится, пометка об обратимости и кнопки «Применить» / «Пропустить шаг» / «Назад» / «Далее». Любой шаг можно пропустить; внизу показываются применённые шаги с кнопкой «Отменить».
- После исправлений нажмите «Повторить проверку»: карточка мастера и журнал сравнят результат «до/после». Запись «Журнал действий» с кнопкой «Вернуть» доступна из карточки мастера, из мастера и из нижней панели.

## DoH: выбор резолвера и защита от опасных действий
- Для подмены DNS приложение предлагает включить зашифрованный DNS (DoH). Резолвер выбирается в списке: «Авто (доступный)» (проверяет резолверы и выбирает первый доступный), Cloudflare, Google, Quad9, AdGuard DNS или «Свой сервер…» (IPv4/IPv6 и HTTPS‑адрес DoH, кнопка «Проверить»). Рядом показывается доступность UDP/53 и DoH у выбранного резолвера.
- Автоматическая смена DNS доступна только в Windows 11 и Windows Server 2022 (встроенный DoH в Windows 10 отсутствует). На других версиях предлагается открыть параметры DNS в Windows и настроить вручную или включить защищённый DNS в браузере.
- Смена DNS не предлагается автоматически, если компьютер в домене, активен VPN/туннель или DNS уже задан вручную (Pi‑hole, AdGuard Home, корпоративные серверы): приложение объясняет причину и не трогает настройки.
- Перед изменением в журнал действий сохраняется резервная копия (адаптер, прежние серверы, DHCP или статика, IPv4/IPv6), затем настройки применяются через WinAPI SetInterfaceDnsSettings (без netsh и PowerShell). После применения проверяется связь и доступность DoH‑сервера; если интернет не заработал, прежние настройки возвращаются автоматически.
- Пока изменение DNS активно, новое изменение не применяется. Кнопки «Вернуть DNS» есть в карточке, в жёлтой плашке «Есть изменения DNS» и в «Журнале действий». Аварийная кнопка «Сбросить DNS к DHCP…» в журнале возвращает автоматические DNS активному адаптеру, даже если бэкап потерян; там же приведена инструкция для ручного возврата в параметрах Windows.
- Сброс настроек и удаление данных приложения недоступны, пока есть активное изменение DNS: сначала верните DNS. Если приложение удалено без отката, верните DNS вручную в параметрах Windows (Сеть и Интернет → адаптер → Назначение DNS‑сервера → Изменить → Автоматически (DHCP)).
- Журнал действий (%APPDATA%\ZapretDeck\actions.log) хранится только локально и никуда не отправляется.

## Ограничения
- Детектор оценивает доступность и косвенные признаки, а не даёт гарантированный диагноз. Результат зависит от провайдера, времени суток, выбранных доменов и сети.
- Проверки, пороги и статусы соответствуют официальному модулю 4.2.4, но реализации разные (Rust и Schannel вместо Python), поэтому отдельные тексты ошибок TLS могут отличаться.
- Для проверки 0 и DNS-теста приложение обращается к api.ipify.org, Team Cymru (через DoH) и whoami.akamai.net; DNS-запросы идут напрямую или через указанный SOCKS5-прокси.
- Если проверка не находит проблем, а сайты не открываются, проверьте VPN, прокси, антивирус, брандмауэр, hosts и настройки DNS.
"#,
        body_en: r#"# What the DPI detector checks
The DPI detector helps you understand how your provider handles your traffic and what restrictions apply. It runs a set of network checks and saves a report with a verdict.

## Main checks
- 0. Network and system: external IPv4/IPv6, provider, network and country (Team Cymru), system DNS and its DoH, router resolver, running DPI bypass/VPN tools.
- 1. DNS availability: UDP/53, DoH, DoT per provider, real resolver (egress), resolver and answer substitution, FakeIP.
- 2. Domains: availability over HTTP, TLS 1.2 and TLS 1.3, DNS status (DNS FAIL, ISP stub, local IP, Fake-IP).
- 3. TCP 16–20 KB: 10 keep-alive requests with an X-Pad header (up to ~40 KB); a drop after 14–36 KB is DETECTED.
- 4. Whitelist SNI: for AS with detected drops, SNI values from the built-in list are probed (batches of 5, up to 3 working SNI per AS); bans and rate limits are tracked.
- 5. Telegram: TCP ping of five data centers, download of ~31 MB and upload of ~10 MB.

## Engine and official module
- All checks run in the built-in Rust engine. They match the checks of the official Runnin4ik/dpi-detector 4.2.4 module (MIT, github.com/Runnin4ik/dpi-detector): same steps, thresholds, statuses and legend; data files (config.yml, domains.txt, tcp16.json, whitelist_sni.txt) come from the same release.
- The official Runnin4ik/dpi-detector module is a separate console program with an interactive menu (Windows 10 1809 or newer is required). ZapretDeck downloads it from GitHub by button (with SHA-256 verification), opens it in a separate window and removes it; running checks and settings stay in the module. ZapretDeck does not parse its report.
- The official module is not needed for checks. The “Official module” section at the bottom of the page is always available to download, open or remove it.

## Running checks
- Open “DPI detector” and choose checks (tests 0–5).
- Optionally set custom domains, proxy, connect/read timeouts, concurrency, IPv6, verbose logging.
- Press “Run check”. Checks generate network traffic: do not run them during games or calls and keep your internet limits in mind.
- Stop a check with the “Stop check” button.

## Reading results
- The final verdict shows whether DPI restriction signs were found and how serious they are.
- The DNS table shows DoH, DoT and UDP availability per provider, the real resolver (egress) and the substituted answer ratio; resolver substitution and FakeIP are highlighted separately.
- Below the domain table, DNS resolver notes are shown: Fake-IP, ISP stubs, local IPs and DNS FAIL.
- Unavailable domains, SNI or TCP 16–20 KB drops point to restrictions that need a working zapret bypass or another strategy.
- Telegram problems (data centers, download or upload) point to media traffic filtering; the Telegram proxy or another network can help.
- The “Legend of values” button expands status descriptions grouped as TLS / DPI, TCP / Connection, DNS, HTTP / Blocking, TCP 16–20 KB, Misc, Telegram and whitelist SNI — the same set as in the official module.
- Text reports and check history are stored in app data; you can clear them.

## Recommendations and fix wizard
- Above the results a compact “Fix wizard” card shows the number of steps, a short description, the “Walk through the steps…” button and the “Repeat check” / “Action log” links. There is no separate “What to do” list: all recommendations, warnings, reasons and fix buttons are shown step by step inside the wizard.
- Recommendations: enable DoH for resolver/answer substitution or unavailable UDP DNS; start the bypass or pick a strategy for unavailable domains, TCP 16–20 KB drops or found working SNI values; open the Telegram proxy for Telegram problems; update hosts when the list is outdated or contains conflicting youtube.com entries; open the process list when WARP/VPN/proxy tools are running (ZapretDeck does not close other processes, it only lists them); restart the app as administrator when rights are missing.
- Fake-IP (198.18.0.0/15) is shown as a warning: in this mode DNS checks do not see real addresses, so DoH is not offered — disable the proxy/Fake-IP during the check for accurate diagnostics.
- System changes (DNS, hosts) happen only after confirmation with the exact “before → after” values and a risk warning. WARP/VPN and manually configured DNS are never changed automatically.
- “Walk through the steps…” opens the “Fix wizard”: steps on the left (done, current, skipped), and on the right the reason, what changes, a reversibility note and “Apply” / “Skip this step” / “Back” / “Next” buttons. Any step can be skipped; applied steps are shown at the bottom with “Undo”.
- After fixing, press “Repeat check”: the wizard card and the action log compare before and after. The “Action log” entry with a “Restore” button is available from the wizard card, the wizard and the bottom bar.

## DoH: resolver choice and safety
- For DNS substitution the app offers to enable encrypted DNS (DoH). The resolver is selected from a list: “Auto (available)” (tests resolvers and picks the first working one), Cloudflare, Google, Quad9, AdGuard DNS or “Custom server…” (IPv4/IPv6 and an HTTPS DoH URL, “Test” button). UDP/53 and DoH availability are shown next to it.
- Automatic DNS changes are available only on Windows 11 and Windows Server 2022 (built-in DoH does not exist in Windows 10). On other versions the app offers to open Windows DNS settings for manual setup or suggests secure DNS in the browser.
- Automatic DNS changes are not offered when the computer is domain-joined, a VPN/tunnel is active, or DNS is already configured manually (Pi‑hole, AdGuard Home, corporate servers): the app explains why and leaves settings untouched.
- Before a change, a backup (adapter, previous servers, DHCP or static, IPv4/IPv6) is saved to the action log; settings are applied via the WinAPI SetInterfaceDnsSettings (no netsh or PowerShell). After applying, connectivity and DoH endpoint availability are verified; if the internet does not work, previous settings are restored automatically.
- While a DNS change is active no new one is applied. “Restore DNS” buttons are available in the card, the yellow “Active DNS changes” banner and the “Action log”. The emergency “Reset DNS to DHCP…” button in the log restores automatic DNS for the active adapter even if the backup is lost; manual Windows instructions are shown there too.
- Reset settings and delete app data are blocked while a DNS change is active: restore DNS first. If the app was removed without restoring, undo it manually in Windows Settings (Network & Internet → adapter → DNS server assignment → Edit → Automatic (DHCP)).
- The action log (%APPDATA%\ZapretDeck\actions.log) is stored locally and never uploaded.

## Limitations
- The detector evaluates availability and indirect signs rather than giving a guaranteed diagnosis. Results depend on your provider, time of day, selected domains and network.
- Checks, thresholds and statuses match the official 4.2.4 module, but the implementations differ (Rust and Schannel instead of Python), so some TLS error texts may differ.
- For check 0 and the DNS test the app contacts api.ipify.org, Team Cymru (over DoH) and whoami.akamai.net; DNS queries go directly or through the specified SOCKS5 proxy.
- If checks find no problems but websites do not open, check VPN, proxy, antivirus, firewall, hosts and DNS settings.
"#,
    },
    Topic {
        id: "updates_backups",
        category_ru: "Обслуживание",
        category_en: "Maintenance",
        title_ru: "Обновления и бэкапы",
        title_en: "Updates and backups",
        body_ru: r#"# Обновления zapret
- Установленная версия zapret показана в верхней панели. Кнопка-статус обновлений справа вверху и раздел «Настройки zapret → Обновления и бэкапы» позволяют проверить новую версию. Нажатие на значок версии открывает папку zapret.
- Режимы обновлений: «Выключено» — автоматические проверки не выполняются (ручная проверка доступна по кнопке); «Только уведомлять» — приложение сообщает о новой версии; «Автообновление» — обновление скачивается и устанавливается автоматически, когда приложение не используется.
- Автообновление не применяется, пока запущены тесты или другие операции, открыты диалоги и есть несохранённые правки списков. Когда всё готово, приложение закрывается, helper заменяет файлы и запускает новую версию.
- Перед установкой обновления ход подготовки виден в «Журнале zapret», а история обновлений — в разделе «Обновления и бэкапы».

## Резервные копии и откат
- Если бэкап включён, перед обновлением, переустановкой или восстановлением из бэкапа рядом с папкой zapret создаётся папка вида «<имя zapret> backup <дата>».
- В разделе «Обновления и бэкапы» задаётся, сколько последних резервных копий хранить. Старые копии сверх лимита удаляются.
- Восстановить предыдущую версию можно через «Восстановить» или «История обновлений» в разделе «Обновления и бэкапы». Если бэкап отключён, вернуть прежние файлы после замены будет нельзя.

## Переустановка zapret
- «Переустановить zapret» скачивает официальный архив установленной версии и полностью заменяет файлы zapret.
- Флажок «Сохранить пользовательские списки» (по умолчанию включён) сохраняет list-general-user.txt, list-exclude-user.txt и ipset-exclude-user.txt. Остальные изменённые и дополнительные файлы, пользовательские стратегии, результаты тестов и официальные списки заменяются архивом.
- Настройки ZapretDeck при переустановке сохраняются.
- Если вы сняли флажок, пользовательские списки тоже будут заменены файлами из архива (или удалены, если в архиве их нет).

## Целостность файлов и скрытие WinDivert
- Проверка целостности сравнивает официальные файлы zapret с эталоном и сообщает об отсутствующих или изменённых файлах. Свои файлы и папки можно добавить в исключения.
- Автоматическая проверка может запускаться после изменений (обновление, переустановка, откат, восстановление из бэкапа, переключение скрытия WinDivert, обновление списков, изменение набора стратегий) и по расписанию. Успешные проверки проходят тихо; уведомление появляется только при проблемах.
- «Скрывать WinDivert от античитов» заменяет WinDivert.dll и WinDivert64.sys на скрытые файлы windivert-hide. Скрываются только имена службы и файла драйвера; устройство \\.\WinDivert и подпись драйвера не скрываются, защита от античитов не гарантируется. Файлы не встроены в приложение: они скачиваются с GitHub (bol-van/zapret-win-bundle, папка windivert-hide) при включении, проверяются по SHA-256 и показываются в окне подтверждения. После обновления, переустановки или отката zapret скрытие не применяется автоматически: тумблер выключается и появляется уведомление; повторное включение берёт файлы из кэша.

## Если обновление не удалось
- Проверьте интернет, доступность GitHub и VPN/прокси.
- Файлы zapret не изменяются, если helper не смог запуститься; обход при этом восстанавливается.
- Если замена файлов прервалась, helper пытается вернуть предыдущую версию. После ошибки проверьте уведомления, журнал zapret и целостность файлов.
- Не выключайте компьютер во время замены файлов.
"#,
        body_en: r#"# zapret updates
- The installed zapret version is shown in the top bar. The update status pill at the top right and “zapret settings → Updates and backups” let you check for a newer version. Clicking the version badge opens the zapret folder.
- Update modes: “Disabled” — automatic checks are off (a manual check is still available via the button); “Notify only” — the app reports a new version; “Auto-update” — the update is downloaded and installed automatically when the app is not in use.
- Auto-update is not applied while tests or other operations are running, dialogs are open or lists have unsaved edits. When ready, the app closes, a helper replaces files and launches the new version.
- Before installing an update, preparation progress is visible in the zapret log, and update history is in “Updates and backups”.

## Backups and rollback
- With backup enabled, an update, reinstall or backup restore creates a folder like “<zapret name> backup <date>” next to the zapret folder.
- “Updates and backups” defines how many recent backups to keep. Older copies beyond the limit are removed.
- Restore a previous version via “Restore” or “Update history” in “Updates and backups”. If backups are disabled, previous files cannot be restored after replacement.

## Reinstalling zapret
- “Reinstall zapret” downloads the official archive of the installed version and completely replaces the zapret files.
- The “Keep user lists” checkbox (enabled by default) keeps list-general-user.txt, list-exclude-user.txt and ipset-exclude-user.txt. Other modified and extra files, custom strategies, test results and official lists are replaced by the archive.
- ZapretDeck settings are kept during a reinstall.
- If you clear the checkbox, user lists are replaced by archive files too (or removed if the archive has none).

## File integrity and WinDivert hiding
- File integrity checks compare official zapret files against the reference and report missing or modified files. Your own files and folders can be excluded.
- Automatic checks can run after changes (update, reinstall, rollback, backup restore, WinDivert hiding toggle, list update, strategy set change) and on a schedule. Successful checks are silent; notifications appear only on problems.
- “Hide WinDivert from anti-cheats” replaces WinDivert.dll and WinDivert64.sys with hidden windivert-hide files. Only driver service and file names are hidden; the \\.\WinDivert device and driver signature are not, so anti-cheat protection is not guaranteed. The files are not embedded into the app: they are downloaded from GitHub (bol-van/zapret-win-bundle, windivert-hide folder) when enabling, verified by SHA-256 and shown in a confirmation dialog. After an update, reinstall or rollback of zapret hiding is not re-applied automatically: the toggle is turned off and a notification appears; re-enabling uses the cached files.

## If an update fails
- Check the internet, GitHub availability and VPN/proxy.
- zapret files are not changed if the helper could not start; the bypass is restored.
- If file replacement was interrupted, the helper tries to restore the previous version. After an error check notifications, the zapret log and file integrity.
- Do not power off the computer while files are being replaced.
"#,
    },
    Topic {
        id: "zapret_settings",
        category_ru: "Настройки",
        category_en: "Settings",
        title_ru: "Настройки zapret",
        title_en: "zapret settings",
        body_ru: r#"# Раздел «Настройки zapret»
Раздел находится в группе ZAPRET левого меню. В нём собраны параметры, относящиеся к zapret: журнал zapret, обновления и бэкапы, целостность файлов, скрытие WinDivert и расположение zapret.

## Журнал zapret
- Журнал zapret хранит только события zapret: запуск и остановку стратегий, работу службы Windows, сырой вывод service.bat и winws, тесты стратегий, обновление, переустановку, откат и восстановление zapret, проверку целостности файлов, скрытие WinDivert и обновление списков IPSet/hosts.
- События показываются в структурированном виде; сырой вывод доступен в режиме «Весь вывод». Переключатель «Сохранять журнал zapret на диск» пишет файлы logs\zapret.log с ротацией: до 3 файлов по 2 MB.
- «Очистить» удаляет записи журнала и файлы logs\zapret.log на диске. Кнопка «Развернуть»/«Свернуть» меняет высоту журнала, а метки на полосе прокрутки показывают дни.
- Журнал приложения, журнал Telegram-прокси и журнал DPI-детектора ведутся отдельно и в журнал zapret не попадают.

## Обновления и бэкапы
- Режимы обновлений: «Выключено» — автоматические проверки не выполняются (ручная проверка доступна по кнопке); «Только уведомлять» — приложение сообщает о новой версии; «Автообновление» — обновление скачивается и устанавливается автоматически, когда приложение не используется.
- При включённом режиме можно выбрать периодичность проверки и проверку при запуске. Автообновление не применяется, пока запущены тесты или другие операции, открыты диалоги или есть несохранённые правки списков.
- При включённых бэкапах перед обновлением, переустановкой или восстановлением рядом с папкой zapret создаётся папка вида «<имя zapret> backup <дата>». Настройка «Хранить бэкапов» задаёт, сколько последних копий оставить.
- Кнопки «Проверить обновления», «Восстановить» и «История обновлений» запускают проверку, откат и просмотр истории. Если бэкапы выключены, вернуть прежние файлы после замены будет нельзя.

## Целостность файлов
- Проверка сравнивает официальные файлы zapret с эталоном и сообщает об отсутствующих или изменённых файлах; свои файлы и папки можно исключить в окне проверки.
- Автопроверка запускается после изменений файлов и по расписанию: раз в сутки, раз в неделю или при запуске и раз в неделю. Успешные проверки проходят тихо; уведомление появляется только при проблемах.
- «Сбросить исключения» возвращает список исключённых путей к стандартному.

## Скрытие WinDivert
- «Скрывать WinDivert от античитов» заменяет WinDivert.dll и WinDivert64.sys на скрытые файлы windivert-hide. Скрываются только имена службы и файла драйвера; устройство \\.\WinDivert и подпись драйвера не скрываются, защита от античитов не гарантируется.
- Файлы windivert-hide (WinDivert.dll, Monkey64.sys) скачиваются с GitHub (bol-van/zapret-win-bundle, ветка master, папка windivert-hide) при включении и проверяются по SHA-256; в приложении они не встроены. Если файлы в репозитории отличаются от проверенных, показываются оба хэша и запрашивается подтверждение. Скачанные файлы кэшируются в %APPDATA%\ZapretDeck\windivert-hide\files.
- После обновления, переустановки или отката zapret скрытие сбрасывается: тумблер выключается и появляется уведомление. Включите его снова — файлы уже в кэше, повторное скачивание не требуется.

## Расположение zapret
- В разделе показан полный путь к папке zapret и кнопка «Открыть папку zapret».
- Та же папка открывается нажатием на бейдж «zapret v…» в верхней панели или по компактной строке с путём внизу левого меню.
"#,
        body_en: r#"# zapret settings section
The section lives in the ZAPRET group of the left menu. It contains zapret-related options: zapret log, updates and backups, file integrity, WinDivert hiding and zapret location.

## zapret log
- The zapret log stores zapret events only: strategy start/stop, the Windows service, raw service.bat and winws output, strategy tests, zapret update, reinstall, rollback and restore, file integrity checks, WinDivert hiding and IPSet/hosts list updates.
- Events are shown in a structured view; raw output is available in “All output”. The “Save zapret log to disk” toggle writes logs\zapret.log with rotation: up to 3 files of 2 MB each.
- “Clear” removes log entries and logs\zapret.log files on disk. “Expand”/“Collapse” changes the log height, and marks on the scrollbar show days.
- The application log, Telegram proxy log and DPI detector log are kept separately and never appear in the zapret log.

## Updates and backups
- Update modes: “Disabled” — automatic checks are off (a manual check is still available via the button); “Notify only” — the app reports a new version; “Auto-update” — the update is downloaded and installed automatically when the app is not in use.
- When a mode is enabled you can choose the check interval and check at startup. Auto-update is not applied while tests or other operations are running, dialogs are open or lists have unsaved edits.
- With backups enabled, an update, reinstall or restore creates a folder like “<zapret name> backup <date>” next to the zapret folder. “Keep backups” sets how many recent copies are kept.
- “Check for updates”, “Restore” and “Update history” start a check, restore a previous version and show history. If backups are disabled, previous files cannot be restored after replacement.

## File integrity
- The check compares official zapret files with the reference and reports missing or modified files; your own files and folders can be excluded in the check window.
- Automatic checks run after file changes and on a schedule: daily, weekly, or at startup and weekly. Successful checks are silent; notifications appear only on problems.
- “Clear exclusions” resets the excluded paths list.

## WinDivert hiding
- “Hide WinDivert from anti-cheats” replaces WinDivert.dll and WinDivert64.sys with hidden windivert-hide files. Only driver service and file names are hidden; the \\.\WinDivert device and driver signature are not, so anti-cheat protection is not guaranteed.
- The windivert-hide files (WinDivert.dll, Monkey64.sys) are downloaded from GitHub (bol-van/zapret-win-bundle, master branch, windivert-hide folder) when enabling and verified by SHA-256; they are not embedded into the app. If the repository files differ from the verified ones, both hashes are shown and confirmation is requested. The downloaded files are cached in %APPDATA%\ZapretDeck\windivert-hide\files.
- After an update, reinstall or rollback of zapret hiding is reset: the toggle is turned off and a notification appears. Enable it again — the files are already cached, no re-download is needed.

## zapret location
- The section shows the full zapret folder path and the “Open zapret folder” button.
- The same folder opens by clicking the “zapret v…” badge in the top bar or the compact path row at the bottom of the left menu.
"#,
    },
    Topic {
        id: "app_settings",
        category_ru: "Настройки",
        category_en: "Settings",
        title_ru: "Настройки приложения",
        title_en: "App settings",
        body_ru: r#"# Меню и разделы
- В левом меню расположены разделы: Главное, Сторож соединения, Стратегии, Подбор стратегии, Списки, Настройки zapret, Telegram-прокси и DPI-детектор. Внизу закреплены «Настройки приложения» и компактная строка с путём к папке zapret. Нажатие на строку или на значок папки открывает папку zapret; полный путь и кнопка также есть в разделе «Настройки zapret → Расположение zapret».
- Подразделы страниц переключаются чипами в верхней части страницы: у Telegram-прокси это «Подключение», «Настройки прокси», «Журнал Telegram-прокси» и «Официальный модуль», у DPI-детектора — «Проверка», «Настройки DPI-детектора», «Журнал DPI-детектора» и «Официальный модуль». Раздел «Официальный модуль» доступен всегда.
- Пункты меню отмечены иконками. Кнопка с тремя полосками слева вверху сворачивает меню в панель иконок и разворачивает обратно; у иконок есть подсказки.
- В «Настройках приложения» подразделы переключаются компактными чипами вверху страницы: Запуск и окно, Интерфейс, Журнал приложения, Обновление ZapretDeck, Настройка и обслуживание, Сброс и удаление данных.

## Верхняя панель
- Рядом с названием показана версия ZapretDeck. Бейдж «zapret v…» открывает папку zapret; при наведении показывается подсказка «Открыть папку zapret».
- Колокольчик открывает историю уведомлений. Значок «?» рядом открывает справку (также F1).
- Кнопка-статус обновлений показывает состояние проверки/загрузки и запускает проверку обновлений.
- RU/EN переключает язык; значок солнца/луны переключает светлую и тёмную тему в выбранном семействе (стандартные «Светлая»/«Тёмная» или тематические «Лунная принцесса»/«Тушь и красный»), а все четыре темы выбираются карточками в настройках и мастере. Кнопки справа сворачивают, разворачивают и закрывают окно.

## Запуск и окно
- «Сворачивать в трей при закрытии» скрывает окно в системный трей вместо завершения приложения.
- «Запускать вместе с Windows» добавляет автозапуск (в фоне, в трее). При включении он автоматически включает «Сворачивать в трей при закрытии» — так же, как включение автоподбора стратегий или автообновления.
- Автоподбор стратегий, автообновление и запуск с Windows работают в фоне, пока приложение открыто или находится в трее. При выключении сворачивания в трей автоподбор и автозапуск выключаются, а автообновление переходит в режим «Только уведомлять».
- Кнопка «Создать ярлык» в блоке «Ярлык на рабочем столе» создаёт ярлык для запуска приложения.
- «Запускать без запроса UAC» создаёт задачи Планировщика заданий Windows «ZapretDeck» и «ZapretDeck Autostart»: приложение и автозапуск стартуют с правами администратора без окна UAC. При выключении опции задачи удаляются, а автозапуск возвращается к обычному запуску с запросом UAC.

## Интерфейс
- Тема выбирается карточками с превью (2×2): стандартные нейтральные «Светлая» и «Тёмная» без фоновых картинок и тематические «Лунная принцесса» (тёмная, с фоновым артом) и «Тушь и красный» (светлая, с фоновым артом). У тематических тем свои кнопки: основная, опасная и обычная; в «Туши и красном» основная кнопка — чёрная тушь, опасная — красная, обычная — белая с чёрной рамкой.
- Масштаб интерфейса: 100%, 125%, 150%.
- «Прокрутка перетаскиванием мыши» (по умолчанию выключена) включает прокрутку страниц, журналов и полей перетаскиванием зажатой кнопкой мыши.
- «Уведомления в системном трее» показывают всплывающие сообщения Windows, когда окно свёрнуто или не в фокусе; история уведомлений и тосты внутри приложения работают всегда.

## Обновление ZapretDeck
- В разделе отображаются текущая версия, состояние проверки, режим обновлений («Выключено», «Только уведомлять», «Автообновление»), проверка при запуске и периодичность.
- Обновления скачиваются с GitHub (github.com/thanxme/zapretdeck), проверяются по SHA-256 и устанавливаются через помощник: приложение закрывается, заменяет ZapretDeck.exe и автоматически запускается снова. При ошибке запуска возвращается предыдущая версия и тоже запускается автоматически.
- Перед обновлением создаётся резервная копия в %APPDATA%\\ZapretDeck\\backups\\manager; можно хранить 3, 5 или 10 последних версий. Кнопки «Восстановить из бэкапа» и «История обновлений» позволяют вернуться к предыдущей версии и посмотреть журнал установок.

## Журнал приложения
- Журнал приложения хранит только события приложения: запуск и закрытие, работу с окном и треем, смену языка, темы и масштаба, настройки приложения, уведомления и действия редактора пользовательских списков.
- События показываются в структурированном виде, сырой вывод в этот журнал не попадает. Переключатель «Сохранять журнал приложения на диск» пишет logs\app.log с ротацией: до 3 файлов по 2 MB. «Очистить» удаляет записи и файлы logs\app.log.
- Журнал zapret, журнал Telegram-прокси и журнал DPI-детектора ведутся отдельно и в журнал приложения не попадают.
- Все журналы лежат в %APPDATA%\ZapretDeck\logs: zapret.log (журнал zapret), app.log (журнал приложения), tgproxy.log (журнал Telegram-прокси), dpi.log (журнал DPI-детектора). Каждый журнал включается на диск отдельным переключателем в своей карточке.

## Сброс и удаление данных
- «Сбросить настройки» удаляет данные приложения в %APPDATA%\ZapretDeck (настройки, уведомления, историю обновлений, журнал тестов, журналы zapret и приложения вместе с файлами логов, результаты проверки целостности, конфигурацию Telegram-прокси, отчёты и историю DPI-детектора, скачанные официальные компоненты, бэкапы списков), временные файлы и папки подготовки обновлений; отключает автозапуск и перезапускает приложение. Файлы zapret, бэкапы zapret, ZapretDeck и компонентов (папка backups) и ярлык не затрагиваются. Сброс и удаление данных недоступны, пока включено «Скрывать WinDivert от античитов», — сначала выключите скрытие.
- «Удалить данные приложения» удаляет данные приложения в %APPDATA%\ZapretDeck (кроме папки backups), закрывает приложение и больше не сохраняет настройки. Файлы zapret не затрагиваются. Флажок «Удалить также бэкапы и ярлык с рабочего стола» дополнительно удаляет все бэкапы (zapret, ZapretDeck и компонентов) и ярлык. Сброс и удаление данных недоступны, пока включено «Скрывать WinDivert от античитов».
"#,
        body_en: r#"# Menu and sections
- The left menu contains Overview, Connection watchdog, Strategies, Strategy finder, Lists, zapret settings, Telegram proxy and DPI detector. App settings and a compact zapret folder path row are pinned at the bottom of the menu. Clicking the row or the folder icon opens the zapret folder; the full path and button are also available in “zapret settings → zapret location”.
- Page subsections switch with chips at the top of the page: Telegram proxy has Connection, Proxy settings, Telegram proxy log and Official module; DPI detector has Checks, DPI detector settings, DPI detector log and Official module. The “Official module” section is always available.
- Menu entries have icons. The three-line button in the top-left corner collapses the menu into an icon rail and expands it back; icons have tooltips.
- App settings subsections switch with compact chips at the top of the page: Launch and window, Interface, Application log, ZapretDeck update, Setup and maintenance, Reset and data removal.

## Top bar
- The ZapretDeck version is shown next to the app name. The “zapret v…” badge opens the zapret folder; hovering shows the “Open zapret folder” tooltip.
- The bell opens notification history. The “?” icon next to it opens Help (also F1).
- The update status pill shows check/download state and starts an update check.
- RU/EN switches the language; the sun/moon icon swaps light and dark inside the selected family (standard “Light”/“Dark” or themed “Moon Princess”/“Ink & Red”), while all four themes are picked with the cards in the settings and the wizard. Buttons on the right minimize, maximize and close the window.

## Launch and window
- “Minimize to tray on close” hides the window to the system tray instead of exiting.
- “Start with Windows” adds autostart (in the background, in the tray). Enabling it also turns on “Minimize to tray on close” automatically, just like enabling strategy auto-selection or auto-update.
- Strategy auto-selection, auto-update and Start with Windows keep working in the background while the app is open or running in the tray. Turning minimize-to-tray off disables auto-selection and autostart and switches auto-update to “Notify only”.
- The “Create shortcut” button in the “Desktop shortcut” block creates a shortcut to launch the app.
- “Start without a UAC prompt” creates the Windows Task Scheduler tasks “ZapretDeck” and “ZapretDeck Autostart”: the app and autostart launch elevated without a UAC window. Turning the option off removes the tasks and restores the regular UAC-prompt autostart.

## Interface
- The theme is picked with preview cards (2×2): the standard neutral “Light” and “Dark” without background artwork and the themed “Moon Princess” (dark, with background art) and “Ink & Red” (light, with background art). The themed skins have their own buttons: primary, danger and normal; in “Ink & Red” the primary button is black ink, danger is red and normal is white with an ink border.
- Interface scale: 100%, 125%, 150%.
- “Scroll by dragging with the mouse” (off by default) enables drag scrolling for pages, logs and edit fields.
- “Tray notifications” show Windows balloon messages when the window is minimized or unfocused; notification history and in-app toasts always work.

## ZapretDeck update
- The section shows the current version, check status, update mode (“Off”, “Notify only”, “Auto-update”), check at startup and the check interval.
- Updates are downloaded from GitHub (github.com/thanxme/zapretdeck), verified by SHA-256 and installed through a helper: the app closes, replaces ZapretDeck.exe and starts again automatically. If the new version fails to start, the previous version is restored and started automatically too.
- Before an update a backup is created in %APPDATA%\\ZapretDeck\\backups\\manager; you can keep the last 3, 5 or 10 versions. “Restore from backup” and “Update history” let you roll back and inspect past installations.

## Application log
- The application log stores application events only: startup and exit, window and tray actions, language/theme/scale changes, app settings, notifications and user-list editor actions.
- Events are shown in a structured view; raw external output never goes into this log. The “Save application log to disk” toggle writes logs\app.log with rotation: up to 3 files of 2 MB each. “Clear” removes entries and logs\app.log files.
- The zapret log, Telegram proxy log and DPI detector log are kept separately and never appear in the application log.
- All logs live in %APPDATA%\ZapretDeck\logs: zapret.log (zapret log), app.log (application log), tgproxy.log (Telegram proxy log), dpi.log (DPI detector log). Each log has its own disk toggle in its card.

## Reset and data removal
- “Reset settings” removes app data in %APPDATA%\ZapretDeck (settings, notifications, update history, test journal, the zapret and application logs together with their log files, integrity results, Telegram proxy config, DPI detector reports and history, downloaded official components and list backups), temporary files and update staging folders; disables autostart and restarts the app. zapret files, zapret/ZapretDeck/component backups (the backups folder) and the shortcut are not touched. Reset and data removal are unavailable while “Hide WinDivert from anti-cheats” is on — turn hiding off first.
- “Delete application data” removes app data in %APPDATA%\ZapretDeck (except the backups folder), closes the app and stops saving settings. zapret files are not touched. The “Also delete backups and the desktop shortcut” checkbox additionally removes all backups (zapret, ZapretDeck and components) and the shortcut. Reset and data removal are unavailable while “Hide WinDivert from anti-cheats” is on — turn hiding off first.
"#,
    },
    Topic {
        id: "watchdog",
        category_ru: "Возможности",
        category_en: "Features",
        title_ru: "Сторож соединения",
        title_en: "Connection watchdog",
        body_ru: r#"# Сторож соединения
## Как проверяется соединение
- Раз в выбранный интервал (30, 60, 120 или 300 секунд; по умолчанию 60) сторож параллельно отправляет короткие HTTPS-запросы ко всем включённым целям и проверяет доступность шлюза по ARP, чтобы отличить проблему обхода от проблемы роутера или провайдера. Запросы идут через WinHTTP, тело ответа не скачивается, таймаут 4 секунды; успех — любой ответ HTTP ниже 400.
- Встроенные цели: интернет — Cloudflare (cp.cloudflare.com) и Google (www.gstatic.com); сервисы обхода — YouTube (www.youtube.com), Discord (discord.com) и Telegram (web.telegram.org).
- 3 неудачные проверки подряд переводят сторожа в режим починки. 2 успешные проверки подряд возвращают обычный режим и сбрасывают счётчики.
- «Задержка» в мониторинге — это среднее время HTTPS-запроса (DNS + TCP + TLS + HTTP) по ответившим целям, а не ICMP ping. Время шлюза измеряется отдельно (ARP).
- Пока обход остановлен вами, сторож не проверяет соединение и ничего не запускает. Проверки также откладываются во время тестов стратегий, обновлений, операций со списками, DPI-детектором, Telegram-прокси и при открытых диалогах.
## Правило успеха
Правило настраивается в карточке «Правило успеха» на странице сторожа. Режим выбирается списком «Режим проверки»: «Строгий (рекомендуется)», «Мягкий» или «Свой…». Шлюз (ARP) проверяется всегда и не зависит от правила; если шлюз недоступен, HTTPS-цели пропускаются.
- **Строгий (рекомендуется, по умолчанию):** интернет — ответила хотя бы одна из включённых базовых целей; YouTube и Discord (встроенные) обязательны — должны отвечать обе; остальные сервисы обхода (Telegram и свои) — дополнительные: если ответило меньше их большинства, проверка остаётся успешной, но помечается жёлтым «с замечанием».
- **Мягкий:** интернет — хотя бы одна базовая цель; сервисы обхода — строгое большинство всех включённых (как было раньше). Провал большинства — сбой проверки.
- **Свой…:** открывает конструктор. В нём задаются: условие по интернету («≥ 1 из включённых» или «все включённые»), обязательные сервисы обхода (флажки: все выбранные должны отвечать; можно выбрать Telegram или свои цели), порог для остальных дополнительных сервисов (большинство включённых, хотя бы один или не учитывать) и поведение при недоступном интернете («вне обхода — не перезапускать обход (пауза)» или «считать сбоем обхода»). Внизу конструктора показана итоговая формула правила, кнопка «Сбросить по умолчанию» возвращает значения строгого режима. Кнопка «Изменить…» рядом со списком режима открывает конструктор повторно.
- Обязательные сервисы нельзя выключить тумблером в списке целей (вместо него замок); чтобы выключить цель, снимите её роль в правиле или смените режим. Нельзя выключить и последнюю включённую базовую цель. При сохранении правила обязательные цели включаются автоматически.
- «Вне обхода»: если интернет недоступен (не отвечает шлюз или не выполнено условие по базовым целям), сторож не перезапускает обход и не подбирает стратегию — после 3 таких проверок ставится пауза 30 минут. «Считать сбоем обхода»: такие проверки идут в общий счётчик неудач и запускают обычную починку.
## Цели проверки
- Всего можно включить до 50 HTTPS-целей: 5 встроенных и до 45 своих. Число включённых целей показано в карточке «Правило успеха» и в списке целей; в списке есть поиск по названию и хосту.
- Встроенные цели можно выключать тумблером, кроме обязательных по правилу: выключенная цель не проверяется. Название, адрес и группа встроенных целей не меняются; кнопка «Сбросить встроенные» возвращает их все во включённое состояние.
- Свои цели добавляются кнопкой «Добавить цель»: название до 48 символов, адрес только https:// (до 512 символов; домен можно указать без пути, он дополнится до https://example.com/), группа — «Базовая цель — интернет» или «Сервис обхода». Свои цели можно изменить и удалить, дубликаты адресов запрещены. Своя цель из группы «Сервис обхода» становится обязательной, только если её отметить в конструкторе правила.
- В диалоге цели кнопка «Проверить адрес» один раз проверяет адрес по HTTPS и показывает время ответа или ошибку (HTTP-код, нет ответа за 4 секунды).
- Список целей хранится локально в %APPDATA%\ZapretDeck\watchdog-targets.json. Полные адреса своих целей никуда не отправляются и не попадают ни в журнал приложения, ни в историю мониторинга: там используются только имена хостов и названия целей.
## Починка
- Если обход перестал работать (процесс winws/winws2 или служба «zapret» остановились), сторож сразу перезапускает его тем же способом: службу — службой, ручной запуск — тем же .bat. Остановленный вами обход не запускается.
- Перезапуск выполняется до 3 попыток: сразу, затем через 15 секунд, 1 минуту и 5 минут перед подбором стратегии или паузой.
- Если перезапуск не помог и включён переключатель «Подбирать новую стратегию, если перезапуск не помог», сторож запускает общий тест стратегий zapret, применяет лучшую и сохраняет её за текущей сетью. Для сети с закреплённой стратегией автоподбор не запускается: сторож только перезапускает обход и сообщает о проблеме.
- Если ни перезапуск, ни подбор не помогли, сторож ставит паузу 30 минут (после неудачного подбора — 60 минут) и не повторяет попытки до её окончания. Смена сети снимает паузу и сбрасывает счётчики. Не более 3 инцидентов в час.
- Действия сторожа записываются в журнал приложения с меткой [WATCHDOG] только при переходах состояний; имена сетей в журнал не попадают. Уведомления показываются тостом, в истории уведомлений и всплывающим сообщением в трее, если окно не в фокусе.
## Настройки
- «Следить за соединением» — главный переключатель (по умолчанию включён).
- «Интервал проверки» — 30, 60, 120 или 300 секунд. Проверка использует WinHTTP и не запускает внешние утилиты.
- «Перезапускать обход при сбое» — включено по умолчанию.
- «Подбирать новую стратегию, если перезапуск не помог» — выключено по умолчанию: тест занимает несколько минут и меняет стратегию.
- «Вести историю мониторинга» — включено по умолчанию. Хранит 5-минутные срезы за 7 дней (с разбивкой по целям), последние 300 проверок и 50 инцидентов в %APPDATA%\ZapretDeck\watchdog-history.json (около 250–350 КБ). Имена сетей и полные URL в файл не пишутся; для своих целей в срезах и проверках сохраняются только имена хостов.
- Кнопка «Проверить сейчас» запускает внеочередную проверку, если обход запущен и сторож не на паузе.
- Если в «Подборе стратегии» включён автоподбор по триггеру мониторинга, «Следить за соединением» и «Вести историю мониторинга» включаются автоматически; выключение любого из них выключает автоподбор по триггеру.
## Мониторинг
- Карточка «Мониторинг соединения» на странице сторожа показывает доступность за 24 часа, число проверок, неудачных, перезапусков и подборов, средний ответ, ленту из 48 получасовых столбиков и последние 10 проверок.
- Кнопка «Подробнее…» открывает окно с вкладками «Обзор», «Проверки» и «Инциденты» и периодом 1 час / 24 часа / 7 дней. Вверху «Обзора» — показатели за период.
- «Доступность по целям» в «Обзоре» имеет два вида, переключаемых кнопками в шапке блока. **«Тепловая карта»** (по умолчанию): строки — включённые цели (сначала обязательные, затем интернет и дополнительные; проблемные — выше), столбцы — интервалы периода (12 пятиминутных за час, 48 получасовых за сутки, 28 шестичасовых за неделю); цвет клетки — всё хорошо, часть проверок не прошла, сбой или нет данных. Есть фильтр «Все / Проблемные», поиск и сортировка «сначала проблемные»; строки прокручиваются внутри блока. Под картой — график задержки и статистика выбранной цели (клик по строке), кнопка «Открыть разбор проверок» открывает последнюю проверку с её сбоем. **«По целям»**: линии задержки для выбранных целей (до 8, плюс шлюз) — цветные чипы с крестиком, кнопка «+ Добавить цель» с поиском по названию и хосту, проблемные цели добавляются на график автоматически при входе в вид; при добавлении цели со сбоями список подсказывает их первыми.
- В «Проверках» можно отфильтровать все, ошибки или действия: в строке — время, итог («успех», «с замечанием» или «сбой»), счётчики по группам правила (интернет, обязательные, дополнительные), шлюз, способ запуска и стратегия, средний ответ, действие сторожа и «Разбор». Раскрытая проверка показывает три карточки равной высоты: «Цели проверки» (сводка по группам и прокручиваемый список всех включённых целей с ответом каждой), «Состояние обхода» (способ запуска, стратегия, процесс, сеть, факт сбоя) и «Решение сторожа» (действие, строка правила с итогами групп, запись в журнал); на узком окне карточки идут друг под другом. Таблица проверок подстраивается под ширину окна и не прокручивается по горизонтали.
- «Открыть журнал» переходит в «Настройки приложения → Журнал приложения» и прокручивает страницу к журналу.
- Нагрузка: до 50 коротких HTTPS-запросов раз в интервал (по одному на включённую цель, около 3–5 КБ каждый) и одна ARP-проверка шлюза; при паузе проверок нет. Дополнительных сетевых запросов мониторинг не создаёт.
"#,
        body_en: r#"# Connection watchdog
## How the connection is checked
- Every selected interval (30, 60, 120 or 300 seconds; 60 by default) the watchdog sends short HTTPS requests to all enabled targets in parallel and checks the gateway via ARP, to distinguish a bypass problem from a router or provider problem. Requests use WinHTTP, the response body is not downloaded, the timeout is 4 seconds; any HTTP status below 400 counts as success.
- Built-in targets: internet — Cloudflare (cp.cloudflare.com) and Google (www.gstatic.com); bypass services — YouTube (www.youtube.com), Discord (discord.com) and Telegram (web.telegram.org).
- 3 failed checks in a row start the repair mode. 2 successful checks in a row return to normal mode and reset the counters.
- “Latency” in monitoring is the average HTTPS request time (DNS + TCP + TLS + HTTP) over the targets that answered, not an ICMP ping. The gateway time is measured separately (ARP).
- While the bypass is stopped by you, the watchdog does not check the connection and never starts the bypass. Checks are also postponed during strategy tests, updates, list operations, DPI detector or Telegram proxy operations and while dialogs are open.
## Success rule
The rule is configured in the “Success rule” card on the watchdog page. The mode is chosen in the “Check mode” list: “Strict (recommended)”, “Soft” or “Custom…”. The gateway (ARP) is always checked and is not controlled by the rule; when it is unreachable, HTTPS targets are skipped.
- **Strict (recommended, default):** internet — at least one enabled base target answered; YouTube and Discord (built-in) are required — both must answer; the remaining bypass services (Telegram and custom ones) are optional: if fewer than their majority answered, the check still succeeds but is marked with a yellow “warning”.
- **Soft:** internet — at least one base target; bypass services — a strict majority of all enabled ones (the previous rule). A failed majority fails the check.
- **Custom…:** opens the constructor. It sets the internet condition (“≥ 1 of enabled” or “all enabled”), required bypass services (checkboxes: every selected one must answer; Telegram or custom targets can be selected), the threshold for the remaining optional services (majority of enabled, at least one, or do not count) and the behavior when the internet is unavailable (“outside the bypass — do not restart the bypass (pause)” or “count as a bypass failure”). The constructor shows the resulting formula at the bottom; “Reset to defaults” restores the strict values. The “Edit…” button next to the mode list reopens the constructor.
- Required services cannot be switched off with a toggle in the target list (a padlock is shown instead); remove their role in the rule or change the mode to disable them. The last enabled base target cannot be switched off either. When a rule is saved, required targets are enabled automatically.
- “Outside the bypass”: when the internet is unavailable (the gateway does not answer or the base-target condition is not met), the watchdog does not restart the bypass or reselect a strategy — after 3 such checks it pauses for 30 minutes. “Count as a bypass failure”: such checks go into the common failure streak and start the normal repair.
## Check targets
- Up to 50 HTTPS targets can be enabled in total: 5 built-in and up to 45 custom. The enabled target count is shown in the “Success rule” card and in the target list; the list has a search by name and host.
- Built-in targets can be disabled with a toggle, except those required by the rule: a disabled target is not checked. Their name, address and group are fixed; “Reset built-ins” turns all of them back on.
- Custom targets are added with “Add target”: a name up to 48 characters, an https:// only address (up to 512 characters; the host may be given without a path and is completed to https://example.com/), and a group — “Base target — internet” or “Bypass service”. Custom targets can be edited and deleted; duplicate addresses are rejected. A custom bypass service becomes required only when it is selected in the rule constructor.
- In the target dialog “Check address” performs a single HTTPS request and shows the response time or the error (HTTP status, no response within 4 seconds).
- The target list is stored locally in %APPDATA%\ZapretDeck\watchdog-targets.json. Full custom addresses are never uploaded and never reach the application log or the monitoring history: only host names and target names are kept there.
## Repair
- If the bypass stops working (the winws/winws2 process or the “zapret” service went down), the watchdog restarts it immediately using the same method: a service as a service, a manual launch with the same .bat file. A bypass stopped by you is never started.
- Up to 3 restart attempts are made: immediately, then after 15 seconds, 1 minute and 5 minutes before strategy reselect or a pause.
- If the restart did not help and “Reselect a strategy if the restart did not help” is enabled, the watchdog runs the regular zapret strategy test, applies the best strategy and remembers it for the current network. For a network with a pinned strategy the reselect is never started: the watchdog only restarts the bypass and reports the problem.
- If neither restart nor reselect helped, the watchdog pauses for 30 minutes (60 minutes after a failed reselect) and does not retry until the pause ends. Changing the network clears the pause and counters. At most 3 incidents per hour.
- Watchdog actions are written to the application log with the [WATCHDOG] tag only on state transitions; network names never go to the log. Notifications appear as a toast, in the notification history and as a tray balloon when the window is not focused.
## Settings
- “Watch the connection” is the master toggle (on by default).
- “Check interval” — 30, 60, 120 or 300 seconds. Checks use WinHTTP and do not start external tools.
- “Restart the bypass on failure” — on by default.
- “Reselect a strategy if the restart did not help” — off by default: a test takes several minutes and changes the strategy.
- “Keep monitoring history” — on by default. Keeps 5-minute slices for 7 days (with per-target breakdown), the last 300 checks and 50 incidents in %APPDATA%\ZapretDeck\watchdog-history.json (about 250–350 KB). Network names and full URLs are not written there; for custom targets only host names are kept in slices and checks.
- The “Check now” button runs an extra check when the bypass is running and the watchdog is not paused.
- If strategy auto-selection by the monitoring trigger is enabled in “Strategy finder”, “Watch the connection” and “Keep monitoring history” are turned on automatically; turning either of them off turns the trigger-based auto-selection off.
## Monitoring
- The “Connection monitoring” card on the watchdog page shows 24-hour availability, checks, failures, restarts and reselects, average response, a 48 half-hour bar strip and the last 10 checks.
- “Details…” opens a window with Overview, Checks and Incidents tabs and the 1 hour / 24 hours / 7 days period. The top of Overview shows the period metrics.
- “Target availability” in Overview has two views switched by the buttons in the block header. **Heatmap** (default): rows are enabled targets (required first, then internet and optional; problems on top), columns are period intervals (12 five-minute for 1 hour, 48 half-hour for 24 hours, 28 six-hour for 7 days); a cell is green when everything was fine, yellow when some checks failed, red on a failure and grey without data. There is an “All / Problems” filter, search and “problems first” sorting; rows scroll inside the block. Below the map are the latency chart and statistics of the selected target (click a row); “Open check details” jumps to the latest check where it failed. **By target**: latency lines for selected targets (up to 8 plus the gateway) — coloured chips with a remove cross, “+ Add target” with search by name and host; problem targets are added automatically when entering the view, and the add list suggests failures first.
- Checks can be filtered to all, failures or actions and expanded: the row shows time, result (“ok”, “warning” or “failed”), per-group counters of the rule (internet, required, optional), gateway, launch method and strategy, average response, watchdog action and “Open”. The expanded check shows three equal-height cards: “Probe targets” (group summary and a scrollable list of all enabled targets with each answer), “Bypass state” (launch method, strategy, process, network, failure) and “Watchdog decision” (action, rule line with group results, log entry); on a narrow window they stack vertically. The checks table adapts to the window width and never scrolls horizontally.
- “Open log” goes to “App settings → Application log” and scrolls the page to the log.
- Load: up to 50 short HTTPS requests per interval (one per enabled target, about 3–5 KB each) and one ARP gateway check; no checks while paused. Monitoring makes no additional network requests.
"#,
    },
    Topic {
        id: "troubleshooting",
        category_ru: "Помощь",
        category_en: "Help",
        title_ru: "Частые проблемы",
        title_en: "Troubleshooting",
        body_ru: r#"# Обход не работает или сайты не открываются
- Проверьте Главное → Статус: запущен ли обход и какая стратегия используется.
- Попробуйте другую стратегию в разделе «Стратегии» или запустите подбор стратегии.
- Обновите списки IPSet/hosts и версию zapret.
- Проверьте режим IPSet: «Выключен», «По списку» или «Все адреса». Если выбран «По списку», нужные IP должны быть в ipset-all.txt.
- Проверьте пользовательские списки: домен может быть в list-exclude-user.txt, а IP — в ipset-exclude-user.txt.
- Проверьте целостность файлов и отсутствие конфликтов: VPN, другой прокси, сторонний winws/winws2, служба другого экземпляра zapret, антивирус.
- Запустите диагностику на Главном и посмотрите Настройки zapret → Журнал zapret.

# Служба не устанавливается или не запускается
- Убедитесь, что приложение запущено с правами администратора.
- Антивирус или защитник Windows может блокировать WinDivert или создание службы; добавьте папку zapret в исключения, если доверяете файлам.
- Остановите конфликтующие службы/процессы через диагностику или вручную.
- Проверьте журнал zapret: там видны команды service.bat и коды ошибок.

# После обновления перестало работать
- Откройте Настройки zapret → Обновления и бэкапы → История обновлений и восстановите предыдущую версию или бэкап.
- Проверьте целостность файлов; при необходимости переустановите zapret (с сохранением пользовательских списков или без).
- Если обновление не установилось, файлы не должны были измениться; проверьте уведомления и журнал.

# Telegram-прокси не работает
- Убедитесь, что прокси запущен (статус «работает»), и что Telegram подключён к этой записи прокси.
- Если порт занят, нажмите «Остановить другой TgWsProxy…», смените порт или закройте программу, которая его использует.
- Проверьте секрет, ссылку tg://proxy, DC → IP, CF Proxy fallback и доступность интернета/Cloudflare.
- Посмотрите журнал Telegram-прокси (режимы «События» и «Весь вывод»).
- Остановите и снова запустите прокси, затем заново скопируйте ссылку в Telegram.
- Если не работает официальный клиент, проверьте его в самом приложении tg-ws-proxy; ZapretDeck может только скачать, открыть или удалить его.

# DPI-детектор не запускается или показывает ошибки
- Проверьте интернет и доступность GitHub/серверов проверок.
- Проверки DPI выполняет встроенный движок и без официального модуля. Если не запускается сам официальный модуль, откройте его кнопкой «Открыть официальный модуль»; при необходимости удалите и скачайте заново.
- Если проверка зависла, нажмите «Остановить проверку»; подробности хода проверки и ошибки смотрите в «Журнале DPI-детектора».
- Уменьшите число параллельных проверок или увеличьте таймауты, если сеть медленная.
- Учтите, что некоторые проверки могут быть недоступны у вашего провайдера или в вашем регионе.

# GitHub недоступен, ничего не скачивается
- Проверьте подключение к интернету, VPN/прокси и DNS.
- Повторите попытку позже: GitHub может быть временно недоступен.
- Для базовой работы zapret и нативного Telegram-прокси загрузки с GitHub не требуются.

# Списки не сохраняются
- Пустой файл сохранить нельзя: оставьте хотя бы одну запись или комментарий # Never leave this file empty.
- Исправьте строки с ошибками: неверный домен или IP, лишние символы, пробелы.
- При конфликте внешнего изменения выберите «Загрузить с диска» или «Оставить мои изменения».
- Убедитесь, что папка zapret доступна для записи и файл не занят другой программой.
- Проверьте, что в поле нет только комментариев, если ожидаете записи.

# Приложение не запускается или закрылось
- Проверьте %APPDATA%\ZapretDeck\error.log, logs\app.log и logs\zapret.log.
- Если приложение уже запущено, повторный запуск просто показывает существующее окно из трея.
- При проблемах со службой или драйвером запустите приложение от имени администратора.
- Если окно не видно, проверьте значок в системном трее.

# Где искать журналы и отчёты
- Журналы: %APPDATA%\ZapretDeck\logs (zapret.log — журнал zapret, app.log — журнал приложения, tgproxy.log — журнал Telegram-прокси, dpi.log — журнал DPI-детектора).
- История обновлений: %APPDATA%\ZapretDeck\update-history-rust.txt.
- Результаты тестов стратегий: utils\test results в папке zapret.
- Отчёты DPI-детектора: %APPDATA%\ZapretDeck\dpidetector\reports и история проверок в интерфейсе.
"#,
        body_en: r#"# The bypass does not work or websites do not open
- Check Overview → Status: whether the bypass is running and which strategy is used.
- Try another strategy in the “Strategies” section or run the strategy finder.
- Update IPSet/hosts lists and the zapret version.
- Check the IPSet mode: “Disabled”, “From list” or “All addresses”. With “From list”, the needed IPs must be in ipset-all.txt.
- Check user lists: the domain may be in list-exclude-user.txt and the IP in ipset-exclude-user.txt.
- Check file integrity and conflicts: VPN, another proxy, third-party winws/winws2, a service from another zapret instance, antivirus.
- Run diagnostics on Overview and check zapret settings → zapret log.

# The service does not install or start
- Make sure the app is running as administrator.
- Antivirus or Windows Defender may block WinDivert or service creation; add the zapret folder to exclusions if you trust the files.
- Stop conflicting services/processes via diagnostics or manually.
- Check the zapret log: it shows service.bat commands and error codes.

# Something stopped working after an update
- Open zapret settings → Updates and backups → Update history and restore the previous version or a backup.
- Check file integrity; reinstall zapret if needed (with or without keeping user lists).
- If the update did not install, files should not have changed; check notifications and the log.

# The Telegram proxy does not work
- Make sure the proxy is running (status “running”) and Telegram uses this proxy entry.
- If the port is busy, press “Stop the other TgWsProxy…”, change the port or close the app using it.
- Check the secret, tg://proxy link, DC → IP, CF Proxy fallback and internet/Cloudflare availability.
- Check the Telegram proxy log (“Events” and “All output” modes).
- Stop and start the proxy again, then copy the link into Telegram again.
- If the official client does not work, check it in the tg-ws-proxy application itself; ZapretDeck can only download, open or remove it.

# The DPI detector does not start or reports errors
- Check the internet and GitHub/check server availability.
- DPI checks run in the built-in engine and do not need the official module. If the official module itself does not start, open it with “Open official module”; if needed, remove and download it again.
- If a check hangs, press “Stop check”; see the “DPI detector log” for check progress and errors.
- Reduce concurrency or increase timeouts on a slow network.
- Some checks may be unavailable with your provider or in your region.

# GitHub is unavailable, nothing downloads
- Check your internet connection, VPN/proxy and DNS.
- Retry later: GitHub may be temporarily unavailable.
- Basic zapret and native Telegram proxy operation do not require GitHub downloads.

# Lists are not saved
- An empty file cannot be saved: keep at least one entry or the comment # Never leave this file empty.
- Fix lines with errors: an invalid domain or IP, extra characters, spaces.
- On an external change conflict, choose “Load from disk” or “Keep my changes”.
- Make sure the zapret folder is writable and the file is not locked by another app.
- Check that the field is not comment-only if you expect entries.

# The app does not start or has closed
- Check %APPDATA%\ZapretDeck\error.log, logs\app.log and logs\zapret.log.
- If the app is already running, a second launch simply shows the existing window from the tray.
- For service or driver problems, run the app as administrator.
- If the window is not visible, check the system tray icon.

# Where to find logs and reports
- Logs: %APPDATA%\ZapretDeck\logs (zapret.log — zapret log, app.log — application log, tgproxy.log — Telegram proxy log, dpi.log — DPI detector log).
- Update history: %APPDATA%\ZapretDeck\update-history-rust.txt.
- Strategy test results: utils\test results in the zapret folder.
- DPI detector reports: %APPDATA%\ZapretDeck\dpidetector\reports and check history in the UI.
"#,
    },
    Topic {
        id: "safety_data",
        category_ru: "Помощь",
        category_en: "Help",
        title_ru: "Безопасность и данные",
        title_en: "Safety and data",
        body_ru: r#"# Права и компоненты
- Права администратора нужны для установки и запуска службы Windows «zapret», а также для операций с драйвером WinDivert. Без них доступны нативный Telegram-прокси, DPI-детектор и чтение состояния.
- zapret использует драйвер WinDivert для перехвата пакетов. Это легальный сетевой драйвер, но антивирусы могут относиться к нему настороженно.
- Скачиваемые компоненты: официальный клиент tg-ws-proxy (GitHub Flowseal, MIT) и официальный модуль DPI-детектор (GitHub Runnin4ik/dpi-detector). Они сохраняются в %APPDATA%\ZapretDeck (tgws и dpidetector) и проверяются по SHA-256. Их можно удалить в любой момент.
- Скрытие WinDivert использует файлы windivert-hide (WinDivert.dll и Monkey64.sys) из репозитория bol-van/zapret-win-bundle (ветка master); они не встроены в ZapretDeck.exe, скачиваются при включении по кнопке, проверяются по SHA-256 и кэшируются в %APPDATA%\ZapretDeck\windivert-hide\files. ZapretDeck их не изменяет.
- Системный hosts изменяется только по кнопке в отдельном диалоге: показывается предпросмотр, перед записью создаётся резервная копия в %APPDATA%\ZapretDeck\backups\hosts (последние 10), доступен откат. Службы, реестр, процессы, порты, DNS, загрузки и распаковка архивов выполняются через WinAPI и встроенные библиотеки, без внешних утилит reg.exe, sc.exe, net.exe, taskkill, curl.exe и tar.exe.

# Что важно понимать
- zapret не является VPN или прокси для всего трафика и не шифрует его. Он меняет способ отправки пакетов, чтобы обойти DPI-ограничения, но не скрывает ваш IP и не даёт анонимности.
- Локальный Telegram-прокси передаёт только трафик Telegram Desktop, подключённого к нему; он тоже не заменяет VPN.
- Результат обхода зависит от провайдера, региона и обновлений блокировок. Используйте приложение в соответствии с законом и правилами вашего интернета.
- Сторонние компоненты и обход могут перестать работать после изменений у провайдера или обновлений; делайте резервные копии и используйте на свой риск.

# Конфиденциальность и сеть
- Приложение не отправляет телеметрию и не требует учётной записи.
- Сетевые запросы используются для: проверки обновлений и скачивания архивов/модулей с GitHub, проверки и загрузки списков, сетевых проверок DPI-детектора, подключений Telegram-прокси и его тестов.
- Журналы могут содержать домены, IP-адреса и другие данные вашей сети. Не публикуйте их без необходимости.

# Где хранятся данные
- Настройки, уведомления, история обновлений, журналы, резервные копии списков и hosts, скачанные модули и файлы скрытия: %APPDATA%\ZapretDeck (резервные копии hosts — в backups\hosts, последние 10).
- Пользовательские списки: lists в папке zapret.
- Результаты тестов стратегий: utils\test results в папке zapret.
- Резервные копии zapret: папки «<имя zapret> backup <дата>» рядом с папкой zapret.

# Удаление данных
- Настройки приложения → Сброс и удаление данных → «Сбросить настройки» очищает данные приложения в %APPDATA%\ZapretDeck (кроме папки backups), журналы и временные файлы, не трогая zapret, бэкапы в папке backups и ярлык. Сначала выключите «Скрывать WinDivert от античитов».
- «Удалить данные приложения» удаляет данные приложения в %APPDATA%\ZapretDeck (кроме папки backups) и закрывает приложение; файлы zapret остаются. Флажок «Удалить также бэкапы и ярлык с рабочего стола» удаляет все бэкапы и ярлык.
- Чтобы удалить приложение полностью, удалите папку zapret вручную после остановки обхода.
"#,
        body_en: r#"# Rights and components
- Administrator rights are required to install and start the “zapret” Windows service and for WinDivert driver operations. Without them the native Telegram proxy, DPI detector and status reading remain available.
- zapret uses the WinDivert driver to intercept packets. It is a legitimate network driver, but antiviruses may be suspicious of it.
- Downloaded components: the official tg-ws-proxy client (GitHub Flowseal, MIT) and the official DPI detector module (GitHub Runnin4ik/dpi-detector). They are stored in %APPDATA%\ZapretDeck (tgws and dpidetector) and verified by SHA-256. They can be removed at any time.
- WinDivert hiding uses windivert-hide files (WinDivert.dll and Monkey64.sys) from the bol-van/zapret-win-bundle repository (master branch); they are not embedded into ZapretDeck.exe, are downloaded on demand when enabling, verified by SHA-256 and cached in %APPDATA%\ZapretDeck\windivert-hide\files. ZapretDeck does not modify them.
- The system hosts file is modified only from a button in a dedicated dialog: a preview is shown, a backup is created in %APPDATA%\ZapretDeck\backups\hosts before each write (the latest 10 are kept) and rollback is available. Services, registry, processes, ports, DNS, downloads and archive extraction use WinAPI and bundled libraries, without external reg.exe, sc.exe, net.exe, taskkill, curl.exe or tar.exe tools.

# What is important to understand
- zapret is not a VPN or a proxy for all traffic and does not encrypt it. It changes how packets are sent to bypass DPI restrictions, but does not hide your IP or provide anonymity.
- The local Telegram proxy carries only Telegram Desktop traffic connected to it; it does not replace a VPN either.
- Bypass results depend on your provider, region and blocking updates. Use the app in accordance with the law and your internet provider rules.
- Third-party components and the bypass may stop working after provider changes or updates; keep backups and use at your own risk.

# Privacy and network
- The app sends no telemetry and requires no account.
- Network requests are used for: update checks and downloading archives/modules from GitHub, list checks and downloads, DPI detector network checks, Telegram proxy connections and its tests.
- Logs may contain domains, IP addresses and other network data. Do not publish them unless necessary.

# Where data is stored
- Settings, notifications, update history, logs, list and hosts backups, downloaded modules and hide files: %APPDATA%\ZapretDeck (hosts backups are in backups\hosts, the latest 10).
- User lists: lists in the zapret folder.
- Strategy test results: utils\test results in the zapret folder.
- zapret backups: “<zapret name> backup <date>” folders next to the zapret folder.

# Removing data
- App settings → Reset and data removal → “Reset settings” clears app data in %APPDATA%\ZapretDeck (except the backups folder), logs and temporary files without touching zapret, backups in the backups folder or the shortcut. Turn off “Hide WinDivert from anti-cheats” first.
- “Delete application data” removes app data in %APPDATA%\ZapretDeck (except the backups folder) and closes the app; zapret files remain. The “Also delete backups and the desktop shortcut” checkbox removes all backups and the shortcut.
- To remove the app completely, delete the zapret folder manually after stopping the bypass.
"#,
    },
    Topic {
        id: "profile_report",
        category_ru: "Настройки",
        category_en: "Settings",
        title_ru: "Настройка и обслуживание: профиль и отчёт для поддержки",
        title_en: "Setup and maintenance: profile and support report",
        body_ru: r#"# Настройка и обслуживание
- Раздел «Настройки приложения → Настройка и обслуживание» объединяет мастер настройки и мастер переноса и отчёта. Второй мастер также открывается с первого экрана мастера настройки кнопкой «Профиль и отчёт для поддержки…».
- Мастер «Настройка и обслуживание» состоит из шагов: «Что сделать?» → «Состав» → «Проверка» → «Готово». Любой шаг можно отменить до применения; окно закрывается по Esc или крестику без изменений.

## Сохранить профиль
- Профиль — один JSON-файл (schema 1). В него можно включить настройки приложения (только переносимые, без путей и размеров окна), пользовательские списки list-general-user.txt, list-exclude-user.txt и ipset-exclude-user.txt, выбранную стратегию и режим запуска, настройки Telegram-прокси (адрес, DC → IP, домены, буфер, пул).
- Секрет Telegram-прокси по умолчанию не включается; отдельный флажок записывает его в файл открытым текстом — включайте только для доверенного файла.
- В профиль не входят пароли, абсолютные пути, история обновлений, кэши, отчёты, размеры окна, состояние мастера и автозапуск.
- Файл сохраняется только по кнопке «Сохранить профиль…» через системный диалог Windows (имя вида zapretdeck-profile-ГГГГ-ММ-ДД.json).

## Импортировать профиль
- Выберите JSON-файл кнопкой «Выбрать файл…». Файл проверяется сразу: схема, значения настроек, списки, имя стратегии, настройки Telegram-прокси. Неизвестные поля игнорируются.
- На шаге «Проверка» показывается, что изменится: настройки, списки (сколько строк было и станет), стратегия и режим запуска, настройки Telegram-прокси, а также предупреждения. Ничего не меняется до кнопки «Применить импорт».
- Перед применением текущее состояние сохраняется в %APPDATA%\ZapretDeck\backups\profile-<дата> (settings.ini, lists, tgproxy.json, meta.txt); хранятся последние 5 копий. Затем применяются настройки, списки, выбранная стратегия (если такая стратегия есть в папке zapret) и настройки Telegram-прокси; пароли и абсолютные пути из файла не применяются.
- Импорт не изменяет файлы zapret, драйверы, службу Windows и Telegram-клиент, не запускает скачивания и не устанавливает службу. Секрет Telegram-прокси заменяется только если он есть в файле.

## Отчёт для поддержки
- Отчёт — это Markdown-сводка для GitHub issue или форума: версии ZapretDeck, zapret и Windows, права администратора, режим обхода и стратегия, состояние WinDivert, установленные компоненты (tg-ws-proxy, dpi-detector), сводка последней проверки DPI-детектора, переносимые настройки и последние 200 строк журналов приложения, zapret, Telegram-прокси и DPI-детектора.
- Состав отчёта настраивается: можно отключить журналы, настройки, сводку DPI-детектора или компоненты. Отчёт всегда сначала открывается в предпросмотре.
- Перед показом заменяются пути %USERPROFILE%, %APPDATA%, %LOCALAPPDATA%, %TEMP%, папка zapret и рабочий стол, имя пользователя и имя компьютера; вырезаются секрет и ссылка Telegram-прокси, токены, пароли и длинные hex-строки.
- Домены и IP-адреса сайтов из журналов не удаляются: если они найдены, показывается предупреждение. Отчёт копируется в буфер обмена или сохраняется в файл .md только по кнопке и никуда не отправляется автоматически.
"#,
        body_en: r#"# Setup and maintenance
- The “App settings → Setup and maintenance” section combines the setup wizard and the transfer and report wizard. The latter also opens from the first screen of the setup wizard with the “Profile and support report…” button.
- The “Setup and maintenance” wizard has the steps: “What to do?” → “Contents” → “Review” → “Done”. You can cancel any step before applying; Esc or the close button closes the window without changes.

## Save profile
- A profile is one JSON file (schema 1). It can include the application settings (portable ones only, without paths and window size), the user lists list-general-user.txt, list-exclude-user.txt and ipset-exclude-user.txt, the selected strategy and run mode, and the Telegram proxy settings (address, DC → IP, domains, buffer, pool).
- The Telegram proxy secret is not included by default; a separate checkbox writes it into the file in clear text — enable it only for a trusted file.
- The profile never includes passwords, absolute paths, update history, caches, reports, window size, the wizard state or autostart.

## Import profile
- Choose a JSON file with “Choose file…”. The file is validated immediately: schema, setting values, lists, strategy name and Telegram proxy settings. Unknown fields are ignored.
- The “Review” step shows what will change: settings, lists (entry counts before and after), strategy and run mode, Telegram proxy settings, and warnings. Nothing changes until “Apply import” is pressed.
- Before applying, the current state is saved to %APPDATA%\ZapretDeck\backups\profile-<date> (settings.ini, lists, tgproxy.json, meta.txt); the last 5 copies are kept. Then the settings, lists, selected strategy (only if installed in the zapret folder) and Telegram proxy settings are applied; passwords and absolute paths from the file are never applied.
- Importing does not change zapret files, drivers, the Windows service or the Telegram client, starts no downloads and installs no service. The Telegram proxy secret is replaced only if the file contains one.

## Support report
- The report is a Markdown summary for a GitHub issue or a forum: ZapretDeck, zapret and Windows versions, administrator rights, bypass mode and strategy, WinDivert state, installed components (tg-ws-proxy, dpi-detector), the latest DPI detector check summary, portable settings and the last 200 lines of the application, zapret, Telegram proxy and DPI detector logs.
- The report contents are configurable: logs, settings, DPI summary and components can be turned off. The report is always previewed first.
- Before the preview, %USERPROFILE%, %APPDATA%, %LOCALAPPDATA%, %TEMP%, the zapret folder and the desktop path, the user name and the computer name are replaced; the Telegram proxy secret and link, tokens, passwords and long hex strings are redacted.
- Website domains and IP addresses from logs are not removed: when any are found, a warning is shown. The report is copied to the clipboard or saved to a .md file only by button and is never sent automatically.
"#,
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn topics_are_complete_and_unique() {
        assert_eq!(topics().len(), 13);
        let ids: Vec<&str> = topics().iter().map(|t| t.id).collect();
        assert!(ids.contains(&"zapret_settings"));
        assert!(ids.contains(&"app_settings"));
        assert!(ids.contains(&"watchdog"));
        assert!(!ids.contains(&"settings_ui"));
        let mut ids = HashSet::new();
        for t in topics() {
            assert!(ids.insert(t.id), "duplicate id {}", t.id);
            assert!(!t.title_ru.is_empty() && !t.title_en.is_empty());
            assert!(!t.category_ru.is_empty() && !t.category_en.is_empty());
            assert!(t.body_ru.len() > 300, "{} RU body too short", t.id);
            assert!(t.body_en.len() > 300, "{} EN body too short", t.id);
            assert!(t.body_ru.contains("zapret") || t.id == "safety_data");
            // Convention: never call the bypass "Запрет".
            for text in [t.title_ru, t.category_ru, t.body_ru] {
                assert!(
                    !text.to_lowercase().contains("запрет"),
                    "forbidden wording in {}",
                    t.id
                );
            }
        }
    }

    #[test]
    fn search_matches_title_body_and_requires_all_words() {
        let all = topics();
        for t in all {
            assert!(matches_query(t, "   ", true));
            assert!(matches_query(t, "", false));
        }
        let tg = all.iter().find(|t| t.id == "telegram_proxy").unwrap();
        assert!(matches_query(tg, "telegram", true));
        assert!(matches_query(tg, "TELEGRAM PROXY", false));
        assert!(matches_query(tg, "Cloudflare", true));
        assert!(matches_query(tg, "cloudflare worker", false));
        assert!(!matches_query(tg, "telegram nonexistentword", true));
        let zapret_how = all.iter().find(|t| t.id == "zapret_how").unwrap();
        assert!(matches_query(zapret_how, "WinDivert", true));
        let lists = all.iter().find(|t| t.id == "lists").unwrap();
        assert!(matches_query(lists, "list-exclude-user.txt", false));
        assert!(matches_query(lists, "блокнот", true));
        let zapret_settings = all.iter().find(|t| t.id == "zapret_settings").unwrap();
        assert!(matches_query(zapret_settings, "журнал zapret", true));
        assert!(matches_query(zapret_settings, "zapret.log", false));
        assert!(matches_query(zapret_settings, "расположение", true));
        let app_settings = all.iter().find(|t| t.id == "app_settings").unwrap();
        assert!(matches_query(app_settings, "Настройки приложения", true));
        assert!(matches_query(app_settings, "app.log", false));
    }

    #[test]
    fn every_language_body_uses_expected_markup_and_key_terms() {
        let all = topics();
        for t in all {
            assert!(t.body_ru.lines().next().unwrap().starts_with("# "));
            assert!(t.body_en.lines().next().unwrap().starts_with("# "));
        }
        let all_ru: String = all.iter().map(|t| t.body_ru).collect();
        let all_en: String = all.iter().map(|t| t.body_en).collect();
        for needle in ["zapret", "Telegram", "DPI", "WinDivert", "ZapretDeck.exe"] {
            assert!(all_ru.contains(needle), "RU help misses {needle}");
            assert!(all_en.contains(needle), "EN help misses {needle}");
        }
        assert!(!all_ru.to_lowercase().contains("zapret-ui-rust"));
        assert!(!all_en.to_lowercase().contains("zapret-ui-rust"));
        for needle in ["list-general-user.txt", "tg-ws-proxy", "Runnin4ik/dpi-detector"] {
            assert!(all_ru.contains(needle), "RU help misses {needle}");
            assert!(all_en.contains(needle), "EN help misses {needle}");
        }
        for needle in [
            "Настройки zapret",
            "Настройки приложения",
            "Журнал zapret",
            "Журнал приложения",
            "Официальный клиент",
            "Официальный модуль",
            "zapret.log",
            "app.log",
            "tgproxy.log",
            "dpi.log",
            "dpi-detector",
        ] {
            assert!(all_ru.contains(needle), "RU help misses {needle}");
        }
        for needle in [
            "zapret settings",
            "App settings",
            "zapret log",
            "Application log",
            "Official client",
            "Official module",
            "zapret.log",
            "app.log",
            "tgproxy.log",
            "dpi.log",
            "dpi-detector",
        ] {
            assert!(all_en.contains(needle), "EN help misses {needle}");
        }
    }
}
