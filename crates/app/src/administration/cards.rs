//! The picked item's card: who or what it is, its actions, then what it holds. A group lists its members, a mailbox
//! its use and who else may use it, a user its account's state and its groups; each list adds through a search and
//! takes away with the ✕ beside the name.

use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, ClickEvent, Context, Div, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div, px, rgb, rgba,
};

use super::forms::note_line;
use super::{AdminView, Pick, Question, Section, leaf, made, shown, when};
use crate::icons::icon;
use crate::look;
use crate::organization::{MailboxKind, Restriction, Right};

impl AdminView {
    /// The right pane: the form while an item is made or changed, else the picked item's card.
    pub(super) fn detail_pane(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let content: Option<AnyElement> = if let Some(form) = &self.form {
            Some(self.form_view(form, cx))
        } else {
            match self.section {
                Section::Groups => self.group_card(cx),
                Section::Mailboxes => self.mailbox_card(cx),
                Section::Contacts => self.contact_card(cx),
                Section::Users => self.user_card(cx),
            }
        };
        let footer = self.form.is_none().then(|| self.note.clone()).flatten();
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(rgb(0xffffff))
            .child(content.unwrap_or_else(|| {
                div()
                    .flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .child(icon(self.section.icon(), 0xc3cede, 44.))
                    .into_any_element()
            }))
            .when_some(footer, |pane, (text, tone)| {
                pane.child(
                    div()
                        .px(px(32.))
                        .py(px(12.))
                        .border_t_1()
                        .border_color(rgba(0x1428500f))
                        .child(note_line("admin-note", text, tone)),
                )
            })
    }

