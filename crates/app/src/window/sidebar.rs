//! The rail at the window's edge (E-mail, Calendário, Contatos, Configurações and the person's avatar), and the
//! sidebar: a glass panel with Favoritos, the mail of every account together, then each account with its own folders.

use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, ClickEvent, Context, Div, FontWeight, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, anchored,
    deferred, div, px, rgb,
};

use pmail_core::sync::Role;

use super::{FolderEdit, MailWindow, RAIL, SIDEBAR};
use crate::icons::icon;
use crate::look;
use crate::settings::Pane;
use crate::source::{Folder, Place};
use crate::update::{Ask, Banner, Stage};

impl MailWindow {
    /// The rail at the window's edge: what the window shows (mail, calendar, contacts), the settings and the person.
    pub(super) fn rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let place = &self.inbox.place;
        let mail = !matches!(place, Place::Calendar | Place::Contacts | Place::Admin);
        let me = self.me.clone();
        let (name, address) = me.as_ref().map_or_else(
            || ("PMail".to_owned(), String::new()),
            |i| (sender_name(&i.line), i.line.clone()),
        );
        let first = me.and_then(|i| i.id.parse::<i64>().ok());
        div()
            .id("rail")
            .flex()
            .flex_col()
            .flex_none()
            .items_center()
            .w(px(RAIL))
            .py(px(16.))
            .gap(px(6.))
            .child(rail_button("rail-mail", "mail", "E-mail", mail).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    if matches!(this.inbox.place, Place::Calendar | Place::Contacts | Place::Admin) {
                        this.go(Place::Inbox, cx);
                    }
                },
            )))
            .child(
                rail_button("rail-calendar", "calendar", "Calendário", *place == Place::Calendar)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.go(Place::Calendar, cx))),
            )
            .child(
                rail_button("rail-contacts", "contacts", "Contatos", *place == Place::Contacts)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.open_contacts(window, cx))),
            )
            .when(!self.administered.is_empty(), |rail| {
                rail.child(
                    rail_button("rail-admin", "shield", "Administração", *place == Place::Admin)
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.open_admin(window, cx))),
                )
            })
            .child(div().flex_1())
            .child(rail_button("rail-settings", "gear", "Configurações", false).on_click(
                cx.listener(|this, _: &ClickEvent, window, cx| this.open_settings(Pane::General, window, cx)),
            ))
            .child(
                div()
                    .id("rail-avatar")
                    .test_support()
                    .aria_label(name.clone())
                    .mt(px(6.))
                    .rounded_full()
                    .cursor_pointer()
                    .tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(address.clone()).build(window, cx)
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        let pane = first.map_or(Pane::AddAccount, Pane::Account);
                        this.open_settings(pane, window, cx);
                    }))
                    .child(look::avatar(
                        &name,
                        &self.me.as_ref().map_or_else(String::new, |i| i.line.clone()),
                        34.,
                    )),
            )
    }

    pub(super) fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let home = &self.home;
        let favourites: Vec<AnyElement> = vec![
            self.item(
                "inbox",
                &Place::Inbox,
                "Entrada unificada",
                "inbox",
                look::BLUE,
                home.iter().filter(|m| m.unread).count(),
                cx,
            ),
            self.item(
                "vip",
                &Place::Vip,
                "VIPs",
                "star",
                look::GOLD,
                home.iter().filter(|m| m.vip).count(),
                cx,
            ),
            self.item(
                "flagged",
                &Place::Flagged,
                "Sinalizados",
                "flag",
                look::ORANGE,
                home.iter().filter(|m| m.flagged).count(),
                cx,
            ),
            self.item("sent", &Place::Sent, "Enviados", "send", 0x64748b, 0, cx),
            self.item("archive", &Place::Archive, "Arquivo", "archive", 0x64748b, 0, cx),
            self.item("trash", &Place::Trash, "Lixeira", "trash", 0x64748b, 0, cx),
        ];
        look::glass_panel(SIDEBAR)
            .id("sidebar")
            .my(px(10.))
            .mr(px(10.))
            .overflow_y_scroll()
            .children(Self::update_banner(cx))
            .child(look::heading("Favoritos").px(px(10.)).pt(px(10.)).pb(px(6.)))
            .children(favourites)
            .child(section_with(
                "Contas",
                header_button("account-add", "plus", "Adicionar conta").on_click(
                    cx.listener(|this, _: &ClickEvent, window, cx| this.open_settings(Pane::AddAccount, window, cx)),
                ),
            ))
            .children(self.folder_rows(cx))
    }

    /// What the app says about a new PMail, with the button that moves it on: install it, or restart into it.
    fn update_banner(cx: &mut Context<Self>) -> Option<AnyElement> {
        let stage = cx.try_global::<Banner>()?.stage.clone()?;
        let (title, note, button) = match stage {
            Stage::Available { version, installable } => (
                format!("PMail {version} disponível"),
                (!installable).then(|| "Atualize pelo instalador do sistema.".into()),
                installable.then_some(("update-install", "Instalar", Ask::Install)),
            ),
            Stage::Installing(version) => (format!("Baixando o PMail {version}…"), None, None),
            Stage::Ready(version) => (
                format!("PMail {version} instalado"),
                Some("Reinicia sozinho ao fechar a janela.".into()),
                Some(("update-restart", "Reiniciar", Ask::Restart)),
            ),
            Stage::Failed(reason) => (
                "A atualização falhou".into(),
                Some(reason),
                Some(("update-install", "Tentar de novo", Ask::Install)),
            ),
        };
        Some(
            div()
                .id("update-banner")
                .test_support()
                .aria_label(title.clone())
                .flex()
                .flex_col()
                .gap(px(6.))
                .mx(px(6.))
                .mt(px(8.))
                .p(px(10.))
                .rounded(px(10.))
                .bg(look::white(0.7))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(icon("download", look::BLUE, 14.))
                        .child(title),
                )
                .when_some(note, |card, note| {
                    card.child(div().text_size(px(12.)).text_color(rgb(look::MUTED)).child(note))
                })
                .when_some(button, |card, (id, label, ask)| {
                    card.child(
                        div().flex().child(
                            look::accent_button(id, label)
                                .on_click(move |_: &ClickEvent, _, cx| cx.global::<Banner>().ask(ask)),
                        ),
                    )
                })
                .into_any_element(),
        )
    }

    /// The field where a folder's name is typed: Enter saves, Esc gives up.
    fn name_row(&self, depth: u32) -> AnyElement {
        #[expect(clippy::cast_precision_loss, reason = "folder depth is small")]
        let indent = depth.saturating_sub(1) as f32 * 16. + 42.;
        div()
            .key_context("FolderName")
            .flex()
            .items_center()
            .pl(px(indent))
            .pr(px(8.))
            .py(px(3.))
            .child(
                div()
                    .flex_1()
                    .px(px(8.))
                    .rounded(px(8.))
                    .bg(rgb(0xffffff))
                    .border_1()
                    .border_color(rgb(look::BLUE))
                    .child(Input::new(&self.folder_name).id("folder-name").appearance(false)),
            )
            .into_any_element()
    }

    /// A folder's menu, as Thunderbird's folder pane offers it, and the question before deleting.
    fn folder_menu_view(&self, folder: &Folder, cx: &mut Context<Self>) -> AnyElement {
        let (new_id, rename_id, delete_id, gone) = (
            folder.id.clone(),
            folder.id.clone(),
            folder.id.clone(),
            folder.id.clone(),
        );
        let menu = if self.folder_asking {
            look::menu("folder-menu")
                .w(px(240.))
                .p(px(12.))
                .gap(px(10.))
                .child(div().text_size(px(13.)).child(format!(
                    "Tem certeza que quer excluir a pasta \u{201c}{}\u{201d}?",
                    folder.name
                )))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(6.))
                        .child(
                            look::plain_button("folder-delete-cancel", "Cancelar").on_click(cx.listener(
                                |this, _: &ClickEvent, _, cx| {
                                    this.folder_asking = false;
                                    this.folder_menu = None;
                                    cx.notify();
                                },
                            )),
                        )
                        .child(look::accent_button("folder-delete-confirm", "Excluir").on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| this.delete_folder(gone.clone(), cx)),
                        )),
                )
        } else {
            look::menu("folder-menu")
                .child(
                    look::menu_item("folder-new-sub", "Nova subpasta…").on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| {
                            this.edit_folder(FolderEdit::New(Some(new_id.clone())), window, cx);
                        },
                    )),
                )
                .child(look::menu_item("folder-rename", "Renomear").on_click(cx.listener(
                    move |this, _: &ClickEvent, window, cx| {
                        this.edit_folder(FolderEdit::Rename(rename_id.clone()), window, cx);
                    },
                )))
                .child(look::menu_item("folder-delete", "Excluir pasta").on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        let _ = &delete_id;
                        this.folder_asking = true;
                        cx.notify();
                    },
                )))
        };
        let menu = menu.on_mouse_down_out(cx.listener(|this, _, _, cx| {
            this.folder_menu = None;
            this.folder_asking = false;
            cx.notify();
        }));
        // The anchor is a line of no height right under the folder's row, so the menu opens below it.
        div()
            .relative()
            .h_0()
            .child(
                deferred(
                    anchored()
                        .snap_to_window_with_margin(px(8.))
                        .child(div().pl(px(40.)).child(menu)),
                )
                .with_priority(1),
            )
            .into_any_element()
    }

    #[expect(clippy::too_many_arguments, reason = "a row's place, words, icon and count")]
    fn item(
        &self,
        key: &str,
        place: &Place,
        label: &str,
        icon_name: &'static str,
        ink: u32,
        count: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = &self.inbox.place == place;
        let place = place.clone();
        look::side_row(SharedString::from(format!("box-{key}")), active)
            .test_support()
            .aria_label(label.to_owned())
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.go(place.clone(), cx)))
            .child(icon(icon_name, ink, 17.))
            .child(look::row_label(label, active).flex_1())
            .when(count > 0, |row| row.child(count_text(count)))
            .into_any_element()
    }

    /// The account's folders, a subfolder only while every folder above it is open.
    fn folder_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        let mut path: Vec<&Folder> = Vec::new();
        let new_under = match &self.folder_edit {
            Some(FolderEdit::New(Some(parent))) => self.folders.iter().position(|f| &f.id == parent).map(|at| {
                let depth = self.folders[at].depth;
                let end = at + self.folders[at + 1..].iter().take_while(|f| f.depth > depth).count();
                (end, depth)
            }),
            _ => None,
        };
        for (i, folder) in self.folders.iter().enumerate() {
            path.truncate(folder.depth as usize);
            let shown = path.iter().all(|f| self.open_folders.contains(&f.id));
            let holds = self.folders.get(i + 1).is_some_and(|next| next.depth > folder.depth);
            if folder.account {
                rows.push(self.account_row(folder, cx));
            } else if shown {
                // A closed folder counts its subfolders' unread mail too, as Thunderbird's folder pane does.
                let mut count = folder.unread;
                if holds && !self.open_folders.contains(&folder.id) {
                    count += self.folders[i + 1..]
                        .iter()
                        .take_while(|f| f.depth > folder.depth)
                        .map(|f| f.unread)
                        .sum::<u32>();
                }
                if self.folder_edit == Some(FolderEdit::Rename(folder.id.clone())) {
                    rows.push(self.name_row(folder.depth));
                } else {
                    rows.push(self.folder_row(folder, holds, count, cx));
                }
                if self.folder_menu.as_deref() == Some(folder.id.as_str()) {
                    rows.push(self.folder_menu_view(folder, cx));
                }
            }
            // A new subfolder's name is typed where it will stand: after the parent's last subfolder.
            if let Some((end, depth)) = new_under
                && end == i
            {
                rows.push(self.name_row(depth + 1));
            }
            path.push(folder);
        }
        rows
    }

    /// An account's row: its colour, name and unread mail, with a chevron that shows its folders and, on hover, a
    /// new folder and its settings. Its name opens its inbox.
    fn account_row(&self, folder: &Folder, cx: &mut Context<Self>) -> AnyElement {
        let place = Place::Account(folder.name.clone());
        let active = self.inbox.place == place;
        let open = self.open_folders.contains(&folder.id);
        let problem = self
            .problems
            .iter()
            .find(|(name, _)| *name == folder.name)
            .map(|(_, error)| format!("A última sincronização falhou: {error}"));
        let account = folder.id.strip_prefix('a').and_then(|n| n.parse::<i64>().ok());
        let new_id = folder.id.clone();
        let toggle = Self::account_toggle(&folder.id, open, cx);
        let hover_button = |id: String, name: &'static str, tip: &'static str| {
            div()
                .id(SharedString::from(id))
                .test_support()
                .aria_label(tip)
                .flex()
                .items_center()
                .justify_center()
                .size(px(20.))
                .rounded(px(6.))
                .opacity(0.)
                .group_hover("account-row", |b| b.opacity(1.))
                .hover(|b| b.bg(look::white(0.9)))
                .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx))
                .child(icon(name, look::MUTED, 13.))
        };
        look::side_row(SharedString::from(format!("account-{}", folder.id)), active)
            .group("account-row")
            .mt(px(4.))
            .gap(px(6.))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.go(place.clone(), cx)))
            .child(toggle)
            .child(
                div()
                    .size(px(9.))
                    .mx(px(4.))
                    .rounded(px(3.))
                    .bg(rgb(look::account_dot(&folder.name))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(folder.name.clone()),
            )
            .when_some(problem, |row, problem| {
                row.child(
                    div()
                        .id(SharedString::from(format!("account-problem-{}", folder.id)))
                        .test_support()
                        .aria_label(problem.clone())
                        .size(px(8.))
                        .rounded_full()
                        .bg(rgb(look::ORANGE))
                        .tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(problem.clone()).build(window, cx)
                        }),
                )
            })
            .when(folder.unread > 0, |row| row.child(count_text(folder.unread as usize)))
            .child(
                hover_button(format!("account-new-folder-{}", folder.id), "plus", "Nova pasta").on_click(cx.listener(
                    move |this, _: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.edit_folder(FolderEdit::New(Some(new_id.clone())), window, cx);
                    },
                )),
            )
            .child(
                hover_button(format!("account-gear-{}", folder.id), "gear", "Configurações da conta").on_click(
                    cx.listener(move |this, _: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        let pane = account.map_or(Pane::General, Pane::Account);
                        this.open_settings(pane, window, cx);
                    }),
                ),
            )
            .into_any_element()
    }

    /// The chevron that shows or hides an account's folders.
    fn account_toggle(id: &str, open: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let toggle_id = id.to_owned();
        div()
            .id(SharedString::from(format!("account-toggle-{id}")))
            .test_support()
            .aria_label(if open { "Ocultar pastas" } else { "Mostrar pastas" })
            .w(px(14.))
            .flex()
            .justify_center()
            .cursor_pointer()
            .child(
                div()
                    .when(!open, |d| d.child(icon("right", look::MUTED, 11.)))
                    .when(open, |d| d.child(icon("chevron", look::MUTED, 12.))),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                if let Some(i) = this.open_folders.iter().position(|f| f == &toggle_id) {
                    this.open_folders.remove(i);
                } else {
                    this.open_folders.push(toggle_id.clone());
                }
                cx.notify();
            }))
    }

    fn folder_row(&self, folder: &Folder, holds: bool, unread: u32, cx: &mut Context<Self>) -> AnyElement {
        let place = Place::Folder(folder.id.clone());
        let active = self.inbox.place == place;
        let open = self.open_folders.contains(&folder.id);
        let id = folder.id.clone();
        let toggle = div()
            .id(SharedString::from(format!("folder-toggle-{}", folder.id)))
            .w(px(14.))
            .flex()
            .justify_center()
            .when(holds, |t| {
                t.cursor_pointer()
                    .child(
                        div()
                            .when(!open, |d| d.child(icon("right", look::MUTED, 11.)))
                            .when(open, |d| d.child(icon("chevron", look::MUTED, 12.))),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        if let Some(i) = this.open_folders.iter().position(|f| f == &id) {
                            this.open_folders.remove(i);
                        } else {
                            this.open_folders.push(id.clone());
                        }
                        cx.notify();
                    }))
            });
        // Under its account's row, one step in.
        #[expect(clippy::cast_precision_loss, reason = "folder depth is small")]
        let indent = folder.depth.saturating_sub(1) as f32 * 16. + 8.;
        let (menu_id, more_id) = (folder.id.clone(), folder.id.clone());
        let name = shown_name(folder);
        look::side_row(SharedString::from(format!("folder-{}", folder.id)), active)
            .group("folder-row")
            .pl(px(indent))
            .gap(px(6.))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.go(place.clone(), cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, _, cx| this.toggle_folder_menu(menu_id.clone(), cx)),
            )
            .child(toggle)
            .child(icon(role_icon(folder.role), 0x64748b, 17.))
            .child(look::row_label(&name, active).flex_1())
            .when(unread > 0, |row| row.child(count_text(unread as usize)))
            .child(
                div()
                    .id(SharedString::from(format!("folder-more-{}", folder.id)))
                    .test_support()
                    .aria_label("Ações da pasta")
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(20.))
                    .rounded(px(6.))
                    .opacity(0.)
                    .group_hover("folder-row", |b| b.opacity(1.))
                    .hover(|b| b.bg(look::white(0.9)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.toggle_folder_menu(more_id.clone(), cx);
                    }))
                    .child(icon("more", look::MUTED, 14.)),
            )
            .into_any_element()
    }
}

