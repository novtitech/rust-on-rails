# 0215. `rors generate port`: portas, adaptadores e falsos

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0055](0055-check-boundaries.md), [ADR 0057](0057-architecture-e-slice-toml-gerado.md), [ADR 0126](0126-agents-md-da-fatia.md), [docs/02 §2.3](../02-analise-arquitetural.md), [docs/07](../07-cli.md)

## Contexto

O nível 3 de uma fatia (docs/02 §2.3) é o das portas: uma `trait` em `ports.rs`, o adaptador em `infra/` e um falso para os testes. O `examples/hello` faz isso à mão (`ProductRepo`, `InMemoryProducts`, `.provide::<dyn ProductRepo>(..)` e `.require::<dyn ProductRepo>()`). A docs/07 planeja `rors g port <fatia> <Nome>` para gerar esse conjunto. Sem o gerador, cada porta nasce de um jeito: com `crate::infra` importado dentro da fatia (`RORS-ARCH-004`), sem o `require` que acusa a falta do adaptador no boot ou sem um jeito de trocar o adaptador nos testes.

## Decisão

1. **`rors generate port <fatia> <Nome> [--dry-run] [--json]`**, para uma fatia que já existe:
   - **a porta:** a `trait <Nome>: Send + Sync` em `<fatia>/ports.rs` (criado ou estendido), declarada e reexportada no `mod.rs` da fatia;
   - **os adaptadores:** `src/infra/<nome>/mod.rs`, com o `<Nome>Adapter`, e `src/infra/<nome>/fake.rs`, com o `Fake<Nome>`, mais `pub mod <nome>;` em `src/infra/mod.rs`, criado na primeira vez;
   - **o registro:** `pub mod infra;` e, logo depois de `.root(rors::project_root!())` no `App::builder()`, `.provide::<dyn features::<fatia>::<Nome>>(..)` com o adaptador e `.require::<dyn ..>()`;
   - **o teste:** `tests/port_<nome>.rs`, que sobe o app com o adaptador e depois troca o adaptador pelo falso com um segundo `.provide` (o último vale).
2. **Ponto de partida que compila:** a trait começa com uma operação só, `fn adapter(&self) -> &'static str`, o nome do adaptador em uso, que os dois testes conferem. O comentário da trait mostra como declarar uma operação assíncrona sem perder o `dyn`, com um future em `Box`, sem dependência nova.
3. **Fronteiras:** a fatia não cita `crate::infra`. As actions pedem a porta ao `Ctx` (`ctx.get::<dyn <Nome>>()`), e só a composição (`src/lib.rs`) conhece o adaptador, como exige o `rors check boundaries`.
4. **Nível da fatia:** `level` do `slice.toml` sobe para 3 quando é menor, e nunca desce. O bloco gerado do `AGENTS.md` da fatia acompanha o nível. Um bloco editado à mão fica como está, com aviso para rodar o `rors ai sync`.
5. **`lib.rs` formatado sem tocar no resto:** o rustfmt do gerador não passa pelo `lib.rs`, porque seguiria os `mod` da crate inteira. O gerador formata só o texto do `lib.rs` pela entrada padrão do rustfmt, e só quando ele já estava formatado. Se não estava, ou sem as âncoras do `rors new`, nada fica pela metade: o aviso traz as linhas para pôr à mão.
6. **Recusas, sem gravar nada:** fatia inexistente, nome fora de CamelCase, uma `trait` com o mesmo nome em `ports.rs` e adaptador ou teste que já existem.
7. **No MCP:** o `generate` ganha `kind: "port"`, com `slice` e `name`, em simulação por padrão.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Trait vazia | Nada a testar; o teste gerado não provaria que o app usa o adaptador nem que o falso o substitui |
| Operações assíncronas com `async_trait` | Dependência nova; o future em `Box` resolve com a biblioteca padrão e fica documentado na trait |
| O falso dentro da fatia, para testes unitários | A fatia passaria a conhecer o adaptador; o falso fica em `infra/`, ao lado do adaptador de verdade |
| `AppBuilder::with(infra::provide)` para registrar | API nova no framework só para o gerador; `.provide` e `.require` já são a forma documentada e a do `hello` |
| Rodar o rustfmt no `lib.rs` pelo arquivo | Reformataria a crate inteira, inclusive código que o gerador não escreveu |

## Consequências

- Uma integração externa ganha a porta, os adaptadores, o registro e o teste com um comando, e o projeto passa no `rors verify` sem edição.
- Trocar o adaptador num teste é um `.provide` a mais. O `require` faz o app recusar o boot se alguém apagar o registro.
- O adaptador gerado não faz nada de verdade: implementar as operações com o cliente do serviço externo continua sendo trabalho do time.