    #[expect(clippy::too_many_lines, reason = "the card reads top to bottom as it is drawn")]
    fn group_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let group = self.chosen_group()?;
        let name = shown(&group.display_name, &group.name);
        let members: AnyElement = match &self.extra.members {
            None => quiet("Lendo os membros…"),
            Some(Err(error)) => quiet(&format!("Não consegui ler os membros: {error}")),
            Some(Ok(members)) if members.is_empty() => quiet("O grupo não tem membros."),
            Some(Ok(members)) => div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .children(members.iter().enumerate().map(|(n, member)| {
                    let member = member.clone();
                    let label = shown(&member.display_name, &member.name);
                    person_line(
                        &format!("admin-member-{n}"),
                        &label,
                        &member.address,
                        &kind_label(&member.kind),
                    )
                    .child(
                        remove_button(SharedString::from(format!("admin-member-remove-{n}"))).on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| this.remove_member(member.clone(), cx)),
                        ),
                    )
                    .into_any_element()
                }))
                .into_any_element(),
        };
        let count = match &self.extra.members {
            Some(Ok(members)) => format!("Membros ({})", members.len()),
            _ => "Membros".to_owned(),
        };
        let owners = group.owners.iter().map(|o| leaf(o)).collect::<Vec<_>>().join(", ");
        let others = others(&group.addresses, &group.address);
        Some(
            card("admin-group-card")
                .child(header(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(px(64.))
                        .rounded_full()
                        .bg(rgba(0x2f6bff1f))
                        .child(icon("group", look::BLUE, 30.))
                        .into_any_element(),
                    &name,
                    &group.address,
                    Some(if group.security {
                        "Grupo de segurança"
                    } else {
                        "Grupo de distribuição"
                    }),
                ))
                .child(
                    actions()
                        .child(
                            look::plain_button("admin-edit", "Editar")
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.edit(window, cx))),
                        )
                        .child(
                            look::plain_button("admin-delete", "Excluir").on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.ask(Question::DeleteGroup, cx)),
                            ),
                        ),
                )
                .child(
                    section_with(
                        count,
                        Some(Self::add_button(
                            "admin-member-add",
                            "Adicionar membro",
                            Pick::Member,
                            cx,
                        )),
                    )
                    .children(self.picker_for(Pick::Member, cx))
                    .child(members),
                )
                .child(
                    section("Propriedades")
                        .child(entry("admin-group-alias", "Alias", &group.alias, false))
                        .child(entry("admin-group-owners", "Proprietários", &owners, false))
                        .child(entry("admin-group-join", "Ingresso", restriction(group.join), false))
                        .child(entry("admin-group-depart", "Saída", restriction(group.depart), false))
                        .child(entry(
                            "admin-group-internal",
                            "Só da organização",
                            yes_no(group.internal_only),
                            false,
                        ))
                        .child(entry(
                            "admin-group-hidden",
                            "Oculto das listas",
                            yes_no(group.hidden),
                            false,
                        ))
                        .child(entry("admin-group-unit", "Unidade", &group.unit, false))
                        .when(!others.is_empty(), |s| {
                            s.child(entry("admin-group-others", "Outros endereços", &others, false))
                        }),
                )
                .into_any_element(),
        )
    }

    #[expect(clippy::too_many_lines, reason = "the card reads top to bottom as it is drawn")]
    fn mailbox_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let mailbox = self.chosen_mailbox()?;
        let name = shown(&mailbox.display_name, &mailbox.name);
        let usage: Div = match &self.extra.usage {
            None => div().child(quiet("Lendo o uso…")),
            Some(Err(error)) => div().child(quiet(&format!("Não consegui ler o uso: {error}"))),
            Some(Ok(usage)) => div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(entry(
                    "admin-mailbox-size",
                    "Tamanho",
                    &usage.bytes.map_or_else(|| "—".to_owned(), pmail_core::mail::size),
                    true,
                ))
                .child(entry(
                    "admin-mailbox-items",
                    "Itens",
                    &usage.items.map_or_else(|| "—".to_owned(), |n| n.to_string()),
                    true,
                ))
                .child(entry(
                    "admin-mailbox-logon",
                    "Último acesso",
                    &when(usage.last_logon),
                    true,
                )),
        };
        let rights: AnyElement = match &self.extra.access {
            None => quiet("Lendo as permissões…"),
            Some(Err(error)) => quiet(&format!("Não consegui ler as permissões: {error}")),
            Some(Ok(access)) => div()
                .flex()
                .flex_col()
                .gap(px(14.))
                .child(self.right_list(Right::Full, &access.full, cx))
                .child(self.right_list(Right::SendAs, &access.send_as, cx))
                .child(self.right_list(Right::OnBehalf, &access.on_behalf, cx))
                .into_any_element(),
        };
        let quotas = if mailbox.database_quotas {
            "Padrão do banco de dados".to_owned()
        } else {
            format!(
                "aviso {} · envio {} · envio e recebimento {}",
                quota_text(&mailbox.warning_quota),
                quota_text(&mailbox.send_quota),
                quota_text(&mailbox.receive_quota)
            )
        };
        let forward = match (mailbox.forward_to.is_empty(), mailbox.forward_smtp.is_empty()) {
            (true, true) => String::new(),
            (false, _) => leaf(&mailbox.forward_to),
            (true, false) => mailbox.forward_smtp.clone(),
        };
        let others = others(&mailbox.addresses, &mailbox.address);
        let person = mailbox.kind == MailboxKind::User;
        Some(
            card("admin-mailbox-card")
                .child(header(
                    look::avatar(&name, &mailbox.address, 64.).into_any_element(),
                    &name,
                    &mailbox.address,
                    Some(&format!("Caixa {}", mailbox.kind.label().to_lowercase())),
                ))
                .child(
                    actions()
                        .child(
                            look::plain_button("admin-edit", "Editar")
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.edit(window, cx))),
                        )
                        .child(look::plain_button("admin-delete", "Desativar ou excluir").on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.ask(Question::RemoveMailbox, cx)),
                        )),
                )
                .child(section("Uso").child(usage))
                .child(section("Permissões").child(rights))
                .child(
                    section("Propriedades")
                        .child(entry("admin-mailbox-alias", "Alias", &mailbox.alias, false))
                        .when(person, |s| {
                            s.child(entry("admin-mailbox-account", "Logon", &mailbox.account, false))
                                .child(entry("admin-mailbox-upn", "UPN", &mailbox.user_principal, false))
                        })
                        .when(!forward.is_empty(), |s| {
                            s.child(entry(
                                "admin-mailbox-forward",
                                if mailbox.keep_forwarded {
                                    "Encaminha (e guarda)"
                                } else {
                                    "Encaminha para"
                                },
                                &forward,
                                false,
                            ))
                        })
                        .child(entry("admin-mailbox-quotas", "Cotas", &quotas, false))
                        .child(entry(
                            "admin-mailbox-hidden",
                            "Oculta das listas",
                            yes_no(mailbox.hidden),
                            false,
                        ))
                        .child(entry(
                            "admin-mailbox-database",
                            "Banco de dados",
                            &mailbox.database,
                            false,
                        ))
                        .child(entry("admin-mailbox-unit", "Unidade", &mailbox.unit, false))
                        .child(entry(
                            "admin-mailbox-created",
                            "Criada em",
                            &made(mailbox.created),
                            true,
                        ))
                        .when(!others.is_empty(), |s| {
                            s.child(entry("admin-mailbox-others", "Outros endereços", &others, false))
                        }),
                )
                .into_any_element(),
        )
    }

    /// One right's holders, each with its ✕, and the button that gives it to someone else.
    fn right_list(&self, right: Right, holders: &[String], cx: &mut Context<Self>) -> AnyElement {
        let (key, title, add) = match right {
            Right::Full => ("full", "Acesso total", "Dar acesso total"),
            Right::SendAs => ("sendas", "Enviar como", "Dar enviar como"),
            Right::OnBehalf => ("onbehalf", "Enviar em nome de", "Dar enviar em nome de"),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(look::LABEL))
                            .child(title),
                    )
                    .child(Self::add_button(
                        SharedString::from(format!("admin-access-{key}-add")),
                        add,
                        Pick::Access(right),
                        cx,
                    )),
            )
            .children(self.picker_for(Pick::Access(right), cx))
            .when(holders.is_empty(), |list| list.child(quiet("Ninguém.")))
            .children(holders.iter().enumerate().map(|(n, who)| {
                let who = who.clone();
                let label = leaf(who.rsplit('\\').next().unwrap_or(&who));
                person_line(&format!("admin-access-{key}-{n}"), &label, "", "")
                    .child(
                        remove_button(SharedString::from(format!("admin-access-{key}-remove-{n}"))).on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| this.revoke(right, who.clone(), cx)),
                        ),
                    )
                    .into_any_element()
            }))
            .into_any_element()
    }

    fn contact_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let contact = self.chosen_contact()?;
        let name = shown(&contact.display_name, &contact.name);
        Some(
            card("admin-contact-card")
                .child(header(
                    look::avatar(&name, &contact.external, 64.).into_any_element(),
                    &name,
                    &contact.external,
                    Some("Contato de email"),
                ))
                .child(
                    actions()
                        .child(
                            look::plain_button("admin-edit", "Editar")
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.edit(window, cx))),
                        )
                        .child(look::plain_button("admin-delete", "Excluir").on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.ask(Question::DeleteContact, cx)),
                        )),
                )
                .child(
                    section("Propriedades")
                        .child(entry("admin-contact-alias", "Alias", &contact.alias, false))
                        .child(entry(
                            "admin-contact-external",
                            "Endereço externo",
                            &contact.external,
                            false,
                        ))
                        .child(entry(
                            "admin-contact-hidden",
                            "Oculto das listas",
                            yes_no(contact.hidden),
                            false,
                        ))
                        .child(entry("admin-contact-unit", "Unidade", &contact.unit, false)),
                )
                .into_any_element(),
        )
    }

    #[expect(clippy::too_many_lines, reason = "the card reads top to bottom as it is drawn")]
    fn user_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let user = self.chosen_user()?;
        let name = shown(&user.display_name, &user.name);
        let state = match (user.enabled, user.locked) {
            (false, _) => "Conta desativada",
            (true, true) => "Conta bloqueada",
            (true, false) => "Conta ativa",
        };
        let groups: AnyElement = if user.groups.is_empty() {
            quiet("Não está em nenhum grupo.")
        } else {
            let mut groups: Vec<String> = user.groups.clone();
            groups.sort_by_key(|g| leaf(g).to_lowercase());
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .children(groups.into_iter().enumerate().map(|(n, dn)| {
                    person_line(&format!("admin-user-group-{n}"), &leaf(&dn), "", "")
                        .child(
                            remove_button(SharedString::from(format!("admin-user-group-remove-{n}"))).on_click(
                                cx.listener(move |this, _: &ClickEvent, _, cx| this.leave_group(dn.clone(), cx)),
                            ),
                        )
                        .into_any_element()
                }))
                .into_any_element()
        };
        let details = [
            ("admin-user-title", "Cargo", &user.title),
            ("admin-user-department", "Departamento", &user.department),
            ("admin-user-company", "Empresa", &user.company),
            ("admin-user-office", "Escritório", &user.office),
            ("admin-user-phone", "Telefone", &user.phone),
            ("admin-user-mobile", "Celular", &user.mobile),
            ("admin-user-description", "Descrição", &user.description),
        ];
        let (enabled, locked) = (user.enabled, user.locked);
        Some(
            card("admin-user-card")
                .child(header(
                    look::avatar(&name, &user.mail, 64.).into_any_element(),
                    &name,
                    if user.mail.is_empty() {
                        &user.user_principal
                    } else {
                        &user.mail
                    },
                    Some(state),
                ))
                .child(
                    actions()
                        .child(
                            look::plain_button("admin-edit", "Editar")
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.edit(window, cx))),
                        )
                        .child(
                            look::plain_button("admin-reset", "Redefinir senha")
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.open_reset(window, cx))),
                        )
                        .when(locked, |a| {
                            a.child(
                                look::plain_button("admin-unlock", "Desbloquear")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.unlock(cx))),
                            )
                        })
                        .child(if enabled {
                            look::plain_button("admin-enable", "Desativar").on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.ask(Question::DisableUser, cx)),
                            )
                        } else {
                            look::plain_button("admin-enable", "Ativar")
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.set_enabled(true, cx)))
                        }),
                )
                .child(
                    section("Conta")
                        .child(entry("admin-user-account", "Logon", &user.account, false))
                        .child(entry("admin-user-upn", "UPN", &user.user_principal, false))
                        .child(entry(
                            "admin-user-last-logon",
                            "Último logon",
                            &when(user.last_logon),
                            true,
                        ))
                        .child(entry(
                            "admin-user-password-set",
                            "Senha definida em",
                            &when(user.password_set),
                            true,
                        ))
                        .child(entry(
                            "admin-user-never-expires",
                            "Senha nunca expira",
                            yes_no(user.never_expires),
                            false,
                        ))
                        .child(entry(
                            "admin-user-must-change",
                            "Troca no próximo logon",
                            yes_no(user.must_change),
                            false,
                        ))
                        .child(entry("admin-user-created", "Criada em", &made(user.created), true)),
                )
                .when(details.iter().any(|(_, _, value)| !value.is_empty()), |card| {
                    card.child(
                        section("Organização").children(details.iter().filter(|(_, _, v)| !v.is_empty()).map(
                            |(id, label, value)| {
                                entry(
                                    id,
                                    label,
                                    value,
                                    *id == "admin-user-phone" || *id == "admin-user-mobile",
                                )
                            },
                        )),
                    )
                })
                .child(
                    section_with(
                        format!("Grupos ({})", user.groups.len()),
                        Some(Self::add_button(
                            "admin-user-group-add",
                            "Adicionar a um grupo",
                            Pick::Group,
                            cx,
                        )),
                    )
                    .children(self.picker_for(Pick::Group, cx))
                    .child(groups),
                )
                .into_any_element(),
        )
    }

    /// The small button that opens a picker.
    fn add_button(id: impl Into<SharedString>, label: &'static str, pick: Pick, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id(id.into())
            .test_support()
            .aria_label(label)
            .flex()
            .items_center()
            .gap(px(4.))
            .px(px(8.))
            .h(px(24.))
            .rounded_full()
            .text_size(px(12.))
            .text_color(rgb(look::BLUE))
            .cursor_pointer()
            .hover(|b| b.bg(rgba(0x2f6bff1a)))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.open_picker(pick, window, cx)))
            .child(icon("plus", look::BLUE, 12.))
            .child(label)
            .into_any_element()
    }

    /// The picker's search and what it found, when it is open for `pick`.
    fn picker_for(&self, pick: Pick, cx: &mut Context<Self>) -> Option<AnyElement> {
        let picker = self.picker.as_ref().filter(|p| p.pick == pick)?;
        let typed = !picker.input.read(cx).value().trim().is_empty();
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .p(px(8.))
                .rounded(px(12.))
                .border_1()
                .border_color(rgba(0x2f6bff40))
                .bg(rgba(0x2f6bff08))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(icon("search", look::MUTED, 14.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&picker.input).id("admin-picker-search").appearance(false)),
                        )
                        .child(
                            remove_button("admin-picker-close".into())
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close_picker(cx))),
                        ),
                )
                .when(typed && picker.found.is_empty(), |p| {
                    p.child(quiet("Nada encontrado ainda."))
                })
                .children(picker.found.iter().enumerate().map(|(n, found)| {
                    let chosen = found.clone();
                    div()
                        .id(SharedString::from(format!("admin-picker-{n}")))
                        .test_support()
                        .aria_label(found.name.clone())
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .px(px(8.))
                        .py(px(6.))
                        .rounded(px(9.))
                        .cursor_pointer()
                        .hover(|r| r.bg(rgba(0x2f6bff1a)))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.choose(chosen.clone(), cx)))
                        .child(look::avatar(&found.name, &found.detail, 24.))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .child(div().truncate().child(found.name.clone()))
                                .when(!found.detail.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .truncate()
                                            .text_size(px(11.5))
                                            .text_color(rgb(look::MUTED))
                                            .child(found.detail.clone()),
                                    )
                                }),
                        )
                        .into_any_element()
                }))
                .into_any_element(),
        )
    }
}

