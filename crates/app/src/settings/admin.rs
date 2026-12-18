//! Ajustes › an Exchange account › Administração do Exchange: where the account's organization is reached for the
//! Administração screen. Detectar reads the domain controller's certificate first; one the system does not trust is
//! shown by its SHA-256 and used only once it is trusted here, pinned from then on. Detectar then finds the domain
//! and the Exchange server with the account's own login, and Salvar keeps what the fields say.

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, ClickEvent, Context, Entity, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, rgb, rgba,
};

use super::{SettingsEvent, SettingsView, Tone, line, note, text_of};
use crate::look;
use crate::organization::{AdminConfig, Certificate};
use crate::source::Failure;

/// What the page shows and is doing.
pub(super) struct AdminPage {
    controller: Entity<InputState>,
    domain: Entity<InputState>,
    exchange: Entity<InputState>,
    endpoint: Entity<InputState>,
    /// The settings found or kept: the fields change only what they show.
    config: AdminConfig,
    /// Whether the account's administration is kept on.
    kept: bool,
    /// A certificate the system does not trust, waiting for "Confiar e detectar".
    untrusted: Option<Certificate>,
    busy: bool,
    note: Option<(String, Tone)>,
}

impl AdminPage {
    pub(super) fn new(window: &mut Window, cx: &mut Context<SettingsView>) -> Self {
        let field = |hint: &'static str, window: &mut Window, cx: &mut Context<SettingsView>| {
            cx.new(|cx| InputState::new(window, cx).placeholder(hint))
        };
        Self {
            controller: field("dc01.empresa.local ou 10.0.0.10", window, cx),
            domain: field("empresa.local", window, cx),
            exchange: field("mail01.empresa.local", window, cx),
            endpoint: field("http://mail01.empresa.local/PowerShell/", window, cx),
            config: AdminConfig::default(),
            kept: false,
            untrusted: None,
            busy: false,
            note: None,
        }
    }
}

fn set(input: &Entity<InputState>, value: &str, window: &mut Window, cx: &mut Context<SettingsView>) {
    let value = value.to_owned();
    input.update(cx, |input, cx| input.set_value(value, window, cx));
}

fn read(input: &Entity<InputState>, cx: &gpui_kit::App) -> String {
    input.read(cx).value().trim().to_owned()
}

impl SettingsView {
    /// Fills the page with the account's kept settings.
    pub(super) fn load_admin(&mut self, account: i64, window: &mut Window, cx: &mut Context<Self>) {
        let kept = self.organizations.config(account);
        self.admin.kept = kept.is_some();
        self.admin.untrusted = None;
        self.admin.note = None;
        self.fill_admin(kept.unwrap_or_default(), window, cx);
    }

    fn fill_admin(&mut self, config: AdminConfig, window: &mut Window, cx: &mut Context<Self>) {
        let page = &self.admin;
        let controller = if config.controller_name.is_empty() {
            config.controller.clone()
        } else {
            config.controller_name.clone()
        };
        set(&page.controller, &controller, window, cx);
        set(&page.domain, &config.domain, window, cx);
        set(&page.exchange, &config.exchange, window, cx);
        set(&page.endpoint, &config.endpoint, window, cx);
        self.admin.config = config;
    }

    /// The settings the fields make.
    fn admin_config(&self, cx: &gpui_kit::App) -> AdminConfig {
        let page = &self.admin;
        let typed = read(&page.controller, cx);
        let mut config = page.config.clone();
        if typed != config.controller && typed != config.controller_name {
            config.controller = typed;
            config.controller_name.clear();
        }
        config.domain = read(&page.domain, cx);
        config.exchange = read(&page.exchange, cx);
        config.endpoint = read(&page.endpoint, cx);
        if config.base.is_empty() && !config.domain.is_empty() {
            config.base = config
                .domain
                .split('.')
                .map(|part| format!("DC={part}"))
                .collect::<Vec<_>>()
                .join(",");
        }
        config
    }

