# Pmail

Cliente de e-mail pessoal feito com o [Exact](https://github.com/expo/exact), o framework de apps em Rust da Expo, para Linux (Wayland), Windows, Android e iOS.

O projeto tem dois objetivos:

1. Um cliente de e-mail com o que eu uso: caixa unificada (pessoal e trabalho), regras e automação, e IA na caixa.
2. Testar o Exact num app real. Ele ainda é pré-1.0, e quando algo quebra a ideia é corrigir no próprio Exact e abrir PR no repositório oficial, não contornar.

## Estado

Em spike: a primeira etapa é um app mínimo que conecta por IMAP, lista a caixa de entrada e abre um e-mail HTML nas quatro plataformas.

## Contas suportadas (planejado)

- IMAP/SMTP genérico
- Gmail
- Microsoft 365 / Exchange

## Organização

O trabalho fica nas [issues](https://github.com/WSjunior/Pmail/issues) e no board do projeto:

- `pmail`: trabalho do cliente.
- `exact`: problema encontrado no Exact, com a reprodução mínima e o link para a issue ou PR em `expo/exact`.
- `linux`, `android`, `ios`, `windows`: plataforma afetada.

## Licença

[MIT](LICENSE)
