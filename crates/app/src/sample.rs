//! A fixed inbox, used until PMail reads a real account. The text it shows is Brazilian Portuguese.

use pmail_core::{Attachment, Category, Group, Message, Placement, Section, Sender};

/// One sample message, written as constants: [`inbox`] turns each into a [`Message`].
struct Sample {
    id: &'static str,
    name: &'static str,
    address: &'static str,
    subject: &'static str,
    time: &'static str,
    date: &'static str,
    unread: bool,
    section: Section,
    account: &'static str,
    category: Category,
    /// The group's id, or empty for a loose message.
    group: &'static str,
    vip: bool,
    flagged: bool,
    body: &'static str,
    /// What the list shows under the subject; empty uses the body's first line.
    preview: &'static str,
    summary: &'static str,
    replies: &'static [&'static str],
    /// Name and size, or two empty strings.
    attachment: (&'static str, &'static str),
}

/// The fields most messages share: each sample entry writes only what differs.
const BASE: Sample = Sample {
    id: "",
    name: "",
    address: "",
    subject: "",
    time: "",
    date: "",
    unread: false,
    section: Section::Today,
    account: "Pessoal",
    category: Category::Primary,
    group: "",
    vip: false,
    flagged: false,
    body: "",
    preview: "",
    summary: "",
    replies: &[],
    attachment: ("", ""),
};