/// The scrolling column a card is drawn in.
fn card(id: &'static str) -> gpui_kit::Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .px(px(32.))
        .py(px(28.))
        .gap(px(22.))
}

/// The card's head: the picture, the name, the address and what kind of item it is.
fn header(picture: AnyElement, name: &str, address: &str, kind: Option<&str>) -> Div {
    div().flex().items_center().gap(px(16.)).child(picture).child(
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .gap(px(2.))
            .child(
                div()
                    .id("admin-card-name")
                    .test_support()
                    .aria_label(name.to_owned())
                    .text_size(px(20.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name.to_owned()),
            )
            .when(!address.is_empty(), |d| {
                d.child(
                    div()
                        .id("admin-card-address")
                        .test_support()
                        .aria_label(address.to_owned())
                        .text_size(px(13.))
                        .text_color(rgb(look::LABEL))
                        .child(address.to_owned()),
                )
            })
            .when_some(kind, |d, kind| {
                d.child(
                    div()
                        .id("admin-card-kind")
                        .test_support()
                        .aria_label(kind.to_owned())
                        .text_size(px(12.))
                        .text_color(rgb(look::MUTED))
                        .child(kind.to_owned()),
                )
            }),
    )
}

fn actions() -> Div {
    div().flex().flex_wrap().gap(px(8.))
}

fn section(title: &'static str) -> Div {
    div().flex().flex_col().gap(px(6.)).child(look::heading(title))
}

/// A section whose heading has a button at its end.
fn section_with(title: String, button: Option<AnyElement>) -> Div {
    div().flex().flex_col().gap(px(6.)).child(
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(
                div()
                    .flex_1()
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(look::MUTED))
                    .child(title),
            )
            .children(button),
    )
}

