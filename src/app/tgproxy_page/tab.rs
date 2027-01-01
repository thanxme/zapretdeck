use super::*;

impl App {
    pub(in crate::app) fn tgproxy_tab(&mut self, ui: &mut egui::Ui) {
        let p = Palette::for_theme(&self.settings.theme);
        let mut action: Option<Action> = None;
        let mut hint_popup: Option<String> = None;
        let busy = self.shared.tgproxy_busy.load(Ordering::SeqCst);
        let present = self.tg_present;
        let installed = self.tg_installed.clone();
        let status = self.tg_status.clone();
        let engine_now = self.settings.tgproxy_engine.clone();
        let mut engine = engine_now.clone();
        let engine_native = engine_now == "native";
        let native_running = self.tgproxy_native_is_running();
        let handshake_warned = engine_native && native_running && self.tg_handshake_warned;
        let handshake_warning = if handshake_warned {
            self.tg_handshake_warning_text()
        } else {
            String::new()
        };
        let running = if engine_native {
            native_running
        } else {
            matches!(status, tgproxy::ProcessStatus::Running { .. })
        };
        let external_info = match &status {
            tgproxy::ProcessStatus::ExternalRunning { pid, path } => {
                Some((*pid, path.clone()))
            }
            _ => None,
        };
        let external_running = external_info.is_some();
        let import_candidate = self.tg_import_candidate.clone();
        let config_error = self.tg_config_error;
        let busy_label = self.tg_busy_label.clone().unwrap_or_else(|| {
            self.lv(
                "Выполняется операция с tg-ws-proxy…",
                "tg-ws-proxy operation in progress…",
            )
        });

        let mut host = self.tg_host.clone();
        let mut port_s = self.tg_port.clone();
        let mut secret = self.tg_secret.clone();
        let mut dc_ip = self.tg_dc_ip.clone();
        let mut cfproxy = self.tg_cfproxy;
        let mut h2 = self.tg_h2;
        let mut user_enabled = self.tg_user_enabled;
        let mut user_domains = self.tg_user_domains.clone();
        let mut worker_enabled = self.tg_worker_enabled;
        let mut worker_domains = self.tg_worker_domains.clone();
        let mut buf_kb = self.tg_buf_kb.clone();
        let mut pool_size = self.tg_pool_size.clone();
        let mut log_max_mb = self.tg_log_max_mb.clone();
        let mut force_test_dc = self.tg_force_test_dc;
        let mut no_secure = self.tg_no_secure;
        let mut verbose = self.tg_verbose;
        let mut advanced_open = self.tg_advanced_open;

        let (saved_cfg, _) = tgproxy::load_config_values(&self.settings.lang);
        let link = tgproxy::proxy_link(&saved_cfg);
        let basic_dirty = self.tg_host.trim() != saved_cfg.host
            || self.tg_port.trim() != saved_cfg.port.to_string()
            || self.tg_secret.trim().to_lowercase() != saved_cfg.secret.to_lowercase();
        let advanced_dirty = self.tg_dc_ip.replace("\r\n", "\n").trim()
            != tgproxy::format_dc_ip(&saved_cfg.dc_ip).trim()
            || tgproxy::coerce_domains(&self.tg_user_domains)
                != saved_cfg.cfproxy_user_domain
            || tgproxy::coerce_domains(&self.tg_worker_domains)
                != saved_cfg.cfproxy_worker_domain
            || self.tg_buf_kb.trim() != saved_cfg.buf_kb.to_string()
            || self.tg_pool_size.trim() != saved_cfg.pool_size.to_string()
            || self
                .tg_log_max_mb
                .trim()
                .parse::<f64>()
                .map_or(true, |v| (v - saved_cfg.log_max_mb).abs() > 1e-9)
            || self.tg_cfproxy != saved_cfg.cfproxy
            || self.tg_h2 != saved_cfg.h2
            || self.tg_user_enabled != saved_cfg.cfproxy_user_domain_enabled
            || self.tg_worker_enabled != saved_cfg.cfproxy_worker_enabled
            || self.tg_force_test_dc != saved_cfg.force_test_dc
            || self.tg_no_secure != saved_cfg.no_secure
            || self.tg_verbose != saved_cfg.verbose;

        let t_conn = self.lv("Подключение", "Connection");
        let t_settings = self.lv("Настройки прокси", "Proxy settings");
        let t_integrity_upd = self.lv("Официальный клиент", "Official client");
        let t_desc = self.lv(
            "Локальный MTProto-прокси для Telegram Desktop, передающий трафик через WebSocket. В ZapretDeck встроен нативный движок на Rust; дополнительно можно скачать официальный клиент tg-ws-proxy от Flowseal (GitHub, MIT). Это отдельное решение, не входящее в zapret.",
            "Local MTProto proxy for Telegram Desktop that forwards traffic over WebSocket. ZapretDeck includes a built-in native Rust engine; optionally you can download the official tg-ws-proxy client by Flowseal (GitHub, MIT). It is a separate solution, not part of zapret.",
        );
        let b_download = self.lv("Скачать и установить", "Download and install");
        let b_open_official_module = self.lv("Открыть официальный модуль", "Open official module");
        let b_start = self.lv("Запустить", "Start");
        let b_stop = self.lv("Остановить", "Stop");
        let b_restart = self.lv("Перезапустить", "Restart");
        let b_open_tg = self.lv("Открыть в Telegram", "Open in Telegram");
        let b_copy_link = self.lv("Скопировать ссылку", "Copy link");
        let b_save = self.lv("Сохранить основные настройки", "Save basic settings");
        let b_apply_advanced = self.lv("Применить дополнительные", "Apply advanced");
        let b_regen = self.lv("Сгенерировать", "Generate");
        let b_remove = self.lv("Удалить официальный клиент", "Remove official client");
        let b_stop_external = self.lv("Остановить другой TgWsProxy…", "Stop the other TgWsProxy…");
        let b_import = self.lv("Импортировать настройки…", "Import settings…");

        let (status_txt, status_color) = if engine_native {
            if native_running {
                (self.l("работает", "running").to_string(), p.success)
            } else {
                (
                    self.l("остановлен", "stopped").to_string(),
                    p.text_secondary,
                )
            }
        } else {
            match &status {
                tgproxy::ProcessStatus::Running { .. } => {
                    (self.l("работает", "running").to_string(), p.success)
                }
                tgproxy::ProcessStatus::ExternalRunning { .. } => (
                    self.l("запущен другой экземпляр", "another instance is running")
                        .to_string(),
                    p.warning,
                ),
                tgproxy::ProcessStatus::Stopped => (
                    self.l("остановлен", "stopped").to_string(),
                    p.text_secondary,
                ),
            }
        };
        let version_txt = if engine_native {
            self.lv("встроенный (Rust)", "built-in (Rust)")
        } else {
            installed
                .as_ref()
                .map(|i| i.version.clone())
                .unwrap_or_else(|| self.lv("неизвестна", "unknown"))
        };
        let addr_txt = format!("{}:{}", saved_cfg.host, saved_cfg.port);
        let secret_txt = saved_cfg.secret.clone();
        let link_row = format!("{}: {}", self.lv("Ссылка", "Link"), link);
        let note_external = self.lv(
            "Обнаружен запущенный TgWsProxy не из папки ZapretDeck. Остановите его, чтобы освободить порт и избежать конфликта с выбранным движком.",
            "A TgWsProxy instance not from the ZapretDeck folder is running. Stop it to free the port and avoid a conflict with the selected engine.",
        );
        let note_import = self.lv(
            "Найдены настройки другого tg-ws-proxy, отличающиеся от настроек ZapretDeck. Их можно импортировать: хост, порт, секрет, DC → IP и остальные общие параметры.",
            "Settings of another tg-ws-proxy that differ from ZapretDeck settings were found. You can import host, port, secret, DC → IP and other shared options.",
        );
        let note_config_bad = self.lv(
            "Файл config.json повреждён и будет заменён настройками по умолчанию при сохранении.",
            "config.json is damaged and will be replaced with defaults when saving.",
        );

        let t_status = self.lv("Статус", "Status");
        let t_version = self.lv("Версия", "Version");
        let t_address = self.lv("Адрес", "Address");
        let t_secret = self.lv("Секрет", "Secret");
        let t_host = self.lv("Хост", "Host");
        let t_port = self.lv("Порт", "Port");
        let t_secret_hint = self.lv(
            "Секрет — 32 шестнадцатеричных символа. Он используется в ссылке tg://proxy; после изменения сохраните настройки — запущенный прокси перезапустится автоматически.",
            "The secret is 32 hexadecimal characters. It is used in the tg://proxy link; after changing it, save settings — the running proxy will restart automatically.",
        );
        let t_route = self.lv("Маршрутизация Telegram", "Telegram routing");
        let t_dc = self.lv("DC → IP", "DC → IP");
        let t_dc_hint = self.lv(
            "По одной записи в строке в формате DC:IP, например 2:149.154.167.220. Используется для подключения к серверам Telegram.",
            "One entry per line in DC:IP format, for example 2:149.154.167.220. Used to connect to Telegram servers.",
        );
        let t_cfproxy = self.lv("CF Proxy fallback", "CF Proxy fallback");
        let cfproxy_hint = self.lv(
            "При недоступности WebSocket направлять трафик через Cloudflare-прокси. Обычно следует оставить включённым.",
            "Forward traffic through Cloudflare proxy when WebSocket is unavailable. Usually should stay enabled.",
        );
        let t_h2 = self.lv("HTTP/2 для медиа", "HTTP/2 for media");
        let h2_hint = self.lv(
            "Использовать HTTP/2 для медиа-соединений через CF Proxy. Требует включённого CF Proxy fallback.",
            "Use HTTP/2 for media connections through CF Proxy. Requires CF Proxy fallback.",
        );
        let t_user_domains = self.lv(
            "Свои домены CF Proxy",
            "Custom CF Proxy domains",
        );
        let user_domains_hint = self.lv(
            "Список доменов Cloudflare-прокси через пробел, запятую или с новой строки. Если выключено, используется автоматический список Flowseal.",
            "Cloudflare proxy domains separated by spaces, commas or new lines. When disabled, Flowseal's automatic list is used.",
        );
        let t_worker_domains = self.lv(
            "Домены Cloudflare Worker",
            "Cloudflare Worker domains",
        );
        let worker_domains_hint = self.lv(
            "Домены ваших Cloudflare Worker для fallback-подключений. Оставьте пустым, если они не используются.",
            "Your Cloudflare Worker domains for fallback connections. Leave empty if unused.",
        );
        let t_extra = self.lv("Сеть и отладка", "Network and debugging");
        let t_buf = self.lv("Буфер, KB", "Buffer, KB");
        let t_pool = self.lv("Размер пула", "Pool size");
        let t_log_mb = self.lv("Журнал, MB", "Log, MB");
        let t_force_test_dc = self.lv("Тестовые DC", "Test DCs");
        let force_test_dc_hint = self.lv(
            "Принудительно направлять весь трафик в тестовые дата-центры Telegram. Обычно не требуется.",
            "Force all traffic to Telegram test data centers. Usually not needed.",
        );
        let t_no_secure = self.lv("Без TLS (порт 80)", "No secure (port 80)");
        let no_secure_hint = self.lv(
            "Использовать незашифрованные HTTP/WebSocket-соединения для CF Proxy/Worker (порт 80). Не рекомендуется.",
            "Use unencrypted HTTP/WebSocket connections for CF Proxy/Worker (port 80). Not recommended.",
        );
        let t_verbose = self.lv("Подробный журнал", "Verbose log");
        let verbose_hint = self.lv(
            "Писать подробные отладочные события: для нативного движка — в журнал Telegram-прокси (раздел «Журнал Telegram-прокси»), для официального клиента — в его собственный proxy.log (уровень DEBUG вместо INFO).",
            "Write detailed debug events: for the native engine into the Telegram proxy log (the “Telegram proxy log” section), for the official client into its own proxy.log (DEBUG level instead of INFO).",
        );
        let t_save_note = self.lv(
            "Кнопка «Сохранить основные настройки» применяет адрес, порт и секрет; запущенный прокси перезапускается автоматически. Остальные параметры находятся в «Дополнительных настройках». Общие настройки хранятся в %APPDATA%\\ZapretDeck\\tgproxy\\config.json; для официального клиента они копируются в его папку.",
            "The “Save basic settings” button applies the address, port and secret; the running proxy restarts automatically. Other options are under “Advanced settings”. Shared settings are stored in %APPDATA%\\ZapretDeck\\tgproxy\\config.json; for the official client they are copied into its folder.",
        );
        let t_engine = self.lv("Движок", "Engine");
        let e_native = self.lv(
            "Нативный движок (встроенный)",
            "Native engine (built-in)",
        );
        let e_official = self.lv(
            "Официальный клиент tg-ws-proxy",
            "Official tg-ws-proxy client",
        );
        let engine_details_hint = self.lv(
            "Нативный движок поддерживает пул WebSocket-соединений (DC → IP, SNI и fronting), HTTP/2 для медиа через CF Proxy, CF Proxy WebSocket fallback (список Flowseal или свои домены), Cloudflare Worker и прямое TCP-подключение к DC как резерв. Официальный клиент — отдельное приложение Flowseal с собственным значком в трее. При переключении запущенного движка активные соединения Telegram прерываются.",
            "The native engine supports a WebSocket pool (DC → IP, SNI and fronting), HTTP/2 for media through CF Proxy, CF Proxy WebSocket fallback (Flowseal list or custom domains), Cloudflare Worker and a direct TCP connection to the DC as fallback. The official client is a separate Flowseal application with its own tray icon. Switching a running engine interrupts active Telegram connections.",
        );
        let native_engine_note = self.lv(
            "Нативный движок на Rust встроен в ZapretDeck, не требует скачивания и поддерживает те же маршруты, что и официальный клиент. При переключении движка запущенный прокси перезапускается.",
            "The built-in native Rust engine needs no download and supports the same routes as the official client. Switching engines restarts a running proxy.",
        );
        let official_engine_note = self.lv(
            "Официальный клиент tg-ws-proxy (Flowseal, MIT) — отдельное приложение: ZapretDeck скачивает его в %APPDATA%\\ZapretDeck\\tgws, открывает и удаляет; запуск, настройки и обновления — в самом клиенте.",
            "The official tg-ws-proxy client (Flowseal, MIT) is a separate application: ZapretDeck downloads it into %APPDATA%\\ZapretDeck\\tgws, opens and removes it; launching, settings and updates are handled by the client itself.",
        );
        let module_missing_official = self.lv(
            "Официальный клиент tg-ws-proxy не установлен.",
            "The official tg-ws-proxy client is not installed.",
        );
        let official_installed_txt = self.lv(
            "Официальный клиент установлен",
            "Official client installed",
        );
        let download_hint = self.lv(
            "Загрузка с GitHub (Flowseal/tg-ws-proxy) · проверка SHA-256 · папка %APPDATA%\\ZapretDeck\\tgws.",
            "Download from GitHub (Flowseal/tg-ws-proxy) · SHA-256 check · folder %APPDATA%\\ZapretDeck\\tgws.",
        );
        let native_note = self.lv(
            "Нативный движок работает внутри ZapretDeck, обновляется вместе с приложением и не требует отдельного значка в трее или проверки целостности. Если Telegram уже настроен на другой прокси, откройте ссылку заново или импортируйте его настройки — секрет должен совпадать.",
            "The native engine runs inside ZapretDeck, updates together with the app and needs no separate tray icon or integrity check. If Telegram is already configured for another proxy, open the link again or import that proxy's settings — the secret must match.",
        );
        let t_advanced = self.lv("Дополнительные настройки", "Advanced settings");
        let advanced_hint = self.lv(
            "Маршрутизация Telegram (DC → IP, CF Proxy, HTTP/2, свои домены и Cloudflare Worker), буфер сокетов, размер пула WebSocket, журнал, тестовые DC и параметры TLS. Обычно менять их не требуется. Тумблеры применяются сразу, текстовые и числовые поля — кнопкой «Применить дополнительные».",
            "Telegram routing (DC → IP, CF Proxy, HTTP/2, custom domains and Cloudflare Worker), socket buffer, WebSocket pool size, log, test DCs and TLS options. Usually no changes are needed. Toggles apply immediately; text and numeric fields apply with “Apply advanced”.",
        );
        let advanced_apply_note = self.lv(
            "Применяет DC → IP, списки доменов, буфер, пул и журнал; запущенный прокси перезапускается автоматически.",
            "Applies DC → IP, domain lists, buffer, pool and log; the running proxy restarts automatically.",
        );
        let advanced_summary = self.lv(
            "Тумблеры применяются сразу при переключении; текстовые и числовые поля — кнопкой «Применить дополнительные».",
            "Toggles apply immediately; text and numeric fields apply with “Apply advanced”.",
        );
        let buffer_hint = self.lv(
            "Буфер — размер буферов сокетов WebSocket, KB. Пул — число прогретых WebSocket-соединений (0 — выключить; нативный движок использует не более 32). Журнал — максимальный размер подробного журнала официального клиента, MB; журнал Telegram-прокси в разделе «Журнал Telegram-прокси» ротируется отдельно (до 3 файлов по 2 MB).",
            "Buffer — WebSocket socket buffer size in KB. Pool — number of pre-warmed WebSocket connections (0 disables it; the native engine uses at most 32). Log — maximum size of the official client's detailed log in MB; the Telegram proxy log in the “Telegram proxy log” section rotates separately (up to 3 files of 2 MB each).",
        );
        let http2_dep_note = self.lv(
            "HTTP/2 не используется, пока выключен CF Proxy fallback.",
            "HTTP/2 is not used while CF Proxy fallback is off.",
        );
        let dirty_basic_note = self.lv(
            "Есть несохранённые изменения.",
            "There are unsaved changes.",
        );
        let dirty_advanced_note = self.lv(
            "Есть неприменённые изменения.",
            "There are unapplied changes.",
        );
        let basic_error_text = self.tg_basic_error.clone();
        let advanced_error_text = self.tg_advanced_error.clone();
        let official_module_heading = self.lv(
            "Официальный клиент tg-ws-proxy",
            "Official tg-ws-proxy client",
        );
        let t_addr_card = self.lv("Адрес и секрет", "Address and secret");

        let remove_note = self.lv(
            "Удаляет официальный клиент tg-ws-proxy, все его резервные версии, журнал и отчёт целостности из %APPDATA%\\ZapretDeck\\tgws. Общие настройки Telegram-прокси сохраняются для нативного движка. Если официальный клиент запущен, он будет остановлен. Файлы zapret не затрагиваются.",
            "Removes the official tg-ws-proxy client, all its backup versions, log and integrity report from %APPDATA%\\ZapretDeck\\tgws. Shared Telegram proxy settings are kept for the native engine. If the official client is running, it will be stopped. zapret files are not touched.",
        );

        self.nav_anchors.clear();
        self.nav_anchor(ui, "tgproxy_connection");
        draw_card(ui, &p, |ui| {
            draw_card_title(ui, &p, &t_conn);
            draw_muted(ui, &p, &t_desc);
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t_engine.as_str())
                        .font(font_semi(TEXT_CARD))
                        .color(p.text),
                );
                ui.add_space(6.0);
                if draw_hint(ui, &p, &engine_details_hint) {
                    hint_popup = Some(engine_details_hint.clone());
                }
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if draw_radio(ui, &p, engine == "native", &e_native) {
                    engine = "native".into();
                }
                ui.add_space(18.0);
                if draw_radio(ui, &p, engine == "official", &e_official) {
                    engine = "official".into();
                }
            });
            ui.add_space(6.0);
            if engine == "native" {
                draw_muted(ui, &p, &native_engine_note);
            } else {
                draw_muted(ui, &p, &official_engine_note);
            }
            if engine == "official" {
                draw_separator(ui, &p, 12.0, 12.0);
                if present {
                    ui.horizontal(|ui| {
                        let (r, _) =
                            ui.allocate_exact_size(egui::vec2(10.0, 18.0), egui::Sense::hover());
                        ui.painter().circle_filled(r.center(), 4.0, p.success);
                        ui.label(
                            RichText::new(official_installed_txt.as_str())
                                .font(font_reg(TEXT_BODY))
                                .color(p.text),
                        );
                        if let Some(info) = installed.as_ref() {
                            ui.add_space(4.0);
                            egui::Frame::none()
                                .fill(p.accent_soft)
                                .stroke(Stroke::new(1.0_f32, egui::Color32::from_rgba_unmultiplied(p.accent.r(), p.accent.g(), p.accent.b(), 90)))
                                .rounding(Rounding::same(5.0))
                                .inner_margin(Margin::symmetric(7.0, 1.5))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(format!("v{}", info.version))
                                            .font(font_semi(TEXT_CAPTION))
                                            .color(p.accent),
                                    );
                                });
                        }
                    });
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if draw_btn(
                            ui,
                            &p,
                            &b_open_official_module,
                            BtnKind::Primary,
                            true,
                        ) {
                            action = Some(Action::TgProxyOpenModule);
                        }
                        ui.add_space(10.0);
                        if draw_btn(ui, &p, &b_remove, BtnKind::Danger, !busy) {
                            action = Some(Action::TgProxyRemove);
                        }
                    });
                    ui.add_space(8.0);
                    draw_muted(ui, &p, &remove_note);
                } else {
                    ui.label(
                        RichText::new(module_missing_official.as_str())
                            .font(font_reg(TEXT_MUTED))
                            .color(p.warning),
                    );
                    ui.add_space(8.0);
                    if draw_btn(ui, &p, &b_download, BtnKind::Primary, !busy) {
                        action = Some(Action::TgProxyDownload);
                    }
                    ui.add_space(8.0);
                    draw_muted(ui, &p, &download_hint);
                }
            }
            if engine_native {
            draw_separator(ui, &p, 12.0, 12.0);
            if let Some(path) = &import_candidate {
                ui.add(
                    egui::Label::new(
                        RichText::new(note_import.as_str())
                            .size(TEXT_MUTED)
                            .color(p.text_secondary),
                    )
                    .wrap(),
                );
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(path.display().to_string())
                            .font(font_mono(TEXT_MONO_SMALL))
                            .color(p.text_secondary),
                    )
                    .wrap(),
                );
                ui.add_space(8.0);
                if draw_btn(ui, &p, &b_import, BtnKind::Normal, !busy) {
                    action = Some(Action::TgProxyImportConfig);
                }
            }
            ui.add_space(10.0);
                let kv_col = kv_column_width(
                    ui,
                    &p,
                    &[
                        (t_status.as_str(), None),
                        (t_version.as_str(), None),
                        (t_address.as_str(), None),
                        (t_secret.as_str(), None),
                    ],
                );
                draw_kv_col(
                    ui,
                    &p,
                    &t_status,
                    &status_txt,
                    kv_col,
                    true,
                    Some(status_color),
                    Some(status_color),
                    None,
                );
                ui.add_space(6.0);
                draw_kv_col(
                    ui,
                    &p,
                    &t_version,
                    &version_txt,
                    kv_col,
                    true,
                    None,
                    None,
                    None,
                );
                ui.add_space(6.0);
                draw_kv_col(
                    ui,
                    &p,
                    &t_address,
                    &addr_txt,
                    kv_col,
                    true,
                    None,
                    None,
                    None,
                );
                ui.add_space(6.0);
                draw_kv_col(
                    ui,
                    &p,
                    &t_secret,
                    &secret_txt,
                    kv_col,
                    true,
                    None,
                    None,
                    None,
                );
                if let Some((pid, path)) = &external_info {
                    ui.add_space(8.0);
                    egui::Frame::none()
                        .fill(p.surface_alt)
                        .stroke(Stroke::new(1.0_f32, p.warning))
                        .rounding(Rounding::same(8.0))
                        .inner_margin(Margin::same(10.0))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.add(
                                egui::Label::new(
                                    RichText::new(note_external.as_str())
                                        .size(TEXT_MUTED)
                                        .color(p.warning),
                                )
                                .wrap(),
                            );
                            ui.add_space(4.0);
                            if path.is_empty() {
                                draw_muted(ui, &p, &format!("PID {pid}"));
                            } else {
                                let short = shorten_middle(path, 54);
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    ui.label(
                                        RichText::new(format!("PID {pid}:"))
                                            .font(font_mono(TEXT_MONO_SMALL))
                                            .color(p.text_secondary),
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(short)
                                                .font(font_mono(TEXT_MONO_SMALL))
                                                .color(p.text_secondary),
                                        )
                                        .wrap(),
                                    )
                                    .on_hover_text(path);
                                });
                            }
                            ui.add_space(8.0);
                            if draw_btn(
                                ui,
                                &p,
                                &b_stop_external,
                                BtnKind::DangerOutline,
                                !busy,
                            ) {
                                action = Some(Action::TgProxyStopExternal);
                            }
                        });
                }
                if config_error {
                    ui.add_space(6.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(note_config_bad.as_str())
                                .size(TEXT_MUTED)
                                .color(p.warning),
                        )
                        .wrap(),
                    );
                }
                if handshake_warned {
                    ui.add_space(6.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(handshake_warning.as_str())
                                .size(TEXT_MUTED)
                                .color(p.warning),
                        )
                        .wrap(),
                    );
                }
                ui.add_space(12.0);
                let w3 = ((ui.available_width() - 16.0) / 3.0).max(90.0);
                ui.horizontal(|ui| {
                    if draw_btn_w(
                        ui,
                        &p,
                        &b_start,
                        BtnKind::Primary,
                        w3,
                        !busy && !running && !external_running,
                    ) {
                        action = Some(Action::TgProxyStart);
                    }
                    ui.add_space(8.0);
                    if draw_btn_w(
                        ui,
                        &p,
                        &b_stop,
                        BtnKind::Danger,
                        w3,
                        !busy && running,
                    ) {
                        action = Some(Action::TgProxyStop);
                    }
                    ui.add_space(8.0);
                    if draw_btn_w(ui, &p, &b_restart, BtnKind::Normal, w3, !busy && running) {
                        action = Some(Action::TgProxyRestart);
                    }
                });
                ui.add_space(8.0);
                let w2 = ((ui.available_width() - 8.0) / 2.0).max(120.0);
                ui.horizontal(|ui| {
                    if draw_btn_w(
                        ui,
                        &p,
                        &b_open_tg,
                        BtnKind::Normal,
                        w2,
                        !busy,
                    ) {
                        action = Some(Action::TgProxyOpenLink);
                    }
                    ui.add_space(8.0);
                    if draw_btn_w(
                        ui,
                        &p,
                        &b_copy_link,
                        BtnKind::Normal,
                        w2,
                        !busy,
                    ) {
                        action = Some(Action::TgProxyCopyLink);
                    }
                });
                ui.add_space(10.0);
                egui::Frame::none()
                    .fill(p.surface_alt)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .rounding(Rounding::same(8.0))
                    .inner_margin(Margin::symmetric(10.0, 7.0))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(
                            egui::Label::new(
                                RichText::new(link_row.as_str())
                                    .font(font_mono(TEXT_MONO_SMALL))
                                    .color(p.text),
                            )
                            .wrap(),
                        );
                    });
                ui.add_space(10.0);
                draw_muted(ui, &p, &native_note);
            }
            if busy {
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(14.0).color(p.accent));
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(busy_label.as_str())
                            .size(TEXT_MUTED)
                            .color(p.accent),
                    );
                });
            }
        });

        if engine_native {
        self.nav_anchor(ui, "tgproxy_settings");
        ui.add_space(12.0);
        draw_category(ui, &p, &t_settings);
            draw_card(ui, &p, |ui| {
                draw_card_title(ui, &p, &t_addr_card);
                centered_row(ui, 34.0, |ui| {
                    ui.label(
                        RichText::new(t_host.as_str())
                            .size(TEXT_BODY)
                            .color(p.text_secondary),
                    );
                    ui.add_space(8.0);
                    draw_input(ui, &p, &mut host, 190.0, "127.0.0.1");
                    ui.add_space(16.0);
                    ui.label(
                        RichText::new(t_port.as_str())
                            .size(TEXT_BODY)
                            .color(p.text_secondary),
                    );
                    ui.add_space(8.0);
                    draw_input(ui, &p, &mut port_s, 80.0, "1443");
                });
                ui.add_space(10.0);
                centered_row(ui, 34.0, |ui| {
                    ui.label(
                        RichText::new(t_secret.as_str())
                            .size(TEXT_BODY)
                            .color(p.text_secondary),
                    );
                    ui.add_space(8.0);
                    draw_input(ui, &p, &mut secret, 344.0, "32 hex");
                    ui.add_space(8.0);
                    if draw_btn(ui, &p, &b_regen, BtnKind::Normal, !busy) {
                        action = Some(Action::TgProxyRegenerateSecret);
                    }
                });
                ui.add_space(6.0);
                draw_muted(ui, &p, &t_secret_hint);
                ui.add_space(10.0);
                draw_separator(ui, &p, 14.0, 14.0);
                let w_full = (ui.available_width() - 2.0).max(120.0);
                if draw_btn_w(ui, &p, &b_save, BtnKind::Primary, w_full, !busy) {
                    action = Some(Action::TgProxySave);
                }
                if basic_dirty {
                    ui.add_space(6.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(dirty_basic_note.as_str())
                                .size(TEXT_MUTED)
                                .color(p.warning),
                        )
                        .wrap(),
                    );
                }
                if let Some(err) = &basic_error_text {
                    ui.add_space(6.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(err.as_str())
                                .size(TEXT_MUTED)
                                .color(p.error),
                        )
                        .wrap(),
                    );
                }
                ui.add_space(6.0);
                draw_muted(ui, &p, &t_save_note);
            });

            draw_card(ui, &p, |ui| {
                ui.horizontal(|ui| {
                    let _ = draw_toggle(ui, &p, &mut advanced_open, &t_advanced);
                    ui.add_space(4.0);
                    if draw_hint(ui, &p, &advanced_hint) {
                        hint_popup = Some(advanced_hint.clone());
                    }
                });
            if advanced_open {
                ui.add_space(10.0);
                draw_separator(ui, &p, 14.0, 14.0);
                draw_muted(ui, &p, &advanced_summary);
                ui.add_space(10.0);
                draw_card_title(ui, &p, &t_route);
                ui.label(
                    RichText::new(t_dc.as_str())
                        .size(TEXT_BODY)
                        .color(p.text_secondary),
                );
                ui.add_space(6.0);
                let w = (ui.available_width() - 4.0).max(200.0);
                draw_text_area(
                    ui,
                    &p,
                    &mut dc_ip,
                    w,
                    3,
                    "2:149.154.167.220",
                );
                ui.add_space(4.0);
                draw_muted(ui, &p, &t_dc_hint);
                draw_separator(ui, &p, 14.0, 14.0);
                ui.horizontal(|ui| {
                    let _ = draw_toggle(ui, &p, &mut cfproxy, &t_cfproxy);
                    ui.add_space(4.0);
                    if draw_hint(ui, &p, &cfproxy_hint) {
                        hint_popup = Some(cfproxy_hint.clone());
                    }
                    ui.add_space(18.0);
                    let _ = draw_toggle(ui, &p, &mut h2, &t_h2);
                    ui.add_space(4.0);
                    if draw_hint(ui, &p, &h2_hint) {
                        hint_popup = Some(h2_hint.clone());
                    }
                });
                if !cfproxy && h2 {
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(http2_dep_note.as_str())
                                .size(TEXT_MUTED)
                                .color(p.warning),
                        )
                        .wrap(),
                    );
                }
                draw_separator(ui, &p, 14.0, 14.0);
                ui.horizontal(|ui| {
                    let _ = draw_toggle(ui, &p, &mut user_enabled, &t_user_domains);
                    ui.add_space(4.0);
                    if draw_hint(ui, &p, &user_domains_hint) {
                        hint_popup = Some(user_domains_hint.clone());
                    }
                });
                if user_enabled {
                    ui.add_space(6.0);
                    let w = (ui.available_width() - 4.0).max(200.0);
                    draw_text_area(
                        ui,
                        &p,
                        &mut user_domains,
                        w,
                        2,
                        "example.com",
                    );
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let _ = draw_toggle(ui, &p, &mut worker_enabled, &t_worker_domains);
                    ui.add_space(4.0);
                    if draw_hint(ui, &p, &worker_domains_hint) {
                        hint_popup = Some(worker_domains_hint.clone());
                    }
                });
                if worker_enabled {
                    ui.add_space(6.0);
                    let w = (ui.available_width() - 4.0).max(200.0);
                    draw_text_area(
                        ui,
                        &p,
                        &mut worker_domains,
                        w,
                        2,
                        "worker.example.com",
                    );
                }
                draw_separator(ui, &p, 14.0, 14.0);
                draw_card_title(ui, &p, &t_extra);
                centered_row(ui, 34.0, |ui| {
                    ui.label(
                        RichText::new(t_buf.as_str())
                            .size(TEXT_BODY)
                            .color(p.text_secondary),
                    );
                    ui.add_space(8.0);
                    draw_input(ui, &p, &mut buf_kb, 80.0, "256");
                    ui.add_space(16.0);
                    ui.label(
                        RichText::new(t_pool.as_str())
                            .size(TEXT_BODY)
                            .color(p.text_secondary),
                    );
                    ui.add_space(8.0);
                    draw_input(ui, &p, &mut pool_size, 70.0, "4");
                    ui.add_space(16.0);
                    ui.label(
                        RichText::new(t_log_mb.as_str())
                            .size(TEXT_BODY)
                            .color(p.text_secondary),
                    );
                    ui.add_space(8.0);
                    draw_input(ui, &p, &mut log_max_mb, 70.0, "5");
                });
                ui.add_space(4.0);
                draw_muted(ui, &p, &buffer_hint);
                ui.add_space(10.0);
                draw_separator(ui, &p, 12.0, 12.0);
                ui.horizontal(|ui| {
                    let _ = draw_toggle(ui, &p, &mut force_test_dc, &t_force_test_dc);
                    ui.add_space(4.0);
                    if draw_hint(ui, &p, &force_test_dc_hint) {
                        hint_popup = Some(force_test_dc_hint.clone());
                    }
                    ui.add_space(16.0);
                    let _ = draw_toggle(ui, &p, &mut verbose, &t_verbose);
                    ui.add_space(4.0);
                    if draw_hint(ui, &p, &verbose_hint) {
                        hint_popup = Some(verbose_hint.clone());
                    }
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let _ = draw_toggle(ui, &p, &mut no_secure, &t_no_secure);
                    ui.add_space(4.0);
                    if draw_hint(ui, &p, &no_secure_hint) {
                        hint_popup = Some(no_secure_hint.clone());
                    }
                });
                draw_separator(ui, &p, 14.0, 14.0);
                let w_full = (ui.available_width() - 2.0).max(120.0);
                if draw_btn_w(ui, &p, &b_apply_advanced, BtnKind::Primary, w_full, !busy) {
                    action = Some(Action::TgProxyApplyAdvanced);
                }
                if advanced_dirty {
                    ui.add_space(6.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(dirty_advanced_note.as_str())
                                .size(TEXT_MUTED)
                                .color(p.warning),
                        )
                        .wrap(),
                    );
                }
                if let Some(err) = &advanced_error_text {
                    ui.add_space(6.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(err.as_str())
                                .size(TEXT_MUTED)
                                .color(p.error),
                        )
                        .wrap(),
                    );
                }
                ui.add_space(6.0);
                draw_muted(ui, &p, &advanced_apply_note);
            }
            });

        let t_log_cat = self.lv("Журнал Telegram-прокси", "Telegram proxy log");
        self.nav_anchor(ui, "tgproxy_log");
        ui.add_space(12.0);
        draw_category(ui, &p, &t_log_cat);
        draw_card(ui, &p, |ui| {
            self.tgproxy_log_section(ui, &p, &mut hint_popup, &mut action);
        });

        if present {
            self.nav_anchor(ui, "tgproxy_integrity");
            ui.add_space(12.0);
            draw_category(ui, &p, &t_integrity_upd);
            draw_card(ui, &p, |ui| {
                draw_card_title(ui, &p, &official_module_heading);
                ui.horizontal(|ui| {
                    let (r, _) =
                        ui.allocate_exact_size(egui::vec2(10.0, 18.0), egui::Sense::hover());
                    ui.painter().circle_filled(r.center(), 4.0, p.success);
                    ui.label(
                        RichText::new(official_installed_txt.as_str())
                            .font(font_reg(TEXT_BODY))
                            .color(p.text),
                    );
                    if let Some(info) = installed.as_ref() {
                        ui.add_space(4.0);
                        egui::Frame::none()
                            .fill(p.accent_soft)
                            .stroke(Stroke::new(1.0_f32, egui::Color32::from_rgba_unmultiplied(p.accent.r(), p.accent.g(), p.accent.b(), 90)))
                            .rounding(Rounding::same(5.0))
                            .inner_margin(Margin::symmetric(7.0, 1.5))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(format!("v{}", info.version))
                                        .font(font_semi(TEXT_CAPTION))
                                        .color(p.accent),
                                );
                            });
                    }
                });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if draw_btn(ui, &p, &b_open_official_module, BtnKind::Primary, true) {
                        action = Some(Action::TgProxyOpenModule);
                    }
                    ui.add_space(10.0);
                    if draw_btn(ui, &p, &b_remove, BtnKind::Danger, !busy) {
                        action = Some(Action::TgProxyRemove);
                    }
                });
                ui.add_space(8.0);
                draw_muted(ui, &p, &remove_note);
            });
        }
        }
        self.tg_host = host;
        self.tg_port = port_s;
        self.tg_secret = secret;
        self.tg_dc_ip = dc_ip;
        self.tg_cfproxy = cfproxy;
        self.tg_h2 = h2;
        self.tg_user_enabled = user_enabled;
        self.tg_user_domains = user_domains;
        self.tg_worker_enabled = worker_enabled;
        self.tg_worker_domains = worker_domains;
        self.tg_buf_kb = buf_kb;
        self.tg_pool_size = pool_size;
        self.tg_log_max_mb = log_max_mb;
        self.tg_force_test_dc = force_test_dc;
        self.tg_no_secure = no_secure;
        self.tg_verbose = verbose;
        self.tg_advanced_open = advanced_open;

        // Advanced switches apply immediately (like toggles in the main
        // zapret settings) and restart a running proxy. Text/numeric advanced
        // fields are applied only by the "Apply" button inside the block.
        let toggles_changed = self.tg_cfproxy != saved_cfg.cfproxy
            || self.tg_h2 != saved_cfg.h2
            || self.tg_user_enabled != saved_cfg.cfproxy_user_domain_enabled
            || self.tg_worker_enabled != saved_cfg.cfproxy_worker_enabled
            || self.tg_force_test_dc != saved_cfg.force_test_dc
            || self.tg_no_secure != saved_cfg.no_secure
            || self.tg_verbose != saved_cfg.verbose;
        if toggles_changed {
            if self.shared.tgproxy_busy.load(Ordering::SeqCst) {
                // Revert visual state while another operation is running.
                self.tg_cfproxy = saved_cfg.cfproxy;
                self.tg_h2 = saved_cfg.h2;
                self.tg_user_enabled = saved_cfg.cfproxy_user_domain_enabled;
                self.tg_worker_enabled = saved_cfg.cfproxy_worker_enabled;
                self.tg_force_test_dc = saved_cfg.force_test_dc;
                self.tg_no_secure = saved_cfg.no_secure;
                self.tg_verbose = saved_cfg.verbose;
                self.notify(
                    NoticeKind::Warning,
                    self.lv(
                        "Дождитесь завершения текущей операции с tg-ws-proxy.",
                        "Wait for the current tg-ws-proxy operation to finish.",
                    ),
                );
            } else {
                let lang = self.settings.lang.clone();
                let mut values = tgproxy::load_config_values(&lang).0;
                values.cfproxy = self.tg_cfproxy;
                values.h2 = self.tg_h2;
                values.cfproxy_user_domain_enabled = self.tg_user_enabled;
                values.cfproxy_worker_enabled = self.tg_worker_enabled;
                values.force_test_dc = self.tg_force_test_dc;
                values.no_secure = self.tg_no_secure;
                values.verbose = self.tg_verbose;
                if !self.tgproxy_save_values(
                    values,
                    "Дополнительные настройки применены.",
                    "Advanced settings applied.",
                ) {
                    // Keep the form consistent with the saved config if the
                    // write failed.
                    self.tg_cfproxy = saved_cfg.cfproxy;
                    self.tg_h2 = saved_cfg.h2;
                    self.tg_user_enabled = saved_cfg.cfproxy_user_domain_enabled;
                    self.tg_worker_enabled = saved_cfg.cfproxy_worker_enabled;
                    self.tg_force_test_dc = saved_cfg.force_test_dc;
                    self.tg_no_secure = saved_cfg.no_secure;
                    self.tg_verbose = saved_cfg.verbose;
                }
            }
        }

        if engine != self.settings.tgproxy_engine {
            self.tgproxy_apply_engine(engine);
        }

        if let Some(body) = hint_popup.take() {
            self.modal = Some(Modal {
                title: self.lv("Подсказка", "Hint"),
                body,
                cmds: vec![(self.lv("Закрыть", "Close"), ModalCmd::Close)],
            });
        }
        if let Some(a) = action {
            self.apply_action(a);
        }
    }
}
