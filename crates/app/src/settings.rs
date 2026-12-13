//! Settings, laid out as Thunderbird's: General, then the account with its pages (the account's own, Server
//! settings, Composition & Addressing), each field with Thunderbird's pt-BR label and default. A setting applies as
//! it changes; the server's address, user and password are signed in with before "Salvar" writes them.
//!
//! A Google account is added as Thunderbird adds one ("Adicionar conta de email"): the name and address, the
//! settings found for Gmail, then Google's sign-in in the browser. Its server page shows what it connects to and
//! removes it.

use std::sync::Arc;

use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::radio::Radio;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, ClickEvent, Context, Entity, EventEmitter, FontWeight, InteractiveElement as _,
    IntoElement, KeyBinding, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, TestSupportExt as _, Window, actions, div, px, rgb, rgba,
};

use pmail_google::{gmail, send};

use crate::icons::icon;
use crate::look;
use crate::prefs::Prefs;
use crate::source::{Accounts, Mailbox, ServerForm};

actions!(settings, [CloseSettings]);

pub fn bind_keys(cx: &mut gpui_kit::App) {
    cx.bind_keys([KeyBinding::new("escape", CloseSettings, Some("Settings"))]);
}

/// A page of the settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    General,
    Account,
    Server,
    Composition,
    /// "Adicionar conta de email".
    AddAccount,
    /// The Google account's server settings.
    Google,
}

/// Where adding an account stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Adding {
    /// The name and address are typed.
    Typing,
    /// Gmail's settings were found for the address.
    Found,
    /// Google's sign-in is open in the browser.
    Waiting,
}

pub enum SettingsEvent {
    /// A setting changed: the window applies and keeps it.
    Changed(Prefs),
    /// The server settings were saved: the account they open.
    Saved(Arc<dyn Mailbox>),
    Close,
}

impl EventEmitter<SettingsEvent> for SettingsView {}

