# 0042. `rors generate scaffold`: CRUD com páginas, formulário e policy (M5.6)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/07 §7.5](../07-cli.md#75-disponível-hoje-m33), [docs/08](../08-sistema-web.md), [ADR 0007](0007-geradores-de-dados.md), [ADR 0016](0016-contratos-typescript.md), [ADR 0021](0021-rors-react-no-projeto.md), [ADR 0025](0025-policies-e-check-authz.md)

## Contexto

O critério de saída do MVP (docs/13) é um CRUD completo, de `rors new` até `rors server`, em menos de 10 minutos. O ADR 0007 adiou o `scaffold` porque ainda não existiam páginas nem autorização, e por isso o comando respondia "ainda não disponível".

Hoje essas peças existem:
- as páginas pelo Bridge (`Page`), com props tipadas por `#[derive(Contract)]` e as rotas em `routes.ts`;
- o `useForm` do `@rors/react`, que envia JSON e mostra os erros do `422` campo a campo;
- as policies com `authorize!` e o `rors check authz`.

O gerador precisa juntar essas peças num cadastro que funcione no primeiro `rors server`, sem abrir uma escrita pública por descuido.

## Decisão

1. **`rors generate scaffold <Record> campos… [--in fatia] [--dry-run] [--json]`.** Recebe os mesmos campos do `resource`. Só roda no preset `fullstack`: sem `web/src/rors/index.ts`, recusa e indica o `resource`.
   - Campos `binary` são recusados, porque não têm campo de formulário.
   - Os nomes `Route`, `Props` e `Errors` são recusados, porque o formulário gerado já os usa em TypeScript.
2. **O que gera**, além da migration e do teste:
   - **Record e changeset** como no `resource`, com `Contract` nos dois, que viram tipos em `contracts.ts`.
   - **`actions.rs`:** as sete actions REST do docs/08.

     | Action | Rota | Nome | Resposta |
     |--------|------|------|----------|
     | `list_<tabela>` | `GET /<tabela>` | `<tabela>.index` | Página `<tabela>/Index` com `Paginated<Record>` |
     | `new_<record>` | `GET /<tabela>/new` | `<tabela>.new` | Página `<tabela>/New` |
     | `show_<record>` | `GET /<tabela>/{id}` | `<tabela>.show` | Página `<tabela>/Show` |
     | `edit_<record>` | `GET /<tabela>/{id}/edit` | `<tabela>.edit` | Página `<tabela>/Edit` |
     | `create_<record>` | `POST /<tabela>` | `<tabela>.create` | `201` com o JSON |
     | `update_<record>` | `PATCH /<tabela>/{id}` | `<tabela>.update` | JSON |
     | `delete_<record>` | `DELETE /<tabela>/{id}` | `<tabela>.delete` | `204` |

     - As props são structs próprias (`<Tabela>IndexProps`, `<Record>Props`, `New<Record>Props`).
     - As escritas respondem JSON, porque o `useForm` envia JSON e lê o `422`. Depois do sucesso, a página navega para o detalhe.
   - **`policies.rs`** com `manage_<record>(ctx)`. As três escritas começam com `authorize!(manage_<record>(&ctx))?;`.
   - **Páginas** em `web/src/pages/<tabela>/`: `Index` (tabela paginada), `Show` (detalhe e botão de apagar com confirmação), `New` e `Edit`.
   - **Formulário** em `web/src/components/<tabela>/<Record>Form.tsx`, compartilhado por `New` e `Edit`. O campo segue o tipo:
     - `text` vira `textarea`;
     - números e `references` viram `number`;
     - `boolean` vira caixa de seleção e `date` vira `date`;
     - `datetime` vira `datetime-local`, em UTC;
     - um campo opcional vazio é enviado como `null`.
   - **Teste** `tests/<tabela>.rs`:
     - as páginas pelo Bridge (cabeçalho `X-Inertia`) e o ciclo de criar, mostrar, editar e apagar;
     - o `422` de texto em branco;
     - a escrita negada fora de `development` e `test`.

     Com um `references` obrigatório, o teste confere a recusa da referência inexistente.