/// One line of a section: what it is, then its value; numbers in the mono font.
fn entry(id: &str, kind: &'static str, value: &str, numbers: bool) -> AnyElement {
    let value = if value.is_empty() { "—" } else { value };
    div()
        .flex()
        .items_baseline()
        .gap(px(10.))
        .child(
            div()
                .w(px(150.))
                .flex_none()
                .text_size(px(12.))
                .text_color(rgb(look::MUTED))
                .child(kind),
        )
        .child(
            div()
                .id(SharedString::from(id.to_owned()))
                .test_support()
                .aria_label(value.to_owned())
                .min_w_0()
                .text_size(px(13.5))
                .when(numbers, |d| d.font_family(look::MONO).text_size(px(12.5)))
                .child(value.to_owned()),
        )
        .into_any_element()
}

/// A name in a list: a member, a delegate, a group; the caller adds its ✕.
fn person_line(id: &str, name: &str, address: &str, kind: &str) -> gpui_kit::Stateful<Div> {
    div()
        .id(SharedString::from(id.to_owned()))
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(6.))
        .py(px(5.))
        .rounded(px(9.))
        .hover(|r| r.bg(rgba(0x1428500b)))
        .child(look::avatar(name, if address.is_empty() { name } else { address }, 26.))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .id(SharedString::from(format!("{id}-name")))
                        .test_support()
                        .aria_label(name.to_owned())
                        .truncate()
                        .child(name.to_owned()),
                )
                .when(!address.is_empty(), |d| {
                    d.child(
                        div()
                            .truncate()
                            .text_size(px(11.5))
                            .text_color(rgb(look::MUTED))
                            .child(address.to_owned()),
                    )
                }),
        )
        .when(!kind.is_empty(), |line| {
            line.child(
                div()
                    .flex_none()
                    .text_size(px(11.))
                    .text_color(rgb(look::MUTED))
                    .child(kind.to_owned()),
            )
        })
}