pub struct SettingsView {
    pane: Pane,
    prefs: Prefs,
    /// The account as the sidebar names it.
    account: String,
    accounts: Arc<dyn Accounts>,
    name: Entity<InputState>,
    full_name: Entity<InputState>,
    email: Entity<InputState>,
    signature: Entity<TextareaState>,
    url: Entity<InputState>,
    user: Entity<InputState>,
    password: Entity<InputState>,
    minutes: Entity<InputState>,
    read_seconds: Entity<InputState>,
    /// A sign-in is under way.
    busy: bool,
    /// What the last sign-in said, and whether it went through.
    note: Option<(String, bool)>,
    /// The Google account kept, by its address.
    google: Option<String>,
    add_name: Entity<InputState>,
    add_email: Entity<InputState>,
    adding: Adding,
    /// What adding the account last said, and whether it went well.
    add_note: Option<(String, bool)>,
    /// Stops the Google sign-in under way.
    cancel: Option<Box<dyn Fn() + Send + Sync>>,
    focus: gpui_kit::FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl SettingsView {
    pub fn new(
        pane: Pane,
        prefs: Prefs,
        account: String,
        accounts: Arc<dyn Accounts>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let field = |value: &str, placeholder: &str, window: &mut Window, cx: &mut Context<Self>| {
            let (value, placeholder) = (value.to_owned(), placeholder.to_owned());
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(value)
            })
        };
        let name = field(&prefs.name, &prefs.email, window, cx);
        let full_name = field(&prefs.full_name, "", window, cx);
        let email = field(&prefs.email, "", window, cx);
        let signature = cx.new(|cx| TextareaState::new(window, cx).default_value(prefs.signature.clone()));
        let url = field("", "https://mail.empresa.com/EWS/Exchange.asmx", window, cx);
        let user = field("", "DOMÍNIO\\usuário ou usuario@empresa.com", window, cx);
        let password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let minutes = field(&prefs.minutes.to_string(), "", window, cx);
        let read_seconds = field(&prefs.read_seconds.to_string(), "", window, cx);
        let add_name = field(&prefs.full_name, "Seu nome, como os outros o verão", window, cx);
        let add_email = field("", "seu.nome@gmail.com", window, cx);
        let text = |this: &mut Self, f: fn(&mut Prefs, String), input: &Entity<InputState>, cx: &mut Context<Self>| {
            let value = input.read(cx).value().to_string();
            this.change(|p| f(p, value), cx);
        };
        let subscriptions = vec![
            cx.subscribe(&name, move |this, input, _: &InputEvent, cx| {
                text(this, |p, v| p.name = v, &input, cx);
            }),
            cx.subscribe(&full_name, move |this, input, _: &InputEvent, cx| {
                text(this, |p, v| p.full_name = v, &input, cx);
            }),
            cx.subscribe(&email, move |this, input, _: &InputEvent, cx| {
                text(this, |p, v| p.email = v, &input, cx);
            }),
            cx.subscribe(&signature, |this, input, _: &InputEvent, cx| {
                let value = input.read(cx).value().to_string();
                this.change(|p| p.signature = value, cx);
            }),
            cx.subscribe(&minutes, move |this, input, _: &InputEvent, cx| {
                text(this, |p, v| p.minutes = whole(&v).unwrap_or(p.minutes), &input, cx);
            }),
            cx.subscribe(&read_seconds, move |this, input, _: &InputEvent, cx| {
                text(
                    this,
                    |p, v| p.read_seconds = whole(&v).unwrap_or(p.read_seconds),
                    &input,
                    cx,
                );
            }),
        ];
        let mut this = Self {
            pane,
            prefs,
            account,
            accounts,
            name,
            full_name,
            email,
            signature,
            url,
            user,
            password,
            minutes,
            read_seconds,
            busy: false,
            note: None,
            google: None,
            add_name,
            add_email,
            adding: Adding::Typing,
            add_note: None,
            cancel: None,
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        };
        this.load_server(window, cx);
        this
    }

    #[must_use]
    pub fn focus_handle(&self) -> &gpui_kit::FocusHandle {
        &self.focus
    }

    /// Fills the server settings from the saved account, off the UI thread: reading the user may run its secrets
    /// command.
    fn load_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let accounts = self.accounts.clone();
        cx.spawn_in(window, async move |this, cx| {
            let (shown, google) = cx
                .background_spawn(async move { (accounts.shown(), accounts.google()) })
                .await;
            this.update_in(cx, |this, window, cx| {
                this.google = google;
                this.url.update(cx, |f, cx| f.set_value(shown.url, window, cx));
                this.user.update(cx, |f, cx| f.set_value(shown.user, window, cx));
                if shown.has_password {
                    this.password
                        .update(cx, |f, cx| f.set_placeholder("••••••••", window, cx));
                }
            })
        })
        .detach();
    }

    fn change(&mut self, edit: impl FnOnce(&mut Prefs), cx: &mut Context<Self>) {
        let before = self.prefs.clone();
        edit(&mut self.prefs);
        if self.prefs != before {
            cx.emit(SettingsEvent::Changed(self.prefs.clone()));
            cx.notify();
        }
    }

    fn form(&self, cx: &gpui_kit::App) -> ServerForm {
        ServerForm {
            url: self.url.read(cx).value().to_string(),
            user: self.user.read(cx).value().to_string(),
            password: self.password.read(cx).value().to_string(),
        }
    }

    /// Signs in with the form, and with `save` writes it and opens the account.
    fn sign_in(&mut self, save: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.note = None;
        let (accounts, form) = (self.accounts.clone(), self.form(cx));
        cx.spawn_in(window, async move |this, cx| {
            let done = cx
                .background_spawn(async move {
                    if save {
                        accounts.save(&form).map(Some)
                    } else {
                        accounts.check(&form).map(|()| None)
                    }
                })
                .await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match done {
                    Ok(Some(mailbox)) => {
                        this.password.update(cx, |f, cx| {
                            f.set_value("", window, cx);
                            f.set_placeholder("••••••••", window, cx);
                        });
                        this.note = Some(("Conta salva.".into(), true));
                        cx.emit(SettingsEvent::Saved(mailbox));
                    }
                    Ok(None) => {
                        this.note = Some(("Conectado: o servidor aceitou o usuário e a senha.".into(), true));
                    }
                    Err(error) => this.note = Some((error, false)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    /// "Continuar": finds the settings for the address typed, as Thunderbird looks them up by its domain.
    fn find_settings(&mut self, cx: &mut Context<Self>) {
        let address = self.add_email.read(cx).value().trim().to_owned();
        self.add_note = None;
        let domain = address
            .rsplit_once('@')
            .filter(|(user, _)| !user.is_empty())
            .map(|(_, domain)| domain.to_ascii_lowercase());
        match domain {
            // One Google account is kept: another would take its place and leave its token behind.
            Some(domain)
                if is_google(&domain)
                    && let Some(kept) = self.google.as_ref().filter(|kept| !kept.eq_ignore_ascii_case(&address)) =>
            {
                self.add_note = Some((
                    format!(
                        "O PMail guarda uma conta Google por vez. Remova {kept} em Contas antes de adicionar outra."
                    ),
                    false,
                ));
            }
            Some(domain) if is_google(&domain) => self.adding = Adding::Found,
            Some(domain) if !domain.is_empty() => {
                self.add_note = Some((
                    format!(
                        "O PMail não encontrou a configuração de {domain}. Por enquanto ele adiciona aqui contas Google; a conta Exchange se configura em Configurações do servidor."
                    ),
                    false,
                ));
            }
            _ => self.add_note = Some(("Informe um endereço de email válido.".into(), false)),
        }
        cx.notify();
    }

    /// "Concluído": opens Google's sign-in in the browser and waits for it to come back.
    fn add_google(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.adding == Adding::Waiting {
            return;
        }
        let name = self.add_name.read(cx).value().trim().to_owned();
        let address = self.add_email.read(cx).value().trim().to_owned();
        let sign_in = match self.accounts.google_begin(&name, &address) {
            Ok(sign_in) => sign_in,
            Err(error) => {
                self.add_note = Some((error, false));
                cx.notify();
                return;
            }
        };
        cx.open_url(&sign_in.url);
        self.cancel = Some(sign_in.cancel);
        self.adding = Adding::Waiting;
        self.add_note = Some(("Aguardando o login no navegador…".into(), true));
        let (done, accounts) = (sign_in.done, self.accounts.clone());
        cx.spawn_in(window, async move |this, cx| {
            let done = cx
                .background_spawn(async move { done.await.map(|mailbox| (mailbox, accounts.google())) })
                .await;
            this.update_in(cx, |this, _, cx| {
                this.cancel = None;
                match done {
                    Ok((mailbox, google)) => {
                        this.google = google;
                        this.adding = Adding::Typing;
                        this.add_note = None;
                        this.pane = Pane::Google;
                        cx.emit(SettingsEvent::Saved(mailbox));
                    }
                    Err(error) => {
                        this.adding = Adding::Found;
                        this.add_note = Some((error, false));
                    }
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    /// "Cancelar" while the browser is open: the wait ends with the cancellation.
    fn cancel_google(&mut self, cx: &mut Context<Self>) {
        if let Some(cancel) = &self.cancel {
            cancel();
        }
        cx.notify();
    }

    /// "Remover conta": forgets the Google account and reads the others.
    fn remove_google(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        let accounts = self.accounts.clone();
        cx.spawn_in(window, async move |this, cx| {
            let done = cx.background_spawn(async move { accounts.google_disconnect() }).await;
            this.update_in(cx, |this, _, cx| {
                this.busy = false;
                match done {
                    Ok(mailbox) => {
                        this.google = None;
                        this.pane = Pane::General;
                        this.note = None;
                        cx.emit(SettingsEvent::Saved(mailbox));
                    }
                    Err(error) => this.note = Some((error, false)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn pick(&mut self, pane: Pane, cx: &mut Context<Self>) {
        self.pane = pane;
        cx.notify();
    }

    fn title(&self) -> String {
        match self.pane {
            Pane::General => "Geral".into(),
            Pane::Server => "Configurações do servidor".into(),
            Pane::Composition => "Redação e endereçamento".into(),
            Pane::Account => format!("Configurações da conta - {}", self.account),
            Pane::AddAccount => "Configurar uma conta de email existente".into(),
            Pane::Google => format!(
                "Configurações do servidor - {}",
                self.google.as_deref().unwrap_or_default()
            ),
        }
    }

    fn tree(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let item = |id: &'static str, pane: Pane, cx: &mut Context<Self>| {
            let on = self.pane == pane;
            div()
                .id(id)
                .test_support()
                .aria_label(id)
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(10.))
                .py(px(7.))
                .rounded(px(10.))
                .cursor_pointer()
                .text_size(px(13.5))
                .when(on, |row| {
                    row.bg(look::white(0.92)).shadow(vec![
                        look::shadow(1., 2., 0., 0x0000000d),
                        look::shadow(6., 16., -8., 0x1e46a059),
                    ])
                })
                .when(!on, |row| row.hover(|row| row.bg(look::white(0.6))))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.pick(pane, cx)))
        };
        let heading = |text: &'static str| {
            div()
                .px(px(10.))
                .pt(px(14.))
                .pb(px(6.))
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(look::MUTED))
                .child(text)
        };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(250.))
            .m(px(10.))
            .px(px(10.))
            .py(px(14.))
            .gap(px(2.))
            .rounded(px(18.))
            .bg(look::white(0.58))
            .shadow(vec![look::shadow(8., 24., -10., 0x1e3c8247)])
            .child(heading("Configurações"))
            .child(
                item("settings-general", Pane::General, cx)
                    .child(icon("gear", 0x64748b, 16.))
                    .child("Geral"),
            )
            .child(heading("Contas"))
            .child(
                item("settings-account", Pane::Account, cx)
                    .child(div().size(px(10.)).rounded_full().bg(rgb(look::BLUE)))
                    .child(div().flex_1().min_w_0().truncate().child(self.account.clone())),
            )
            .child(
                item("settings-server", Pane::Server, cx)
                    .pl(px(34.))
                    .text_size(px(13.))
                    .child("Configurações do servidor"),
            )
            .child(
                item("settings-composition", Pane::Composition, cx)
                    .pl(px(34.))
                    .text_size(px(13.))
                    .child("Redação e endereçamento"),
            )
            .when_some(self.google.clone(), |tree, google| {
                tree.child(
                    item("settings-google", Pane::Google, cx)
                        .aria_label(google.clone())
                        .child(div().size(px(10.)).rounded_full().bg(rgb(0xea4335)))
                        .child(div().flex_1().min_w_0().truncate().child(google)),
                )
            })
            .child(
                item("settings-add-account", Pane::AddAccount, cx)
                    .mt(px(8.))
                    .text_color(rgb(0x475569))
                    .child(icon("plus", 0x64748b, 14.))
                    .child("Adicionar conta de email"),
            )
    }

    fn general(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.prefs;
        let (auto_read, read_delay) = (p.auto_read, p.read_delay);
        div()
            .flex()
            .flex_col()
            .child(section("Leitura e exibição"))
            .child(check(
                "settings-auto-read",
                "Marcar automaticamente mensagens como lidas",
                auto_read,
                cx.listener(|this, on: &bool, _, cx| this.change(|p| p.auto_read = *on, cx)),
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .pl(px(26.))
                    .when(!auto_read, |d| d.opacity(0.45))
                    .child(
                        Radio::new("settings-read-now")
                            .label("Ao exibir")
                            .checked(!read_delay)
                            .disabled(!auto_read)
                            .on_click(cx.listener(|this, _: &bool, _, cx| this.change(|p| p.read_delay = false, cx))),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                Radio::new("settings-read-delay")
                                    .label("Após exibir por")
                                    .checked(read_delay)
                                    .disabled(!auto_read)
                                    .on_click(
                                        cx.listener(|this, _: &bool, _, cx| this.change(|p| p.read_delay = true, cx)),
                                    ),
                            )
                            .child(number(&self.read_seconds, "settings-read-seconds"))
                            .child("segundos"),
                    ),
            )
            .child(section("Redação"))
            .child(check(
                "settings-confirm-send",
                "Confirmar ao usar um atalho do teclado para enviar mensagens",
                p.confirm_send,
                cx.listener(|this, on: &bool, _, cx| this.change(|p| p.confirm_send = *on, cx)),
            ))
            .into_any_element()
    }

    fn account(&self) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .child(line("Nome da conta:", field(&self.name, "settings-name")))
            .child(section("Identidade padrão"))
            .child(div().pb(px(6.)).text_size(px(12.5)).text_color(rgb(look::MUTED)).child(
                "Cada conta tem uma identidade, a informação que aparece para outras pessoas ao ler suas mensagens.",
            ))
            .child(line("Seu nome:", field(&self.full_name, "settings-full-name")))
            .child(line("Endereço de email:", field(&self.email, "settings-email")))
            .child(line_top(
                "Texto da assinatura:",
                div()
                    .id("settings-signature")
                    .h(px(120.))
                    .rounded(px(9.))
                    .border_1()
                    .border_color(rgba(0x14285029))
                    .p(px(4.))
                    .child(Textarea::new(&self.signature).appearance(false).h_full()),
            ))
            .into_any_element()
    }

    fn server(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.prefs;
        let said = if self.busy {
            Some(("Conectando ao servidor…".to_owned(), true))
        } else {
            self.note.clone()
        };
        div()
            .flex()
            .flex_col()
            .child(line(
                "Tipo de servidor:",
                div().child("Servidor de email Microsoft Exchange"),
            ))
            .child(line("URL de endpoint do Exchange:", field(&self.url, "account-url")))
            .child(line("Usuário:", field(&self.user, "account-user")))
            .child(line("Senha:", field(&self.password, "account-password")))
            .child(line("Método de autenticação:", div().child("NTLM")))
            .child(
                buttons()
                    .child(
                        look::plain_button("account-check", "Testar conexão")
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.sign_in(false, window, cx))),
                    )
                    .child(
                        look::accent_button("account-save", "Salvar")
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.sign_in(true, window, cx))),
                    ),
            )
            .when_some(said, |d, (text, good)| {
                d.child(note("account-note", text, good, self.busy))
            })
            .child(section("Verificação de mensagens"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(check(
                        "settings-check-on",
                        "Verificar novas mensagens a cada",
                        p.check_on,
                        cx.listener(|this, on: &bool, _, cx| this.change(|p| p.check_on = *on, cx)),
                    ))
                    .child(number(&self.minutes, "settings-minutes"))
                    .child("minutos"),
            )
            .child(section("Ao excluir uma mensagem:"))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                Radio::new("settings-delete-trash")
                                    .label("Mover para esta pasta:")
                                    .checked(!p.delete_now)
                                    .on_click(
                                        cx.listener(|this, _: &bool, _, cx| this.change(|p| p.delete_now = false, cx)),
                                    ),
                            )
                            .child(div().font_weight(FontWeight::SEMIBOLD).child("Lixeira")),
                    )
                    .child(
                        Radio::new("settings-delete-now")
                            .label("Remover imediatamente")
                            .checked(p.delete_now)
                            .on_click(cx.listener(|this, _: &bool, _, cx| this.change(|p| p.delete_now = true, cx))),
                    ),
            )
            .into_any_element()
    }

    fn add_account(&self, cx: &mut Context<Self>) -> AnyElement {
        let address = self.add_email.read(cx).value().trim().to_owned();
        let waiting = self.adding == Adding::Waiting;
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .pb(px(10.))
                    .text_size(px(12.5))
                    .text_color(rgb(look::MUTED))
                    .child("Para usar o seu endereço de email atual, preencha o seu nome e o endereço."),
            )
            .child(line("Seu nome completo:", field(&self.add_name, "add-name")))
            .child(line("Endereço de email:", field(&self.add_email, "add-email")))
            .when(self.adding == Adding::Typing, |page| {
                page.child(
                    buttons().child(
                        look::accent_button("add-continue", "Continuar")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.find_settings(cx))),
                    ),
                )
            })
            .when(self.adding != Adding::Typing, |page| {
                page.child(found(&address)).child(buttons().map(|row| {
                    if waiting {
                        row.child(
                            look::plain_button("add-cancel", "Cancelar")
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.cancel_google(cx))),
                        )
                    } else {
                        row.child(look::plain_button("add-back", "Voltar").on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.adding = Adding::Typing;
                                this.add_note = None;
                                cx.notify();
                            },
                        )))
                        .child(
                            look::accent_button("add-done", "Concluído")
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.add_google(window, cx))),
                        )
                    }
                }))
            })
            .when_some(self.add_note.clone(), |page, (text, good)| {
                page.child(note("add-note", text, good, waiting))
            })
            .into_any_element()
    }

    fn google_server(&self, cx: &mut Context<Self>) -> AnyElement {
        let user = self.google.clone().unwrap_or_default();
        div()
            .flex()
            .flex_col()
            .child(line("Tipo de servidor:", div().child("Servidor de email IMAP")))
            .child(line("Nome do servidor:", text("google-incoming", gmail::HOST)))
            .child(line("Porta:", div().child(gmail::PORT.to_string())))
            .child(line("Nome de usuário:", div().child(user.clone())))
            .child(line("Segurança da conexão:", div().child("SSL/TLS")))
            .child(line("Método de autenticação:", div().child("OAuth2")))
            .child(section("Servidor de envio (SMTP)"))
            .child(line("Nome do servidor:", text("google-outgoing", send::HOST)))
            .child(line("Porta:", div().child(send::PORT.to_string())))
            .child(line("Nome de usuário:", div().child(user)))
            .child(line("Segurança da conexão:", div().child("SSL/TLS")))
            .child(line("Método de autenticação:", div().child("OAuth2")))
            .child(section("Agenda"))
            .child(line(
                "Agendas:",
                div().child("Google Agenda, as que aparecem no Google Agenda"),
            ))
            .child(section("Ações de conta"))
            .child(
                div().child(
                    look::plain_button("google-remove", "Remover conta")
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.remove_google(window, cx))),
                ),
            )
            .when_some(self.note.clone(), |page, (text, good)| {
                page.child(note("google-note", text, good, false))
            })
            .into_any_element()
    }

    fn composition(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .child(section("Redação"))
            .child(check(
                "settings-sign-replies",
                "Incluir assinatura ao responder",
                self.prefs.sign_replies,
                cx.listener(|this, on: &bool, _, cx| this.change(|p| p.sign_replies = *on, cx)),
            ))
            .child(check(
                "settings-sign-forwards",
                "Incluir assinatura ao encaminhar",
                self.prefs.sign_forwards,
                cx.listener(|this, on: &bool, _, cx| this.change(|p| p.sign_forwards = *on, cx)),
            ))
            .into_any_element()
    }
}