const MESSAGES: [Sample; 16] = [
    Sample {
        id: "1",
        name: "Marina Costa",
        address: "marina@estudiocosta.com.br",
        subject: "Proposta revisada do contrato",
        time: "09:42",
        date: "12/12/2026 · 09:42",
        section: Section::Priority,
        account: "Trabalho",
        vip: true,
        body: "Oi! Tudo bem?\n\nSegue a versão do contrato com os ajustes que combinamos na reunião de terça. Mudei o prazo de entrega para 45 dias, dividi o pagamento em duas parcelas e incluí a cláusula de revisão anual que você sugeriu.\n\nSe estiver tudo certo, consigo mandar para o cliente assinar na quarta de manhã. Qualquer ajuste, me avisa por aqui mesmo.\n\nAbraço,\nMarina",
        preview: "Segue a versão do contrato com os ajustes que combinamos na reunião de terça.",
        summary: "Marina enviou o contrato com as três mudanças pedidas: prazo de entrega em 45 dias, pagamento em duas parcelas e cláusula de revisão anual. Ela precisa da sua resposta até quarta para fechar com o cliente.",
        replies: &["Aprovar as mudanças", "Pedir mais um dia", "Marcar uma ligação"],
        attachment: ("Contrato-revisado-v3.pdf", "284 KB"),
        ..BASE
    },
    Sample {
        id: "2",
        name: "Rafael Alves",
        address: "rafael.alves@empresa.example",
        subject: "Reunião de sexta mudou para 15h",
        time: "08:15",
        date: "12/12/2026 · 08:15",
        unread: true,
        section: Section::Priority,
        account: "Trabalho",
        body: "Conseguimos a sala grande, mas só à tarde. Pode ser às 15h?\n\nLevo o projetor e a pauta impressa.\n\nRafael",
        replies: &["Pode ser às 15h", "Prefiro manter de manhã"],
        ..BASE
    },
    Sample {
        id: "3",
        name: "Mãe",
        address: "mae@familia.example",
        subject: "Almoço de domingo",
        time: "07:58",
        date: "12/12/2026 · 07:58",
        unread: true,
        section: Section::Priority,
        vip: true,
        body: "Vou fazer aquela lasanha, confirma quem vem?\n\nBeijos",
        replies: &["Eu vou", "Vamos em três"],
        ..BASE
    },
    Sample {
        id: "4",
        name: "Banco Exemplo",
        address: "avisos@banco.example",
        subject: "Sua fatura de dezembro chegou",
        time: "06:30",
        date: "12/12/2026 · 06:30",
        unread: true,
        category: Category::Transactions,
        body: "Valor de R$ 1.284,90 com vencimento em 20/12.\n\nPague pelo app ou pelo código de barras.",
        attachment: ("Fatura-dezembro.pdf", "112 KB"),
        ..BASE
    },
    Sample {
        id: "5",
        name: "GitHub",
        address: "noreply@github.example",
        subject: "[expo/exact] Nova resposta na sua issue",
        time: "22:10",
        date: "11/12/2026 · 22:10",
        section: Section::Yesterday,
        account: "Projetos",
        body: "charlie comentou: obrigado pelo relato, conseguimos reproduzir no Wayland.\n\nVamos olhar a superfície com transparência na próxima rodada.",
        ..BASE
    },
    Sample {
        id: "6",
        name: "Luana Souza",
        address: "luana.souza@gmail.example",
        subject: "Fotos da viagem",
        time: "19:04",
        date: "11/12/2026 · 19:04",
        section: Section::Yesterday,
        body: "Separei as melhores, tem umas 40 no álbum.\n\nDepois me diz quais você quer imprimir.",
        attachment: ("Viagem-selecao.zip", "48 MB"),
        ..BASE
    },
    Sample {
        id: "7",
        name: "Loja Exemplo",
        address: "pedidos@lojaexemplo.com.br",
        subject: "Seu pedido foi enviado",
        time: "10:05",
        date: "12/12/2026 · 10:05",
        unread: true,
        category: Category::Shopping,
        body: "Boa notícia! O pedido #48213 saiu do centro de distribuição e chega em até 3 dias úteis.\n\nAcompanhe pelo código de rastreio BR482130097.",
        ..BASE
    },
    Sample {
        id: "8",
        name: "Clara Mendes",
        address: "clara@textoclaro.com.br",
        subject: "Revisão do texto do site",
        time: "09:10",
        date: "12/12/2026 · 09:10",
        account: "Projetos",
        body: "Revisei as cinco páginas. As mudanças maiores estão na página de preços, que estava longa demais.\n\nMarquei em amarelo o que precisa da sua decisão.\n\nClara",
        summary: "Clara revisou as cinco páginas do site. A página de preços foi encurtada e há trechos marcados que dependem da sua decisão.",
        replies: &["Obrigado, vou olhar hoje", "Podemos conversar amanhã?"],
        attachment: ("Site-revisado.docx", "96 KB"),
        ..BASE
    },
    Sample {
        id: "9",
        name: "GitHub",
        address: "noreply@github.example",
        subject: "Revisão solicitada em pmail/app",
        time: "10:18",
        date: "12/12/2026 · 10:18",
        unread: true,
        account: "Projetos",
        group: "notifications",
        body: "Bruno pediu sua revisão no pull request #12: nova tela de busca.",
        ..BASE
    },
    Sample {
        id: "10",
        name: "Agenda",
        address: "agenda@calendario.example",
        subject: "Lembrete: dentista amanhã às 15h",
        time: "08:00",
        date: "12/12/2026 · 08:00",
        group: "notifications",
        body: "Consulta com a Dra. Paula amanhã, 13/12, às 15h.\n\nRua das Flores, 120, sala 3.",
        ..BASE
    },
    Sample {
        id: "11",
        name: "Banco Exemplo",
        address: "avisos@banco.example",
        subject: "Você recebeu um Pix de R$ 250,00",
        time: "07:21",
        date: "12/12/2026 · 07:21",
        category: Category::Transactions,
        group: "notifications",
        body: "Pix recebido de Pedro Lima: R$ 250,00.\n\nO valor já está disponível na sua conta.",
        ..BASE
    },
    Sample {
        id: "12",
        name: "This Week in Rust",
        address: "twir@this-week-in-rust.example",
        subject: "This Week in Rust 630",
        time: "05:00",
        date: "12/12/2026 · 05:00",
        account: "Projetos",
        category: Category::Updates,
        group: "newsletters",
        body: "Notícias da semana: novidades do compilador, crates em destaque e vagas.\n\nCrate da semana: um cliente IMAP assíncrono.",
        ..BASE
    },
    Sample {
        id: "13",
        name: "Blog da Expo",
        address: "blog@expo.example",
        subject: "Exact: o que mudou em dezembro",
        time: "04:30",
        date: "12/12/2026 · 04:30",
        account: "Projetos",
        category: Category::Updates,
        group: "newsletters",
        body: "Transições entre telas no Windows, gestos no Android e um novo inspetor de layout.",
        ..BASE
    },
    Sample {
        id: "14",
        name: "Loja Exemplo",
        address: "ofertas@lojaexemplo.com.br",
        subject: "Ofertas de fim de ano",
        time: "03:00",
        date: "12/12/2026 · 03:00",
        category: Category::Shopping,
        group: "newsletters",
        body: "Até 40% de desconto em eletrônicos e frete grátis acima de R$ 199.",
        ..BASE
    },
    Sample {
        id: "15",
        name: "Azul do Sul",
        address: "reservas@azuldosul.example",
        subject: "Viagem confirmada para Recife",
        time: "18:27",
        date: "11/12/2026 · 18:27",
        section: Section::Yesterday,
        category: Category::Transactions,
        flagged: true,
        body: "Seu voo AS 3021 sai de São Paulo em 20/12 às 07:40 e chega em Recife às 10:55.\n\nLocalizador: QX7M2P.",
        summary: "Voo AS 3021 em 20/12, saída 07:40 de São Paulo e chegada 10:55 em Recife. Localizador QX7M2P.",
        attachment: ("Cartao-de-embarque.pdf", "1,1 MB"),
        ..BASE
    },
    Sample {
        id: "16",
        name: "Pedro Lima",
        address: "pedro.lima@gmail.example",
        subject: "Churrasco no sábado",
        time: "16:40",
        date: "11/12/2026 · 16:40",
        section: Section::Yesterday,
        flagged: true,
        body: "Fechado para sábado às 13h lá em casa. Cada um leva uma bebida.\n\nMandei o Pix da sua parte da carne.",
        replies: &["Fechado, levo cerveja", "Chego mais tarde"],
        ..BASE
    },
];

