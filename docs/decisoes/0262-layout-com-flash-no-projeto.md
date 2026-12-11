# 0262. Props compartilhadas e layout com flash no projeto gerado

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0017](0017-frontend-no-rors-new.md), [ADR 0021](0021-rors-react-no-projeto.md), [ADR 0260](0260-props-compartilhadas.md), [ADR 0261](0261-flash.md)

## Contexto

Os ADRs 0260 e 0261 trouxeram as props compartilhadas e o flash, mas o projeto gerado não usava nenhum dos dois. Quem quisesse mostrar "Produto criado." depois de um comando teria de escrever o extrator, registrar `shared_props` e montar um layout. O docs/06 prevê `shared/layouts.rs` com os "dados comuns de layout (usuário atual, flash)", e o `createBridgeApp` já aceita um layout persistente desde o ADR 0021, que nenhum projeto usava.

## Decisão

1. **O preset `fullstack` do `rors new` gera `src/shared/`:**
   - `mod.rs`;
   - `layouts.rs`, com `SharedProps { flash: FlashMessages }` (`Serialize`, `Contract`) e o extrator que lê o flash.

   O `src/lib.rs` declara `pub mod shared;` e registra `.shared_props::<shared::layouts::SharedProps>()`. Os presets `api` e `minimal` não mudam: os marcadores do `lib.rs` somem sem deixar nada.
2. **Só o flash, sem usuário.** O projeto novo não tem usuário até o `rors g auth`. O comentário do extrator diz onde acrescentar um campo com `MaybeCurrent<User>`.
3. **`web/src/layouts/AppLayout.tsx` é o layout de toda página,** ligado no `main.tsx` por `layout: (page) => <AppLayout>{page}</AppLayout>`.
   - Mostra o `notice` com `role="status"` e o `alert` com `role="alert"`, com o texto escapado pelo React.
   - Lê com `useShared<Partial<SharedProps>>()`: se alguém tirar o `shared_props`, o layout continua de pé, em vez de quebrar em `undefined`.
   - Uma página com `layout` próprio fica com o dela, como o `createBridgeApp` já fazia.
4. **O `contracts.ts` inicial já declara `SharedProps`,** com a mesma declaração que o derive gera, conferida por teste. O projeto novo passa em `rors contracts --check` sem compilar antes.
5. **O `AGENTS.md` gerado** diz onde ficam as compartilhadas, como gravar o flash e que nada ali pode ser o que o usuário não pode ver.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Gerar o `SharedProps` só no `rors g auth`, já com o usuário | O flash vale sem login, e o projeto passaria a vida sem layout até o `auth`. O `rors g auth` acrescentar o usuário fica para depois |
| Mostrar o flash em cada página | Repetição em toda página, e o padrão do Rails (o layout mostra o flash) é o que o docs/06 descreve |
| Ler com `useShared<SharedProps>()`, sem o `Partial` | Quebra em tempo de execução se o registro sair do `lib.rs`; o custo do `?.` é nenhum |

## Consequências

- **Positivas:** o projeto novo já mostra o flash. `flash.notice(t!(..))?` numa action e o redirecionamento bastam. O layout persistente passa a ser usado e é o lugar óbvio para cabeçalho e navegação.
- **Negativas:** três arquivos a mais no projeto novo. Toda página roda o extrator do flash, uma leitura da sessão já carregada.
- **Fora deste incremento:**
  - o `rors g auth` acrescentar o usuário atual ao `SharedProps` (chegou no ADR 0264);
  - o `rors g scaffold` gravar flash depois de criar, editar e apagar (chegou no ADR 0263);
  - um projeto já existente ganhar os arquivos (o `rors new` não reescreve nada).

## Verificação

- **Testes em `rors-cli/src/generate.rs`:**
  - `fullstack_project_has_the_web_frontend` confere o `lib.rs` (módulo e registro), os dois arquivos de `src/shared/`, o `main.tsx`, o `AppLayout.tsx`, o `SharedProps` no `contracts.ts` e o `AGENTS.md`;
  - `api_project_has_no_web_frontend` confere o `lib.rs` sem `shared` e sem marcadores, e que não existe `src/shared/`;
  - `shared_props_declaration_matches_the_derive` compara a declaração pré-calculada com a do `#[derive(Contract)]`.
- **Provas de falha:** os testes quebram com cada defeito injetado no gerador:
  - não registrar o `shared_props`;
  - não gravar o `layouts.rs`;
  - não declarar o `SharedProps` no `contracts.ts`;
  - pôr o módulo `shared` no preset `api`.
- **Projeto gerado por `rors new --preset fullstack`:**
  - `cargo fmt --check` passa sem edição;
  - `npm run typecheck`, `npm run build` e `rors contracts --check` passam (`✔ contracts.ts, routes.ts e i18n.ts em web/src/generated em dia com o código`);
  - o `rors verify` terminou com `✔ verify passou`.
- **Fluxo real:** um teste acrescentado no projeto gerado registra uma action que grava `flash.notice("Produto criado.")?` e redireciona para `/`. As duas visitas seguintes à `Home` mostraram:
  ```text
  PRIMEIRA: {"flash":{"notice":"Produto criado."}}
  SEGUNDA: {"flash":{}}
  ```
