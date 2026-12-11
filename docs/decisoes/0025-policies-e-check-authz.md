# 0025. Policies simples, `authorize!` e `rors check authz` (M5.4)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/09 §9.8](../09-seguranca.md#98-autorização-rbac-e-abac), [docs/03 §3.6](../03-arquitetura-interna.md#36-equivalentes-dos-recursos-amados-do-rails), [docs/13 §13.3](../13-roadmap.md#133-mvp-versão-0x-8-meses), [ADR 0020](0020-gerador-de-autenticacao.md)

## Contexto

O MVP pede "policies simples" e `rors check authz` (docs/13 §13.3). O docs/09 §9.8 descreve o destino: a policy como ponto único de decisão, com `authorize!`, escopos de consulta, RBAC, ABAC e Cedar, e um `rors check authz` que lista as actions de comando sem autorização (`RORS-SEC-020`).

Controle de acesso quebrado é o primeiro item do OWASP Top 10:2025 (A01). O erro típico não é uma regra errada, e sim uma action sem regra nenhuma. Um agente de IA que gera dez actions esquece uma. Por isso a checagem importa mais que a sintaxe da policy.

## Decisão

1. **Uma policy é uma função comum** que recebe quem pede (e o recurso) e devolve `rors::policy::Decision` ou `bool`:

   ```rust
   pub fn delete(subject: &str) -> Decision {
       Decision::from(subject == "admin").with_reason("only_admin_deletes_products")
   }
   ```

   - `Decision::allow()`, `Decision::deny()`, `Decision::from(bool)` e `.with_reason(..)`; para ler, `is_allowed()`, `is_denied()` e `reason()`.
   - O motivo é um `&'static str`, um código fixo (`"owner_only"`), não uma mensagem montada: assim nenhum dado pessoal vai para o log. Ele nunca vai para a resposta.
   - Não há trait `Policy<R>` nem `scope` nesta versão: funções bastam para regras simples. Quando a trait chegar, um método dela também devolverá `Decision` e será aplicado da mesma forma.
   - O contrato é o caminho `rors::policy::*`. `Decision` não depende de HTTP e pode migrar para o `rors-core` ou um `rors-policy` sem mudar esse caminho; o `authorize` fica no `rors-web`, porque devolve `AppError`.
2. **`authorize!(expressão)` é a forma canônica**, hoje e com a trait futura: `authorize!(OrderPolicy::refund(&user, &order))?;`.
   - Devolve `Result<(), AppError>`. Permitido: `Ok(())`. Negado: `403` com `RORS-SEC-021` e uma mensagem genérica ("Você não tem permissão para esta ação."), mais um evento de log com alvo `rors.policy` e os campos `policy` (o texto da expressão no código-fonte), `decision` e `reason`.
   - A forma antiga dos documentos, `authorize!(user, Policy::acao, &recurso)`, é erro de compilação com uma mensagem que mostra a forma certa.
   - Está no prelúdio, como `Decision`.
3. **`#[action]` registra como a action trata a autorização** (`ActionDef::authz` e `ActionDef::skip_authz`, também em `routes --json`):
   - `authorized`: o corpo tem a instrução `authorize!(..)?;` (também `rors::authorize!`), no nível do corpo ou dentro de blocos, `if`/`else` e braços de `match`;
   - `skipped`: declarada `#[action(POST "/session", skip_authz = "login")]`, com um motivo obrigatório de 1 a 200 caracteres, para actions que não decidem acesso a dados de terceiros (login, cadastro, contato, ações sobre a própria sessão ou conta);
   - `unchecked`: nenhum dos dois.
   - Qualquer outro uso de `authorize!` dentro da action é erro de compilação: sem `?` (`let _ = authorize!(..)`, `.ok()`), como valor final, dentro de closure ou de função interna, ou com outro caminho (`outro::authorize!`). Assim, `authorized` quer dizer que a decisão é aplicada, não só citada.
   - `skip_authz` junto com `authorize!` também é erro de compilação: uma das duas declarações está errada.
   - `Authz` e `RouteInfo` são `#[non_exhaustive]`. O conjunto de valores de `authz` pode crescer (`Load<T>`, planejado), e um valor desconhecido deve ser tratado como `unchecked`.
4. **`check authz [--json]`** no binário da aplicação e `rors check authz` na CLI:
   - lista as actions de comando (`POST`, `PUT`, `PATCH`, `DELETE`) `unchecked`, com rota, nome e arquivo:linha, e falha (`RORS-SEC-020`, código de saída 1);
   - lista sempre as `skipped` com o motivo, para revisão;
   - diz o que não confere: leituras (`GET`) e rotas de `.routes(..)`;
   - o `--json` tem itens próprios (`name`, `method`, `path`, `file`, `line` e, nas `skipped`, `reason`), independentes do formato de `routes --json`. O esquema está no docs/07.