/// The sample inbox, newest first within each section.
#[must_use]
pub fn inbox() -> Vec<Message> {
    MESSAGES
        .iter()
        .map(|m| Message {
            id: m.id.into(),
            from: Sender {
                name: m.name.into(),
                address: m.address.into(),
            },
            account: m.account.into(),
            subject: m.subject.into(),
            preview: if m.preview.is_empty() {
                m.body.lines().next().unwrap_or_default()
            } else {
                m.preview
            }
            .into(),
            body: m.body.into(),
            time: m.time.into(),
            date: m.date.into(),
            // The sample lists in its own order.
            received: 0,
            section: m.section,
            category: m.category,
            group: non_empty(m.group),
            unread: m.unread,
            vip: m.vip,
            flagged: m.flagged,
            summary: non_empty(m.summary),
            replies: m.replies.iter().map(|&r| r.into()).collect(),
            reply_to: String::new(),
            attachment: non_empty(m.attachment.0).map(|name| Attachment {
                id: name.clone(),
                name,
                size: m.attachment.1.into(),
            }),
        })
        .collect()
}

/// The sample's collapsed groups.
#[must_use]
pub fn groups() -> Vec<Group> {
    vec![
        Group {
            id: "notifications".into(),
            title: "Notificações".into(),
            placement: Placement::BeforeToday,
        },
        Group {
            id: "newsletters".into(),
            title: "Newsletters".into(),
            placement: Placement::AfterToday,
        },
    ]
}

fn non_empty(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.into())
}