impl Render for SettingsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = match self.pane {
            Pane::General => self.general(cx),
            Pane::Account => self.account(),
            Pane::Server => self.server(cx),
            Pane::Composition => self.composition(cx),
            Pane::AddAccount => self.add_account(cx),
            Pane::Google => self.google_server(cx),
        };
        let title = self.title();
        div()
            .id("settings")
            .key_context("Settings")
            .track_focus(&self.focus)
            .on_action(cx.listener(|_, _: &CloseSettings, _, cx| cx.emit(SettingsEvent::Close)))
            .absolute()
            .inset_0()
            .flex()
            .font_family(look::TEXT)
            .text_color(rgb(look::INK))
            .text_size(px(13.5))
            .bg(gpui_kit::linear_gradient(
                160.,
                gpui_kit::linear_color_stop(rgb(0xd5e3fd), 0.),
                gpui_kit::linear_color_stop(rgb(0xeaf1fb), 0.55),
            ))
            // Clicks stop here: the mail window under it stays as it was.
            .occlude()
            .child(self.tree(cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .my(px(10.))
                    .mr(px(10.))
                    .rounded(px(18.))
                    .bg(rgb(0xffffff))
                    .shadow(vec![look::shadow(8., 24., -10., 0x1e3c8247)])
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .pt(px(16.))
                            .pr(px(16.))
                            .pb(px(8.))
                            .pl(px(28.))
                            .child(
                                div()
                                    .id("settings-title")
                                    .test_support()
                                    .aria_label(title.clone())
                                    .flex_1()
                                    .text_size(px(20.))
                                    .font_weight(FontWeight::BOLD)
                                    .child(title),
                            )
                            .child(
                                look::capsule().child(
                                    look::capsule_button("settings-close", "close", "Fechar").on_click(
                                        cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(SettingsEvent::Close)),
                                    ),
                                ),
                            ),
                    )
                    .child(
                        div()
                            .id("settings-page")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .px(px(28.))
                            .pb(px(28.))
                            .child(div().max_w(px(720.)).child(page)),
                    ),
            )
    }
}