    /// Detectar: the controller's certificate first, then the organization behind it.
    fn detect_admin(&mut self, account: i64, window: &mut Window, cx: &mut Context<Self>) {
        let controller = read(&self.admin.controller, cx);
        if controller.is_empty() {
            self.admin.note = Some(("Digite o endereço do controlador de domínio.".into(), Tone::Bad));
            cx.notify();
            return;
        }
        self.admin.busy = true;
        self.admin.untrusted = None;
        self.admin.note = Some(("Lendo o certificado do controlador…".into(), Tone::Wait));
        let organizations = self.organizations.clone();
        cx.spawn_in(window, async move |this, cx| {
            let read = cx
                .background_spawn(async move { organizations.certificate(&controller) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match read {
                Ok(certificate) if certificate.trusted => this.find_admin(account, String::new(), window, cx),
                Ok(certificate) => {
                    this.admin.busy = false;
                    this.admin.note = Some((
                        "O sistema não conhece quem assinou o certificado do controlador. Confira a impressão \
                         digital com a do servidor antes de confiar."
                            .into(),
                        Tone::Wait,
                    ));
                    this.admin.untrusted = Some(certificate);
                    cx.notify();
                }
                Err(error) => {
                    this.admin.busy = false;
                    this.admin.note = Some((error, Tone::Bad));
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Finds the organization behind the controller, its certificate pinned to `pin` (empty: the system's trust).
    fn find_admin(&mut self, account: i64, pin: String, window: &mut Window, cx: &mut Context<Self>) {
        let controller = read(&self.admin.controller, cx);
        self.admin.busy = true;
        self.admin.untrusted = None;
        self.admin.note = Some(("Procurando o domínio e o Exchange…".into(), Tone::Wait));
        let organizations = self.organizations.clone();
        cx.spawn_in(window, async move |this, cx| {
            let found = cx
                .background_spawn(async move { organizations.detect(account, &controller, &pin) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.admin.busy = false;
                match found {
                    Ok(config) => {
                        this.admin.note = Some((
                            format!(
                                "Encontrei o domínio {} e o Exchange {}. Confira e salve.",
                                config.domain, config.exchange
                            ),
                            Tone::Good,
                        ));
                        this.fill_admin(config, window, cx);
                    }
                    Err(error) => this.admin.note = Some((error, Tone::Bad)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn trust_admin(&mut self, account: i64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(certificate) = self.admin.untrusted.take() {
            self.find_admin(account, certificate.sha256, window, cx);
        }
    }

    /// Salvar: keeps the settings and shows the rail's Administração.
    fn save_admin(&mut self, account: i64, cx: &mut Context<Self>) {
        let config = self.admin_config(cx);
        if !config.ready() {
            self.admin.note = Some((
                "Preencha o controlador, o domínio, o servidor e o endereço do PowerShell, ou use Detectar.".into(),
                Tone::Bad,
            ));
            cx.notify();
            return;
        }
        self.admin_call(
            "Salvando…",
            move |organizations| organizations.save_config(account, Some(&config)),
            |this, cx| {
                this.admin.kept = true;
                this.admin.note = Some((
                    "Salvo. A Administração aparece na barra da esquerda.".into(),
                    Tone::Good,
                ));
                cx.emit(SettingsEvent::Accounts);
            },
            cx,
        );
    }

    /// Testar conexão: whether the directory and Exchange answer with the fields' settings.
    fn test_admin(&mut self, account: i64, cx: &mut Context<Self>) {
        let config = self.admin_config(cx);
        self.admin_call(
            "Testando o AD e o Exchange…",
            move |organizations| organizations.test(account, &config),
            |this, _| {
                this.admin.note = Some(("O AD e o Exchange responderam.".into(), Tone::Good));
            },
            cx,
        );
    }

    /// Desativar: forgets the settings and hides the rail's Administração.
    fn turn_off_admin(&mut self, account: i64, cx: &mut Context<Self>) {
        self.admin_call(
            "Desativando…",
            move |organizations| organizations.save_config(account, None),
            |this, cx| {
                this.admin.kept = false;
                this.admin.note = Some(("Administração desativada nesta conta.".into(), Tone::Good));
                cx.emit(SettingsEvent::Accounts);
            },
            cx,
        );
    }

    fn admin_call(
        &mut self,
        waiting: &str,
        work: impl FnOnce(&dyn crate::organization::Organizations) -> Result<(), Failure> + Send + 'static,
        done: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.admin.busy {
            return;
        }
        self.admin.busy = true;
        self.admin.note = Some((waiting.to_owned(), Tone::Wait));
        let organizations = self.organizations.clone();
        cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(async move { work(organizations.as_ref()) }).await;
            let _ = this.update(cx, |this, cx| {
                this.admin.busy = false;
                match result {
                    Ok(()) => done(this, cx),
                    Err(error) => this.admin.note = Some((error, Tone::Bad)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn admin_page(&self, account: i64, cx: &mut Context<Self>) -> AnyElement {
        let page = &self.admin;
        let untrusted = page.untrusted.clone();
        div()
            .flex()
            .flex_col()
            .child(div().pb(px(12.)).text_size(px(13.)).text_color(rgb(look::LABEL)).child(
                "Administra as caixas, os grupos e os contatos do Exchange e as contas do AD da organização \
                         desta conta, com o login dela. A conta precisa ser administradora do Exchange e do domínio.",
            ))
            .child(line(
                "Controlador de domínio:",
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .child(look::field(&page.controller, "admin-settings-controller")),
                    )
                    .child(look::plain_button("admin-settings-detect", "Detectar").on_click(
                        cx.listener(move |this, _: &ClickEvent, window, cx| this.detect_admin(account, window, cx)),
                    )),
            ))
            .when_some(untrusted, |page, certificate| {
                page.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .ml(px(224.))
                        .my(px(6.))
                        .p(px(12.))
                        .rounded(px(10.))
                        .bg(rgba(0xf9731614))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .child("Impressão digital SHA-256 do certificado:"),
                        )
                        .child(
                            div()
                                .font_family(look::MONO)
                                .text_size(px(11.5))
                                .child(text_of("admin-settings-fingerprint", certificate.sha256)),
                        )
                        .child(div().flex().child(
                            look::accent_button("admin-settings-trust", "Confiar e detectar").on_click(cx.listener(
                                move |this, _: &ClickEvent, window, cx| this.trust_admin(account, window, cx),
                            )),
                        )),
                )
            })
            .child(line("Domínio:", look::field(&page.domain, "admin-settings-domain")))
            .child(line(
                "Servidor Exchange:",
                look::field(&page.exchange, "admin-settings-exchange"),
            ))
            .child(line(
                "PowerShell remoto:",
                look::field(&page.endpoint, "admin-settings-endpoint"),
            ))
            .when(!page.config.pin.is_empty(), |p| {
                p.child(line(
                    "Certificado fixado:",
                    div()
                        .font_family(look::MONO)
                        .text_size(px(11.5))
                        .text_color(rgb(look::LABEL))
                        .child(text_of("admin-settings-pin", page.config.pin.clone())),
                ))
            })
            .child(
                super::buttons()
                    .child(
                        look::accent_button("admin-settings-save", "Salvar")
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.save_admin(account, cx))),
                    )
                    .child(
                        look::plain_button("admin-settings-test", "Testar conexão")
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.test_admin(account, cx))),
                    )
                    .when(page.kept, |b| {
                        b.child(
                            look::plain_button("admin-settings-off", "Desativar").on_click(
                                cx.listener(move |this, _: &ClickEvent, _, cx| this.turn_off_admin(account, cx)),
                            ),
                        )
                    }),
            )
            .when_some(page.note.clone(), |p, (text, tone)| {
                p.child(note("admin-settings-note", text, tone, 224.))
            })
            .into_any_element()
    }
}
