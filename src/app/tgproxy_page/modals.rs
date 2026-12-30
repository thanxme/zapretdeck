use super::*;

impl App {
    pub(in crate::app) fn tgproxy_module_launch_blocked_reason(&self) -> Option<String> {
        if self.shared.tgproxy_busy.load(Ordering::SeqCst) {
            return Some(self.lv(
                "Дождитесь завершения операции с tg-ws-proxy.",
                "Wait for the current tg-ws-proxy operation to finish.",
            ));
        }
        if self.tgproxy_native_is_running() {
            return Some(self.lv(
                "Нативный движок сейчас запущен и использует порт. Остановите прокси перед запуском официального клиента.",
                "The native engine is running and using the port. Stop the proxy before launching the official client.",
            ));
        }
        match tgproxy::status() {
            tgproxy::ProcessStatus::Running { pid } => Some(self.lv(
                &format!("Официальный клиент уже запущен (PID {pid})."),
                &format!("The official client is already running (PID {pid})."),
            )),
            tgproxy::ProcessStatus::ExternalRunning { pid, .. } => Some(self.lv(
                &format!(
                    "Запущен другой экземпляр TgWsProxy (PID {pid}). Остановите его перед запуском официального клиента."
                ),
                &format!(
                    "Another TgWsProxy instance is running (PID {pid}). Stop it before launching the official client."
                ),
            )),
            tgproxy::ProcessStatus::Stopped => None,
        }
    }

    pub(in crate::app) fn open_tgproxy_module_modal(&mut self) {
        if !tgproxy::is_installed() {
            self.notify(
                NoticeKind::Info,
                self.lv(
                    "Официальный клиент tg-ws-proxy не установлен.",
                    "The official tg-ws-proxy client is not installed.",
                ),
            );
            return;
        }
        let ru = self.settings.lang == "ru";
        let exe = tgproxy::exe_path();
        let version = tgproxy::installed_info()
            .map(|i| format!("v{}", i.version))
            .unwrap_or_else(|| if ru { "неизвестна".to_string() } else { "unknown".to_string() });
        let blocked = self.tgproxy_module_launch_blocked_reason();
        let mut body = if ru {
            format!(
                "Официальный клиент tg-ws-proxy\nВерсия: {version}\nПуть: {}\n\n«Запустить» откроет официальный клиент в отдельном окне консоли из его папки %APPDATA%\\ZapretDeck\\tgws. «Показать файл» откроет папку клиента в проводнике и выделит exe.",
                exe.display()
            )
        } else {
            format!(
                "Official tg-ws-proxy client\nVersion: {version}\nPath: {}\n\n“Launch” opens the official client in a separate console window from its folder %APPDATA%\\ZapretDeck\\tgws. “Show file” opens the client folder in Explorer and selects the exe.",
                exe.display()
            )
        };
        if let Some(reason) = &blocked {
            body.push_str("\n\n");
            body.push_str(if ru {
                "Запуск сейчас недоступен: "
            } else {
                "Launch is currently unavailable: "
            });
            body.push_str(reason);
        }
        let mut cmds: Vec<(String, ModalCmd)> = Vec::new();
        if blocked.is_none() {
            cmds.push((
                self.lv("Запустить", "Launch").to_string(),
                ModalCmd::TgProxyLaunchModule,
            ));
        }
        cmds.push((
            self.lv("Показать файл", "Show file").to_string(),
            ModalCmd::TgProxyShowModuleFile,
        ));
        cmds.push((
            self.lv("Отмена", "Cancel").to_string(),
            ModalCmd::Close,
        ));
        self.modal = Some(Modal {
            title: self
                .lv("Официальный клиент tg-ws-proxy", "Official tg-ws-proxy client")
                .to_string(),
            body,
            cmds,
        });
    }

    pub(in crate::app) fn launch_tgproxy_official_module(&mut self) {
        if let Some(reason) = self.tgproxy_module_launch_blocked_reason() {
            self.notify(NoticeKind::Warning, reason);
            return;
        }
        let exe = tgproxy::exe_path();
        if !exe.is_file() {
            self.notify(
                NoticeKind::Warning,
                self.lv(
                    "Официальный клиент tg-ws-proxy не установлен.",
                    "The official tg-ws-proxy client is not installed.",
                ),
            );
            return;
        }
        const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
        match std::process::Command::new(&exe)
            .current_dir(tgproxy::component_dir())
            .creation_flags(CREATE_NEW_CONSOLE)
            .spawn()
        {
            Ok(_) => {
                self.push_tg_log("[TG] Official tg-ws-proxy client opened in a separate window.");
                self.notify(
                    NoticeKind::Success,
                    self.lv(
                        "Официальный клиент tg-ws-proxy открыт в отдельном окне.",
                        "The official tg-ws-proxy client has been opened in a separate window.",
                    ),
                );
            }
            Err(e) => {
                self.notify(
                    NoticeKind::Error,
                    self.lv(
                        &format!("Не удалось открыть официальный клиент: {e}"),
                        &format!("Could not open the official client: {e}"),
                    ),
                );
            }
        }
    }

}