/// The ✕ that takes something away.
fn remove_button(id: SharedString) -> gpui_kit::base::ObservedElement<gpui_kit::Stateful<Div>> {
    div()
        .id(id)
        .test_support()
        .aria_label("Remover")
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(24.))
        .rounded(px(7.))
        .cursor_pointer()
        .hover(|b| b.bg(rgba(0xef44441f)))
        .child(icon("close", look::MUTED, 12.))
}

/// A grey line where a list has nothing, or is still being read.
fn quiet(text: &str) -> AnyElement {
    div()
        .py(px(4.))
        .text_size(px(12.5))
        .text_color(rgb(look::MUTED))
        .child(text.to_owned())
        .into_any_element()
}

fn yes_no(value: bool) -> &'static str {
    if value { "Sim" } else { "Não" }
}

const fn restriction(restriction: Restriction) -> &'static str {
    match restriction {
        Restriction::Open => "Aberto",
        Restriction::Closed => "Fechado",
        Restriction::ApprovalRequired => "Aprovação do proprietário",
    }
}

/// A quota as the card writes it: Exchange's size without the byte count, "sem limite" when there is none.
fn quota_text(written: &str) -> String {
    let size = written.split(" (").next().unwrap_or_default().trim();
    if size.is_empty() || size.eq_ignore_ascii_case("Unlimited") {
        "sem limite".to_owned()
    } else {
        size.to_owned()
    }
}

