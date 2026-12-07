# 0051. `rors server` recompila ao salvar sem fechar a porta (M6.15)

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/03 §3.7](../03-arquitetura-interna.md), [docs/07](../07-cli.md), [docs/13](../13-roadmap.md), [ADR 0038](0038-rors-proxy.md)

## Contexto

O MVP (docs/13 §13.3) pede um `rors server` com "reinício rápido com socket preservado". O docs/03 §3.7 descreve a ideia: depois de uma mudança estrutural, o navegador não perde a conexão.

Hoje o `rors server` só roda `cargo run -- serve`. A cada mudança, a pessoa (ou o agente) para o servidor, recompila e sobe de novo, e o navegador mostra "conexão recusada" nesse meio-tempo.

O docs/03 cita o `listenfd`, que passa o socket de um processo para o outro. Isso exige herdar o descritor no processo filho (`dup2` antes do `exec`) ou mandá-lo por `SCM_RIGHTS`. Em Rust estável, as duas formas precisam de `unsafe` ou de uma dependência com `unsafe`, e o workspace proíbe `unsafe`. Também não funcionariam no Windows do mesmo jeito.

## Decisão

1. **A CLI fica com a porta e repassa as conexões.**
   - O `rors server` escuta no endereço da aplicação: `server.host` e `server.port`, lidos de `config show --json` do próprio binário, ou `--port`.
   - A aplicação roda numa porta local livre, com `RORS__SERVER__HOST=127.0.0.1` e `RORS__SERVER__PORT`.
   - Cada conexão é copiada byte a byte nos dois sentidos, por threads do `std`. O TLS do servidor embutido, se ligado, passa intacto.
   - Enquanto a aplicação nova sobe, uma conexão nova espera até 120 s em vez de receber "conexão recusada". Assim, a porta que o navegador usa não fecha nos reinícios.
2. **Recompila ao salvar.**
   - A CLI varre `src/`, `config/`, `db/migrations/`, `db/schema.rs`, `build.rs`, `Cargo.toml` e `Cargo.lock` a cada 400 ms, comparando data e tamanho.
   - `web/` fica com o Vite, e o banco de desenvolvimento não é observado.
   - Depois de uma mudança, espera 250 ms sem novas mudanças e roda `cargo build`, com os erros do compilador no terminal.
   - O binário vem das mensagens JSON do `cargo`.
3. **Só troca o que compila.**
   - Se o `cargo build` falhar, a versão anterior continua atendendo, e a CLI avisa.
   - Se compilar, a CLI pede o desligamento gracioso e sobe o binário novo. O pedido é fechar a entrada padrão da aplicação (item 6). Depois de 10 s, a CLI envia `SIGTERM`, para aplicações compiladas com uma versão anterior do framework, e, depois de mais 10 s, encerra à força.
   - Se a aplicação parar sozinha, por exemplo com configuração inválida no boot, as conexões recebem `503` em texto, até o próximo salvamento.
   - Se a primeira compilação falhar, a CLI espera a correção sem abrir a porta.
4. **Sem dependências novas e sem `unsafe`:** varredura em vez de `notify`, threads em vez de `tokio` e `kill -TERM` em vez de `libc`.
5. **`--no-watch`** mantém o comportamento anterior (`cargo run -- serve`).
6. **A aplicação não sobrevive à CLI.**
   - A CLI sobe a aplicação com `RORS_DEV_SUPERVISOR=stdin` e a entrada padrão num pipe cuja outra ponta ela segura.
   - Com essa variável, a aplicação também encerra, com o desligamento gracioso, quando a entrada padrão chega ao fim.
   - Se a CLI sumir por qualquer motivo (`SIGTERM` só nela, `SIGKILL`, a IDE parando a tarefa), o sistema fecha o pipe e a aplicação encerra. Antes, ela ficava órfã na porta interna, com as conexões do banco.
   - Sem a variável, a entrada padrão é ignorada: um serviço do systemd tem `/dev/null` nela. A variável não é configuração da aplicação, só o contrato entre a CLI e o binário que ela sobe.
   - Funciona também no Windows, onde a CLI não tem como pedir o desligamento gracioso por sinal.
7. **Fora deste incremento:**
   - hot-patch de funções (docs/03 §3.7);
   - recarregar o navegador ao terminar;
   - repassar o IP do cliente. A aplicação vê `127.0.0.1` em toda conexão: o limite de requisições por IP vale para todos juntos no desenvolvimento;
   - subir o Vite junto.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Passar o socket ao processo novo (`listenfd`, `systemfd`) | Precisa de `unsafe` (`dup2`/`pre_exec` ou `SCM_RIGHTS`), proibido no workspace. No Windows, o mecanismo é outro |
| `cargo watch -x run` | Ferramenta externa. Derruba a versão que funciona antes de saber se a nova compila, e a porta fecha a cada reinício |
| Proxy HTTP (`hyper`, como o `rors-proxy`) | O `rors-proxy` só roda em Linux e entende HTTP. O repasse TCP é menor, funciona com HTTPS e WebSocket e roda no Windows |
| `notify` para observar arquivos | Dependência a mais com código por plataforma. A varredura de um projeto típico leva milissegundos |

## Consequências

- **Positivas:**
  - salvar basta: o navegador espera a versão nova em vez de dar erro;
  - um erro de compilação não derruba o servidor;
  - funciona em Linux, macOS e Windows.
- **Negativas e riscos:**
  - toda conexão passa por mais um salto local, com o custo de copiar os bytes;
  - a aplicação vê `127.0.0.1` como IP do cliente;
  - a varredura a cada 400 ms custa CPU em projetos muito grandes. O limite é de 50 mil arquivos.
- **Migração e compatibilidade:**
  - `rors server` passa a observar os arquivos por padrão, e `--no-watch` volta ao comportamento antigo;
  - nenhuma chave de configuração e nenhum código de erro novo;
  - a variável `RORS_DEV_SUPERVISOR` (item 6) veio depois: a CLI nova com uma aplicação compilada antes dela usa o `SIGTERM` depois do prazo, e a aplicação continua órfã se a CLI for morta.