/// Whether an address's domain is Google's mail.
fn is_google(domain: &str) -> bool {
    matches!(domain, "gmail.com" | "googlemail.com")
}

/// The row of buttons under a form, lined up with its fields.
fn buttons() -> gpui_kit::Div {
    div().flex().items_center().gap(px(8.)).pt(px(10.)).pl(px(224.))
}

/// A value the tests read by its id.
fn text(id: &'static str, value: &'static str) -> impl IntoElement {
    div().id(id).test_support().aria_label(value).child(value)
}

/// What adding an account says, under its buttons: grey while it waits, green when it went through, red when not.
fn note(id: &'static str, text: String, good: bool, waiting: bool) -> impl IntoElement {
    div()
        .id(id)
        .test_support()
        .aria_label(text.clone())
        .pt(px(8.))
        .pl(px(224.))
        .text_size(px(12.5))
        .text_color(rgb(if waiting {
            0x475569
        } else if good {
            0x15803d
        } else {
            0xb91c1c
        }))
        .child(text)
}

/// Thunderbird's "Configuração encontrada no provedor de email" box, for Gmail.
fn found(address: &str) -> impl IntoElement {
    let row = |id: &'static str, label: &'static str, value: String| {
        div()
            .flex()
            .items_center()
            .gap(px(14.))
            .py(px(4.))
            .child(
                div()
                    .w(px(90.))
                    .flex_none()
                    .text_size(px(12.5))
                    .text_color(rgb(0x475569))
                    .child(label),
            )
            .child(
                div()
                    .id(id)
                    .test_support()
                    .aria_label(value.clone())
                    .font_family(look::MONO)
                    .text_size(px(12.5))
                    .child(value),
            )
    };
    div()
        .mt(px(12.))
        .ml(px(224.))
        .p(px(14.))
        .rounded(px(12.))
        .bg(rgb(0xf0fdf4))
        .border_1()
        .border_color(rgba(0x15803d40))
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            div()
                .id("add-found")
                .test_support()
                .aria_label("Configuração encontrada no provedor de email")
                .pb(px(6.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(0x15803d))
                .child("Configuração encontrada no provedor de email"),
        )
        .child(row(
            "add-incoming",
            "Recebimento",
            format!("IMAP {} {} SSL/TLS OAuth2", gmail::HOST, gmail::PORT),
        ))
        .child(row(
            "add-outgoing",
            "Envio",
            format!("SMTP {} {} SSL/TLS OAuth2", send::HOST, send::PORT),
        ))
        .child(row("add-user", "Usuário", address.to_owned()))
        .child(
            div()
                .pt(px(6.))
                .text_size(px(12.))
                .text_color(rgb(look::MUTED))
                .child("Ao concluir, o login do Google abre no navegador, e o PMail não vê a sua senha."),
        )
}