/// The addresses besides the primary one, plain and joined.
fn others(addresses: &[String], primary: &str) -> String {
    addresses
        .iter()
        .filter(|a| a.starts_with("smtp:"))
        .map(|a| a.trim_start_matches("smtp:"))
        .filter(|a| !a.eq_ignore_ascii_case(primary))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Exchange's kind of recipient, in Portuguese.
fn kind_label(kind: &str) -> String {
    match kind {
        "UserMailbox" => "Caixa".to_owned(),
        "SharedMailbox" => "Compartilhada".to_owned(),
        "RoomMailbox" => "Sala".to_owned(),
        "EquipmentMailbox" => "Equipamento".to_owned(),
        "MailContact" => "Contato".to_owned(),
        "MailUser" => "Usuário de email".to_owned(),
        "MailUniversalDistributionGroup" => "Grupo".to_owned(),
        "MailUniversalSecurityGroup" => "Grupo de segurança".to_owned(),
        other => other.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quota_without_a_limit_says_so() {
        assert_eq!(
            [quota_text("Unlimited"), quota_text("2 GB (2,147,483,648 bytes)")],
            ["sem limite", "2 GB"]
        );
    }

    #[test]
    fn the_other_addresses_leave_out_the_primary_and_the_rest() {
        assert_eq!(
            others(
                &[
                    "SMTP:ana@exemplo.com.br".to_owned(),
                    "smtp:ana.souza@exemplo.com.br".to_owned(),
                    "X500:/o=Exemplo".to_owned(),
                ],
                "ana@exemplo.com.br"
            ),
            "ana.souza@exemplo.com.br"
        );
    }
}
