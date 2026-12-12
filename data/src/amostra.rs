//! Caixa de entrada fixa, usada até o PMail ler uma conta de verdade.

use crate::shapes::Message;

struct Amostra {
    id: &'static str,
    nome: &'static str,
    endereco: &'static str,
    assunto: &'static str,
    data: &'static str,
    nao_lida: bool,
    corpo: &'static str,
}

const MENSAGENS: [Amostra; 3] = [
    Amostra {
        id: "1",
        nome: "Equipe PMail",
        endereco: "ola@pmail.example",
        assunto: "Bem-vindo ao PMail",
        data: "12/12/2026",
        nao_lida: true,
        corpo: "Esta é a caixa de entrada de exemplo.\n\nQuando a conta IMAP estiver configurada, as mensagens reais aparecem aqui.",
    },
    Amostra {
        id: "2",
        nome: "Banco Exemplo",
        endereco: "avisos@banco.example",
        assunto: "Sua fatura de dezembro chegou",
        data: "11/12/2026",
        nao_lida: true,
        corpo: "A fatura de dezembro está disponível.\n\nValor: R$ 1.234,56\nVencimento: 20/12/2026",
    },
    Amostra {
        id: "3",
        nome: "GitHub",
        endereco: "noreply@github.example",
        assunto: "[expo/exact] Nova resposta na sua issue",
        data: "10/12/2026",
        nao_lida: false,
        corpo: "Um mantenedor respondeu à issue que você abriu.",
    },
];

/// As mensagens da caixa de entrada, da mais nova para a mais antiga.
pub fn caixa_de_entrada() -> Vec<Message> {
    MENSAGENS
        .iter()
        .map(|m| Message {
            id: m.id.into(),
            from_name: m.nome.into(),
            from_address: m.endereco.into(),
            subject: m.assunto.into(),
            preview: m.corpo.lines().next().unwrap_or_default().into(),
            date: m.data.into(),
            unread: m.nao_lida,
            body: m.corpo.into(),
        })
        .collect()
}