/// A whole number typed in a field, if it is one above zero.
fn whole(text: &str) -> Option<u32> {
    text.trim().parse().ok().filter(|n| *n > 0)
}

fn section(text: &'static str) -> impl IntoElement {
    div()
        .pt(px(18.))
        .pb(px(8.))
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(look::MUTED))
        .child(text)
}

/// A labelled row, the label right-aligned in its column as in Thunderbird's account pages.
fn line(label: &'static str, control: impl IntoElement) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(px(14.))
        .py(px(6.))
        .child(
            div()
                .w(px(210.))
                .flex_none()
                .text_size(px(13.))
                .text_color(rgb(0x475569))
                .flex()
                .justify_end()
                .child(label),
        )
        .child(div().flex_1().min_w_0().child(control))
}

/// [`line`] for a tall control: the label stands at its top, as in Thunderbird's signature row.
fn line_top(label: &'static str, control: impl IntoElement) -> impl IntoElement {
    div()
        .flex()
        .items_start()
        .gap(px(14.))
        .py(px(6.))
        .child(
            div()
                .w(px(210.))
                .flex_none()
                .pt(px(8.))
                .text_size(px(13.))
                .text_color(rgb(0x475569))
                .flex()
                .justify_end()
                .child(label),
        )
        .child(div().flex_1().min_w_0().child(control))
}

fn field(input: &Entity<InputState>, id: &'static str) -> impl IntoElement {
    Input::new(input).id(id)
}

fn number(input: &Entity<InputState>, id: &'static str) -> impl IntoElement {
    div().w(px(80.)).child(Input::new(input).id(id))
}

fn check(
    id: &'static str,
    label: &'static str,
    on: bool,
    toggle: impl Fn(&bool, &mut Window, &mut gpui_kit::App) + 'static,
) -> impl IntoElement {
    div().py(px(6.)).child(
        Checkbox::new(SharedString::from(id))
            .label(label)
            .checked(on)
            .on_click(toggle),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_above_zero_is_kept() {
        assert_eq!(whole(" 15 "), Some(15));
    }

    #[test]
    fn zero_is_not_an_interval() {
        assert_eq!(whole("0"), None);
    }
}