/// The icon of a folder's job.
const fn role_icon(role: Option<Role>) -> &'static str {
    match role {
        Some(Role::Inbox) => "inbox",
        Some(Role::Sent) => "send",
        Some(Role::Drafts) => "draft",
        Some(Role::Trash) => "trash",
        Some(Role::Archive) => "archive",
        Some(Role::Junk) => "junk",
        Some(Role::All) => "mail",
        None => "folder",
    }
}

/// A folder's name as the sidebar shows it: the inbox as "Entrada" whatever the server calls it (IMAP's `INBOX`).
fn shown_name(folder: &Folder) -> String {
    if folder.role == Some(Role::Inbox) {
        "Entrada".to_owned()
    } else {
        folder.name.clone()
    }
}

/// The name in a `Name <address>` line, else the address.
fn sender_name(line: &str) -> String {
    match line.split_once('<') {
        Some((name, _)) if !name.trim().is_empty() => name.trim().trim_matches('"').to_owned(),
        _ => line.trim_matches(['<', '>', ' ']).to_owned(),
    }
}

fn rail_button(
    id: &'static str,
    name: &'static str,
    tip: &'static str,
    active: bool,
) -> gpui_kit::base::ObservedElement<gpui_kit::Stateful<Div>> {
    div()
        .id(id)
        .test_support()
        .aria_label(tip)
        .flex()
        .items_center()
        .justify_center()
        .size(px(40.))
        .rounded(px(12.))
        .cursor_pointer()
        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx))
        .when(active, |b| {
            b.bg(look::white(0.92)).shadow(vec![
                look::shadow(1., 2., 0., 0x0000000d),
                look::shadow(6., 16., -8., 0x1e46a059),
            ])
        })
        .when(!active, |b| b.hover(|b| b.bg(look::white(0.6))))
        .child(icon(name, if active { look::BLUE } else { look::SLATE }, 20.))
}

/// A section's heading with a small button at its end: the gear of Contas, the "+" of Pastas.
fn section_with(title: &'static str, button: impl IntoElement) -> Div {
    div()
        .flex()
        .items_center()
        .pr(px(4.))
        .child(look::panel_heading(title).flex_1())
        .child(button)
}

fn header_button(
    id: &'static str,
    name: &'static str,
    tip: &'static str,
) -> gpui_kit::base::ObservedElement<gpui_kit::Stateful<Div>> {
    div()
        .id(id)
        .test_support()
        .aria_label(tip)
        .flex()
        .items_center()
        .justify_center()
        .mt(px(8.))
        .size(px(22.))
        .rounded(px(6.))
        .cursor_pointer()
        .hover(|b| b.bg(look::white(0.8)))
        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx))
        .child(icon(name, look::MUTED, 14.))
}

fn count_text(count: usize) -> impl IntoElement {
    div()
        .font_family(look::MONO)
        .text_size(px(11.5))
        .text_color(rgb(look::MUTED))
        .child(count.to_string())
}