3. **Policy gerada: aberta só no desenvolvimento local.**

   ```rust
   pub fn manage_product(ctx: &Ctx) -> Decision {
       let local = cfg!(debug_assertions) && matches!(ctx.env(), "development" | "test");
       Decision::from(local).with_reason("product_policy_not_written")
   }
   ```

   - Num build de depuração (`cargo run`, `cargo test`, `rors server`), em `development` ou `test`, a escrita é liberada, e o CRUD funciona sem edição.
   - Em qualquer outro ambiente, a escrita é negada com `403` (`RORS-SEC-021`). Também é negada em todo build `--release`, mesmo com `RORS_ENV` ausente, que hoje cai em `development`. Para abrir a escrita seriam precisos dois erros: um binário de depuração em produção **e** o ambiente esquecido.
   - O motivo `<record>_policy_not_written` marca a policy como pendente.
4. **Avisos:**
   - a CLI (e a ferramenta MCP) avisa a cada scaffold que as leituras são públicas e que as escritas dependem da policy;
   - o `rors verify` avisa na etapa `authz` enquanto algum `src/features/*/policies.rs` tiver o motivo `_policy_not_written`. É só aviso, inclusive no CI, porque a policy já nega fora do desenvolvimento local.
5. **`TestApp::in_env(builder, env)`:** novo construtor do `rors::testing` que faz o boot em outro ambiente. O teste gerado o usa para provar a negação em `staging`, com `RORS__DATABASE__URL` em memória e `RORS__FRONTEND__KIND = "none"`. As escritas são JSON e não precisam do build do Vite que o boot exige fora dos ambientes locais.
6. **Ferramenta MCP `generate`:** aceita `kind: "scaffold"`, com a simulação por padrão, como os outros geradores.
7. **Conflitos e sobrescrita:** como no `resource`, nada é gravado se uma rota, função, struct, página, componente ou teste já existir.
   - Numa fatia que já tem `policies.rs`, a policy nova é acrescentada ao arquivo.
   - Vários scaffolds podem dividir a mesma fatia (`--in`).
8. **Fora deste incremento:**
   - componentes no estilo shadcn/ui em `web/src/components/ui/`: as páginas usam classes Tailwind direto nos elementos;
   - `select` para `references` e upload para `binary`;
   - testes de policy gerados a partir do `rors generate auth`;
   - `rors eject templates scaffold` (docs/17).

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Policy que sempre nega | O CRUD não funcionaria no primeiro `rors server`, contra o critério do MVP. A pessoa editaria a policy para `true` e esqueceria |
| Policy que libera só pelo nome do ambiente (`development`/`test`) | Sem `RORS_ENV`, o app roda em `development`: um servidor configurado à mão aceitaria escrita de qualquer um. O `cfg!(debug_assertions)` fecha esse caso no binário de produção |
| Exigir login (`current_user`) nas escritas | Depende do `rors generate auth`, que nem todo projeto tem, e ainda deixaria a regra de dono por escrever |
| Formulários HTML com redirecionamento (`303`) | O `useForm` do `@rors/react` já envia JSON, mostra o `422` por campo e manda o token contra CSRF. Um segundo caminho de formulário duplicaria a validação |
| `rors verify` falhar no CI com a policy pendente | O primeiro push depois de um scaffold falharia, e a policy já nega fora do desenvolvimento local. O aviso aponta a pendência sem bloquear |

## Consequências

- **Positivas:**
  - `rors new` → `rors g scaffold` → `rors db migrate` → `rors contracts` → `rors server` dá um CRUD com páginas, validação e paginação, sem editar nada;
  - a escrita nunca nasce pública num binário de produção;
  - o `rors verify` lembra da policy por escrever.
- **Negativas e riscos:**
  - as leituras (`index`, `show`, `new`, `edit`) são públicas, como no `resource`. Um Record com dados de terceiros precisa de `authorize!` também nas leituras;
  - `cargo test --release` falha no teste de ciclo completo, porque a policy nega fora do build de depuração;
  - o teste de negação gerado precisa mudar quando a policy for escrita (o comentário dele diz isso).
- **Migração e compatibilidade:**
  - `rors generate scaffold` deixa de recusar e passa a gerar. Os argumentos antigos (`args` livres) viram os mesmos do `resource`;
  - API nova `TestApp::in_env`;
  - nenhum código de erro e nenhuma chave de configuração nova.
