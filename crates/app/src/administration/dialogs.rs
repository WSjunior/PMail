//! The dialogs over the screen: the question before a change that cannot be undone, Redefinir senha, and the
//! password just set, shown once with Copiar.

use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, ClickEvent, Context, Div, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div, px, rgb, rgba,
};

use super::{AdminView, Question, shown};
use crate::look;

impl AdminView {
    pub(super) fn question_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(question) = self.question else {
            return div().into_any_element();
        };
        let (title, text, confirm, second): (&str, String, &str, Option<&str>) = match question {
            Question::DeleteGroup => {
                let name = self
                    .chosen_group()
                    .map_or_else(String::new, |g| shown(&g.display_name, &g.name));
                (
                    "Excluir grupo",
                    format!("Tem certeza que quer excluir o grupo {name}? Os membros continuam, só o grupo some."),
                    "Excluir",
                    None,
                )
            }
            Question::DeleteContact => {
                let name = self
                    .chosen_contact()
                    .map_or_else(String::new, |c| shown(&c.display_name, &c.name));
                (
                    "Excluir contato",
                    format!("Tem certeza que quer excluir o contato {name}?"),
                    "Excluir",
                    None,
                )
            }
            Question::RemoveMailbox => {
                let name = self
                    .chosen_mailbox()
                    .map_or_else(String::new, |m| shown(&m.display_name, &m.name));
                (
                    "Desativar ou excluir caixa",
                    format!(
                        "Desativar tira a caixa de {name} e guarda a conta no AD; o Exchange mantém os itens por um \
                         tempo. Excluir apaga a caixa e a conta do AD."
                    ),
                    "Desativar caixa",
                    Some("Excluir caixa e conta"),
                )
            }
            Question::DisableUser => {
                let name = self
                    .chosen_user()
                    .map_or_else(String::new, |u| shown(&u.display_name, &u.name));
                (
                    "Desativar conta",
                    format!("Tem certeza que quer desativar a conta de {name}? Ela não entra mais até ser ativada."),
                    "Desativar",
                    None,
                )
            }
        };
        shade("admin-question-shade")
            .child(
                dialog("admin-question")
                    .child(dialog_title(title))
                    .child(
                        div()
                            .id("admin-question-text")
                            .test_support()
                            .aria_label(text.clone())
                            .text_size(px(13.))
                            .text_color(rgb(look::LABEL))
                            .child(text),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .pt(px(6.))
                            .child(
                                look::plain_button("admin-question-cancel", "Cancelar")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.cancel_question(cx))),
                            )
                            .when_some(second, |row, second| {
                                row.child(
                                    look::plain_button("admin-question-also", second)
                                        .text_color(rgb(0xb91c1c))
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.answer(true, cx))),
                                )
                            })
                            .child(
                                look::accent_button("admin-question-confirm", confirm)
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.answer(false, cx))),
                            ),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn reset_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(resetting) = &self.resetting else {
            return div().into_any_element();
        };
        let name = self
            .chosen_user()
            .map_or_else(String::new, |u| shown(&u.display_name, &u.name));
        let locked = self.chosen_user().is_some_and(|u| u.locked);
        shade("admin-reset-shade")
            .child(
                dialog("admin-reset")
                    .child(dialog_title("Redefinir senha"))
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(rgb(look::LABEL))
                            .child(format!("A nova senha de {name}.")),
                    )
                    .child(look::field(&resetting.password, "admin-reset-password"))
                    .child(
                        Checkbox::new("admin-reset-must-change")
                            .label("O usuário deve alterar a senha no próximo logon")
                            .checked(resetting.must_change)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                if let Some(resetting) = &mut this.resetting {
                                    resetting.must_change = *checked;
                                }
                                cx.notify();
                            })),
                    )
                    .when(locked, |d| {
                        d.child(
                            Checkbox::new("admin-reset-unlock")
                                .label("Desbloquear a conta do usuário")
                                .checked(resetting.unlock)
                                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                    if let Some(resetting) = &mut this.resetting {
                                        resetting.unlock = *checked;
                                    }
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .pt(px(6.))
                            .child(
                                look::plain_button("admin-reset-cancel", "Cancelar")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.cancel_reset(cx))),
                            )
                            .child(
                                look::accent_button("admin-reset-confirm", "Redefinir")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.reset(cx))),
                            ),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn secret_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(secret) = &self.secret else {
            return div().into_any_element();
        };
        shade("admin-secret-shade")
            .child(
                dialog("admin-secret")
                    .child(dialog_title("Senha definida"))
                    .child(div().text_size(px(13.)).text_color(rgb(look::LABEL)).child(format!(
                        "A senha de {} é esta. Ela não aparece de novo: copie e passe adiante.",
                        secret.who
                    )))
                    .child(
                        div()
                            .id("admin-secret-password")
                            .test_support()
                            .aria_label(secret.password.clone())
                            .px(px(14.))
                            .py(px(10.))
                            .rounded(px(10.))
                            .bg(rgba(0x1428500b))
                            .font_family(look::MONO)
                            .text_size(px(15.))
                            .child(secret.password.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .pt(px(6.))
                            .child(
                                look::plain_button(
                                    "admin-secret-copy",
                                    if secret.copied { "Copiada" } else { "Copiar" },
                                )
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.copy_secret(cx))),
                            )
                            .child(
                                look::accent_button("admin-secret-close", "Fechar")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close_secret(cx))),
                            ),
                    ),
            )
            .into_any_element()
    }
}

/// The grey over the screen a dialog stands on.
fn shade(id: &'static str) -> gpui_kit::Stateful<Div> {
    div()
        .id(id)
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgba(0x0f172a33))
        .occlude()
}

fn dialog(id: &'static str) -> gpui_kit::Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_col()
        .gap(px(10.))
        .w(px(460.))
        .p(px(22.))
        .rounded(px(16.))
        .bg(rgb(0xffffff))
        .shadow(vec![look::shadow(24., 48., -12., 0x0f172a59)])
}

fn dialog_title(title: &str) -> AnyElement {
    div()
        .text_size(px(16.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(title.to_owned())
        .into_any_element()
}
