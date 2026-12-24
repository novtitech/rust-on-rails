# 0482. Porta e credenciais do SMTP no compose do Coolify

- **Status:** Proposta
- **Data:** 2026-12-24
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0023](0023-mailer.md), [ADR 0467](0467-deploy-coolify.md), [ADR 0470](0470-email-no-compose-do-coolify.md)

## Contexto

O compose gerado por `rors deploy coolify --eject compose` leva o SMTP de um app com `.mailer()` (ADR 0470). O remetente e o servidor viram variáveis obrigatórias (`${…:?}`) quando a configuração versionada não os tem. A porta, o usuário e a senha ficaram de fora: o cabeçalho do compose ensinava a acrescentar a senha à mão.

Na prática, quase todo SMTP de fora pede autenticação, e muitos usam a porta 465 ou 2525. Quem faz o deploy só descobria isso quando o primeiro e-mail falhava, porque o Coolify mostra na aba "Environment Variables" só as variáveis que o compose cita. O ADR 0470 deixou isso para depois.

## Decisão

1. **Mais três chaves viram variáveis**, nas mesmas condições do remetente e do servidor: só num app com `.mailer()`, sem `--with-mailpit`, e só quando a chave não tem valor em `config/production.toml`, `config/default.toml` ou `rors.toml`:
   - `RORS__MAILER__SMTP__PORT=${RORS__MAILER__SMTP__PORT:-587}`, com o padrão do framework;
   - `RORS__MAILER__SMTP__USERNAME=${RORS__MAILER__SMTP__USERNAME:-}`;
   - `RORS__MAILER__SMTP__PASSWORD=${RORS__MAILER__SMTP__PASSWORD:-}`.
2. **São opcionais.** Vazios, o usuário e a senha valem como ausentes: um SMTP sem autenticação, como um relay da rede interna. A senha nunca é escrita no arquivo, só a variável.
3. **Uma porta definida no arquivo conta como configurada.** A conferência da configuração versionada passa a reconhecer números, além de textos e listas.
4. **O cabeçalho do compose** deixa de citar o SMTP entre os segredos a acrescentar à mão.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Usuário e senha obrigatórios (`:?`) | Um relay interno sem autenticação é uso legítimo, e o Coolify pediria um valor que não existe. |
| Deixar como estava, só no cabeçalho | A aba "Environment Variables" só mostra o que o compose cita, e o primeiro e-mail falhava em produção. |
| A porta sem padrão (`${…:-}`) | Uma porta vazia não é um número, e o boot falharia ao ler a configuração. |

## Consequências

- O Coolify mostra a porta, o usuário e a senha para preencher, e quem faz o deploy vê o que o servidor de e-mail precisa.
- Conferido com `docker compose config`: sem as variáveis, a porta fica `"587"`, e o usuário e a senha ficam `""`, que a configuração lê como 587 e sem autenticação.
- Um compose já gerado não muda. Para ganhar as variáveis, gere de novo ou acrescente as linhas.

## Fora deste incremento

- Detectar o mailer pelo app compilado, em vez de procurar no `src/lib.rs` (ADR 0470).
