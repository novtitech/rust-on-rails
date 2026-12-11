# 0201. Identidade da requisição com `Current<T>` e `MaybeCurrent<T>`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0020](0020-gerador-de-autenticacao.md), [ADR 0018](0018-sessoes-e-token-csrf.md), [ADR 0113](0113-isencao-de-csrf-com-sessao.md), [docs/08](../08-sistema-web.md), [docs/09](../09-seguranca.md)

## Contexto

Hoje uma action que exige login chama `current_user(&ctx, &session).await?` no começo do corpo, o que o `rors g auth` gera. Esquecer a chamada deixa a action aberta, e nada na assinatura mostra que ela exige login. A docs/08 prevê o extrator `Current<User>` ("a action não compila sem ele no tipo") e o `MaybeCurrent<User>`.

O framework não conhece o tipo do usuário nem como ele é encontrado (sessão, token de API, um serviço externo): isso é código da aplicação.

## Decisão

1. **O trait `Authenticated`:** a aplicação o implementa no próprio tipo, com `authenticate(ctx, parts) -> Result<Option<Self>>`.
   - `Ok(None)` significa sem login.
   - Um `Err` (banco fora do ar, conta bloqueada) vira a resposta de erro.
   - O tipo precisa ser `Clone + Send + Sync + 'static`.
2. **`Current<T>`** é o extrator que exige a identidade: sem ela, `401` (`RORS-WEB-401`) antes de a action rodar. **`MaybeCurrent<T>`** aceita a ausência (`MaybeCurrent(None)`), mas não engole um `Err`.
3. **Uma resolução por requisição:** o resultado, `None` incluído, fica nas extensions da requisição. `Current<User>` e `MaybeCurrent<User>` na mesma action, ou num middleware e na action, consultam o banco uma vez.
4. **CSRF:** como o `authenticate` pode ler a sessão, o `#[action]` trata `Current` e `MaybeCurrent` como o `Session`. Uma isenção de `[[security.csrf.skip]]` sobre uma action de comando com eles é recusada no boot (`RORS-SEC-001`). Uma API só por token que precise da isenção usa o `BearerToken` direto.
5. **No `rors g auth`:** o `User` gerado implementa `Authenticated` pela sessão, com a mesma regra do `current_user` (versão da senha conferida), e o `GET /me` passa a receber `Current<User>`. O `current_user` continua existindo para quem já o usa.
6. **Fora desta decisão:** o middleware `require_login()` para um grupo de rotas continua planejado, porque o roteamento por `#[action]` não tem escopos de rota. `Current<Tenant>` e outras identidades seguem o mesmo trait.

## Alternativas consideradas

- **Um serviço `dyn` registrado no `Ctx` (`.provide::<dyn Authenticator<User>>`):** o boot teria de conferir o registro, e um app sem ele falharia só na primeira requisição. Com o trait no tipo, um `Current<User>` sem a implementação não compila.
- **Um middleware que resolve a identidade em toda requisição:** consultaria o banco também nas rotas públicas; a resolução sob demanda, com o resultado guardado, só custa onde é usada.
- **Não guardar o resultado:** duas extrações fariam duas consultas, e uma sessão alterada no meio da requisição daria identidades diferentes.

## Consequências

- Exigir login passa a ser visível na assinatura da action e a valer antes do corpo.
- Um `authenticate` lento pesa em toda action que usa os extratores; ele deve fazer uma consulta só.
- `Current` e `MaybeCurrent` entram no `prelude` e na fachada `rors`.