5. **No `rors verify`, a etapa `authz` é aviso localmente e falha no CI** (`CI` definida), como o `typecheck` do frontend.
   - Localmente é aviso porque um projeto recém-gerado com `rors g resource` tem actions sem autorização e precisa passar no `verify` sem edição.
   - O `AGENTS.md` gerado põe o `rors check authz` na definição de pronto: uma action de comando nova só fica pronta quando não aparece nele.
6. **Geradores:**
   - `rors g auth` declara `skip_authz` com o motivo nas actions de cadastro, login, logout, troca e redefinição de senha;
   - `rors g resource` continua gerando actions sem autorização, e o aviso e o comentário do arquivo passam a apontar `authorize!` e `rors check authz`;
   - o `AGENTS.md` gerado ganha a linha "Autorização" e a regra da definição de pronto; a skill `rors-security-review` manda rodar `rors check authz`, conferir cada `skip_authz` e olhar as leituras.
7. **Fora deste incremento:**
   - `Current<User>` e `require_login()`;
   - trait `Policy<R>` com `scope` (filtro no SQL) (chegou no ADR 0373) e `Load<T>` (chegou no ADR 0374);
   - a checagem de leituras (chegou no ADR 0376, como aviso): o IDOR em `GET /orders/{id}` é resolvido pelo `scope`/`Load<T>`, e até lá depende de revisão. Um `check authz --queries`, ou um aviso para `GET` com `{id}` no caminho, fica para quando houver esse caminho;
   - RBAC (`rors g rbac`, `#[derive(Permission)]`), ABAC com `Subject`/`Env`, Cedar, `#[sensitive]` (chegou no ADR 0383, como `#[action(.., sensitive)]`), auditoria das decisões em banco e o `can(..)` do frontend.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Trait `Policy<R>` com um método por ação, como no docs/03 | Exige o tipo do usuário no framework (`Current<User>` ainda não existe) e um método por ação mesmo para regras de uma linha. Funções cobrem o caso simples sem fechar a porta para a trait depois |
| Marcador `public` | Para qualquer leitor, `public` quer dizer "não exige login", e várias das actions marcadas exigem login (trocar a senha). O nome natural para o futuro `require_login()` ficaria tomado. `skip_authz = "motivo"` diz o que é dispensado e deixa a justificativa no código, como o motivo obrigatório para desligar proteções (ADR 0012) |
| Contar qualquer menção a `authorize!` | `let _ = authorize!(..)`, `.ok()` e `authorize!` dentro de um closure nunca chamado deixariam a action aberta e marcada como autorizada |
| Detectar a autorização em tempo de execução (marcar a requisição quando `authorize` roda) | Só vê os caminhos exercitados. A checagem estática enxerga todas as actions antes do deploy |
| `rors check authz` por análise do código-fonte na CLI | Duplicaria o parser do `#[action]` e erraria com macros e módulos. A macro já tem o corpo da função na mão |
| Etapa `authz` falhando sempre o `verify` | Quebraria o `verify` local de todo projeto logo depois do `rors g resource`, contra a regra de que projeto gerado passa sem edição. No CI ela falha |
| Considerar `current_user(..)` como autorização | Login (autenticação) não diz se a pessoa pode mexer naquele recurso (autorização). Confundir os dois é justamente o erro do A01 |
| `reason` como texto livre (`String`) | Convidaria a `format!("{} não é dono", user.email)`, que leva dado pessoal para o log |

## Consequências

- **Positivas:**
  - toda action de comando nova aparece no `rors check authz` até alguém decidir: `authorize!(..)?;` ou `skip_authz` com motivo;
  - a decisão citada é a decisão aplicada: o compilador recusa as formas que a descartam;
  - a negação é uniforme (`403`, código estável, mensagem genérica) e fica registrada no log.
- **Negativas e riscos:**
  - a detecção vê só o corpo da action: um `authorize!` dentro de uma função auxiliar é recusado. Chame `authorize!(..)?;` na action com a decisão que a auxiliar devolve;
  - a ordem não é conferida: um `authorize!(..)?;` depois do efeito colateral marca a action como autorizada. Aplique a decisão antes de gravar;
  - uma macro do próprio projeto chamada `authorize` (`macro_rules! authorize`) e usada sem caminho passaria pelo check. É uma escolha deliberada de quem a escreve, e a revisão de código a enxerga;
  - `skip_authz` é uma declaração, não uma prova. Por isso o motivo é obrigatório e o `check authz` lista todas para revisão;
  - leituras de dados de terceiros (`GET`) não são conferidas nesta versão;
  - policies que recebem o recurso precisam carregá-lo antes do `authorize!`. Quando a aplicação não quiser revelar que o recurso existe, ela responde `404` em vez de aplicar a decisão.
- **Migração e compatibilidade:** `routes --json` ganha os campos `authz` e `skip_authz` (aditivos); `RouteInfo` virou `#[non_exhaustive]` e `ActionDef` tem dois campos novos (só código que monta essas structs à mão, como testes internos, precisa mudar). Projetos existentes não mudam de comportamento; `rors verify` passa a mostrar a etapa `authz`.
