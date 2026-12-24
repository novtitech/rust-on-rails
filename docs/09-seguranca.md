# 9. Segurança

## 9.1 Princípios

1. **Seguro por padrão, inseguro só por exceção explícita.** Desativar uma proteção exige código visível (`#[csrf(skip, reason = "...")]`), que é registrado no `rors check security` e destacado na revisão.
2. **O tipo é a primeira barreira.** Entradas não validadas, HTML não escapado e SQL concatenado são **tipos diferentes** e não se misturam sem conversão explícita.
3. **Defesa em profundidade.** Cada ameaça tem pelo menos duas camadas (ex.: CSRF = Fetch Metadata + token + SameSite).
4. **Agilidade criptográfica.** Nenhum algoritmo é fixo no formato de dados, e todos os artefatos criptográficos carregam o identificador do algoritmo. Isso viabiliza a transição pós-quântica (§9.9).
5. **Segurança verificável por máquina.** Toda regra tem um código estável (`RORS-SEC-0xx`) verificado por `rors check security`. Assim, humanos e agentes de IA recebem o mesmo feedback.

> **Estado ([ADR 0137](decisoes/0137-check-security.md)):** o `rors check security` já existe e lista, sem compilar, as exceções com o motivo: `[security.allow_insecure]`, `[[security.csrf.skip]]` (sem `reason`, falha com `RORS-SEC-004`) e `skip_authz` nas actions. As isenções de CSRF são por configuração, não por `#[csrf(skip)]`. O comando também confere, em `production` e em cada `config/<env>.toml` fora de `development` e `test` (só os arquivos versionados, sem as variáveis de ambiente), a proteção desligada sem motivo (`RORS-SEC-003`) e as senhas abaixo do mínimo da OWASP (`RORS-SEC-006`), com a mesma regra do boot ([ADR 0188](decisoes/0188-check-security-confere-as-regras-do-boot.md)). As demais regras `RORS-SEC-0xx`, que dependem do app compilado, são conferidas no boot e nas requisições.

## 9.2 Base: Rust já elimina classes inteiras de falhas

| Classe de vulnerabilidade | Rails/Laravel/Node | RoRs |
|---------------------------|--------------------|------|
| Buffer overflow, use-after-free, double free | Possível em extensões nativas | Eliminado (código seguro; `#![forbid(unsafe_code)]` no código gerado) |
| Data races | Possível (threads, GIL parcial) | Eliminado pelo compilador (`Send`/`Sync`) |
| Desserialização insegura (gadgets) | `Marshal`, `unserialize`, YAML | Impossível: `serde` só desserializa para tipos declarados |
| ReDoS | Engines com backtracking | A crate `regex` garante tempo linear |
| Null pointer | `nil`/`null` em toda parte | `Option<T>` obrigatório |
| Mass assignment | `permit` esquecido | Impossível: o struct é a lista de campos |

Na cadeia de suprimentos: `cargo-audit` (RustSec), `cargo-deny` (licenças, fontes, duplicatas) e `cargo-vet` opcional rodam no `rors check`, e o build gera um **SBOM CycloneDX**.

> **Estado ([ADR 0234](decisoes/0234-sbom-no-rors-build.md)):** o `rors build` grava `sbom.cdx.json` (CycloneDX 1.6) no pacote, com as crates que o build compila, licença, `purl` e SHA-256, e o lista no `build-manifest.json`. O CBOM das mesmas crates vai junto, em `cbom.cdx.json` ([ADR 0235](decisoes/0235-cbom-no-rors-build.md)). As attestations da imagem e a assinatura são planejadas.

## 9.3 CSRF

| Camada | Mecanismo |
|--------|-----------|
| 1. Fetch Metadata | Rejeita requisições de mudança de estado com `Sec-Fetch-Site: cross-site`. Navegadores modernos enviam esse header sempre |
| 2. Verificação de origem | `Origin`/`Referer` comparados com os hosts permitidos quando o Fetch Metadata está ausente |
| 3. Token sincronizado | Token por sessão (mascarado por requisição contra BREACH). Formulários Askama o incluem automaticamente, e o Bridge envia em `X-CSRF-Token` |
| 4. Cookies | `SameSite=Lax`, `Secure`, `HttpOnly` e o prefixo `__Host-` por padrão, também nos cookies da aplicação gravados com `rors::Cookie` ([ADR 0173](decisoes/0173-cookies.md)) |

APIs autenticadas por `Authorization: Bearer` ficam isentas, porque não usam credenciais ambientes. Uma action que aceita cookie **e** muda estado sem CSRF gera o erro `RORS-SEC-001`.

> **Estado (M4.1, [ADR 0012](decisoes/0012-protecoes-http-padrao.md)):** as camadas 1 e 2 estão ligadas por padrão em toda requisição `POST`, `PUT`, `PATCH` e `DELETE`.
> - Com `Sec-Fetch-Site`, passam só `same-origin` e `none`. Sem ele, `Origin` precisa coincidir com o `Host`. Sem nenhum dos dois, o cliente não é um navegador e a requisição passa.
> - `Authorization: Bearer` só é isento quando a requisição não traz `Cookie`.
> - Recusas são `403` com `RORS-SEC-002`.
> - Exceções ficam em `security.csrf.trusted_origins` e em `[[security.csrf.skip]]`, com `path` e `reason` obrigatórios. Hoje a isenção é por configuração, não por `#[csrf(skip)]`.
>
> **Estado (M4.7, [ADR 0018](decisoes/0018-sessoes-e-token-csrf.md)):** as camadas 3 e 4 também estão ligadas.
> - O segredo do token fica no cookie `HttpOnly` `__Host-rors_csrf`, criado na primeira página.
> - Cada página (`text/html` ou com `X-Inertia`) leva no cookie `XSRF-TOKEN` uma cópia mascarada, nova a cada vez, que o axios do Inertia devolve em `X-XSRF-TOKEN` (`X-CSRF-Token` também vale).
> - `POST`, `PUT`, `PATCH` e `DELETE` que trazem o cookie da sessão ou o do segredo sem o token recebem `403` com `RORS-SEC-007`. Respostas JSON não ganham cookies.
> - O login e o logout trocam o segredo.
> - Os cookies levam `Secure`, `SameSite=Lax` e o prefixo `__Host-`. `security.session.secure = false` só vale em `development` e `test`.
> - Desligar o token (`security.csrf.token = false`) fora desses ambientes exige `security.allow_insecure.csrf`.
>
> **Estado ([ADR 0109](decisoes/0109-token-csrf-em-formularios.md)):** formulários HTML sem JavaScript levam o token num campo.
> - O extrator `rors::CsrfField` dá `hidden_input()`, o `<input type="hidden" name="_csrf_token" value="…">` com o token mascarado, novo a cada chamada. Sem o segredo no cookie, a página cria um, gravado com a resposta.
> - Num corpo `application/x-www-form-urlencoded` sem o cabeçalho, o middleware lê o campo `_csrf_token` e o tira do corpo antes da action: o `Form<T>` com `deny_unknown_fields` não o vê. Outros tipos de corpo (JSON, `multipart/form-data`) continuam com o cabeçalho.
> - O corpo só é lido quando o token é exigido, com até 2 MiB (o limite padrão dos extratores; acima disso, `413` com `RORS-SEC-008`) e com o prazo de `web.timeout` (`503`).
> - Depois do login ou do logout o segredo troca: responda com um redirecionamento, e a página seguinte traz o campo novo.
>
> **Estado ([ADR 0113](decisoes/0113-isencao-de-csrf-com-sessao.md)):** o `RORS-SEC-001` impede a aplicação de subir quando uma isenção de `[[security.csrf.skip]]` cobre uma action que muda estado e recebe a sessão por cookie.
> - A sessão é reconhecida pelo `Session` ou pelo `CsrfField` na assinatura, também dentro de `Option`. Um extrator próprio que lê a sessão por dentro não é reconhecido: receba `Session` na action.
> - A isenção cobre a rota quando cada segmento do `path` é igual ao da rota ou cai num parâmetro dela.
> - A conferência roda em todos os ambientes, com a proteção ligada. Com `security.csrf.enabled = false`, vale o `RORS-SEC-003`.
>
> ```text
> [RORS-SEC-001] a action `account.theme` (POST /conta/tema) recebe a sessão por cookie e muda estado, mas `/conta` está em `[[security.csrf.skip]]` ("assinado por HMAC"): …
> ```

## 9.4 XSS

| Camada | Mecanismo |
|--------|-----------|
| React | Escape automático. `dangerouslySetInnerHTML` só aceita o tipo `SafeHtml` gerado pelo servidor (regra ESLint do `@rors/eslint-plugin`) |
| Askama | Autoescape por contexto (HTML, atributo). `|safe` só para `SafeHtml` |
| Rich text | `SafeHtml::sanitize(input)` com `ammonia` (allowlist de tags e atributos) |
| Props do Bridge | O JSON embutido no HTML é escapado contra `</script>`, `<!--` e U+2028 |
| CSP | **CSP estrita com nonce** + `strict-dynamic`, sem `unsafe-inline`. Violações são reportadas em `/_rors/csp-report` (métricas e alerta) |
| Trusted Types | `require-trusted-types-for 'script'` opcional (`security.headers.trusted_types = true`) |
| COEP | `Cross-Origin-Embedder-Policy` opcional (`security.headers.coep = "require-corp"` ou `"credentialless"`) |
| Uploads | `Content-Type` verificado por magic bytes (opcional: existem o `put_upload_as` com a lista de `FileKind`, [ADR 0456](decisoes/0456-tipo-do-arquivo-pelo-conteudo.md), e, no envio direto ao bucket, o `start_direct_upload_as` e o `finish_direct_upload_as`, [ADR 0457](decisoes/0457-tipo-do-arquivo-no-envio-direto.md); o `scaffold` as usa no campo `attachment{png,jpeg}`, [ADR 0458](decisoes/0458-tipos-aceitos-no-attachment.md); o `put_upload`, o `finish_direct_upload` e o `attachment` sem lista gravam qualquer conteúdo). SVG servido com `Content-Disposition: attachment` ou sanitizado (o download do `rors-storage` sai sempre como anexo). Downloads de domínio separado opcional (planejado) |

> **Estado (M4.1, [ADR 0012](decisoes/0012-protecoes-http-padrao.md)):** toda resposta, inclusive as de erro, recebe estes cabeçalhos:
> - `Content-Security-Policy` estrita (`script-src 'nonce-…' 'strict-dynamic'`, sem `unsafe-inline`), com um nonce de 128 bits por requisição, disponível no extrator `rors::CspNonce`;
> - `X-Content-Type-Options: nosniff`, `Referrer-Policy` e `Cross-Origin-Opener-Policy: same-origin`;
> - HSTS, fora de `development` e `test`.
>
> A política é configurável em `security.headers.csp`. Desligar os cabeçalhos ou a CSP fora de `development` e `test` exige um motivo em `[security.allow_insecure]`, num arquivo versionado (`RORS-SEC-003`).
>
> **Estado ([ADR 0117](decisoes/0117-permissions-policy.md)):** toda resposta também recebe `Permissions-Policy`, que por padrão nega `accelerometer`, `camera`, `geolocation`, `gyroscope`, `magnetometer`, `microphone`, `payment` e `usb`: uma página injetada não consegue pedir esses recursos ao navegador. Para usar um, troque o valor em `security.headers.permissions_policy` (ex.: `geolocation=(self)`); vazio desliga o cabeçalho. Um valor inválido impede o boot com `RORS-SEC-004`, em qualquer ambiente.
>
> **Estado ([ADR 0118](decisoes/0118-trusted-types.md)):** `security.headers.trusted_types = true` acrescenta `require-trusted-types-for 'script'` à CSP. O navegador passa a recusar texto em `innerHTML`, `eval` e afins que não venha de uma política de Trusted Types. É desligado por padrão: bibliotecas do frontend que escrevem HTML direto param de funcionar, então confira antes de ligar. Ligado sem CSP, o boot falha com `RORS-SEC-004`.
>
> **Estado ([ADR 0138](decisoes/0138-coep.md)):** `security.headers.coep` envia o `Cross-Origin-Embedder-Policy` em toda resposta: `require-corp` (recurso de outra origem só carrega com CORP ou CORS) ou `credentialless` (sem CORS, é pedido sem cookies). Com o `Cross-Origin-Opener-Policy: same-origin`, que já vai em toda resposta, a página fica isolada entre origens (`crossOriginIsolated`). É desligado por padrão (vazio), porque imagens, fontes e scripts de outra origem sem esses cabeçalhos param de carregar. Outro valor impede o boot com `RORS-SEC-004`.
>
> **Estado ([ADR 0143](decisoes/0143-cors.md)):** o CORS fica em `[security.cors]` e vem desligado: sem `origins`, nenhum cabeçalho `Access-Control-*` é enviado. Com origens (`https://host[:porta]` ou `["*"]` sozinho), nos `paths` cobertos, o preflight responde `204` com as permissões só para origem, método (`methods`) e cabeçalhos (`headers`) aceitos, e as demais respostas levam `Access-Control-Allow-Origin` e `Vary: Origin`. Os cabeçalhos de resposta que o JavaScript da outra origem pode ler vão em `expose_headers` (padrão `[]`; `*` e `set-cookie` impedem o boot; [ADR 0149](decisoes/0149-cors-expose-headers.md)). O CORS só libera a **leitura**: escritas de outra origem continuam passando pelo CSRF. Por isso `credentials = true` exige cada origem também em `security.csrf.trusted_origins`, e `*` com credenciais impede o boot (`RORS-SEC-004`).
>
> **Estado ([ADR 0119](decisoes/0119-relatorio-de-violacoes-da-csp.md)):** a CSP leva `report-uri /_rors/csp-report`, e o navegador envia ali cada violação.
> - O endpoint aceita `POST` com até 16 KiB, nos formatos `application/csp-report` e `application/reports+json` (até 10 relatórios por requisição), e responde sempre `204`.
> - Do relatório ficam só a diretiva (de uma lista fixa; as demais viram `other`), a origem do recurso bloqueado e o path da página, sem query. Esses três campos vão para o log `rors.csp` (no máximo 10 linhas por segundo) e para `rors_csp_violations_total{directive}` no `/metrics`.
> - O caminho fica isento de CSRF, porque o navegador envia o relatório com os cookies e sem token.
> - `security.headers.csp_report_path` muda o caminho; vazio desliga o relatório. Sem CSP, o endpoint não é montado.

## 9.5 SQL Injection

| Caminho | Proteção |
|---------|----------|
| Nível 1 e 2 (Record e query builder) | Todo valor vira bind. Identificadores vêm do schema tipado |
| Nível 3 (`sql!`) | O SQL é uma string literal; `{var}` vira bind, e a macro **não aceita** expressões que gerem SQL: o valor precisa ser de um tipo de campo, `&str` ou `&[u8]` (`RORS-SQL-007`). Marcadores `?`/`$n` escritos à mão e mais de uma instrução são recusados (M2.6) |
| Identificadores dinâmicos (ordenar por coluna escolhida pelo usuário) | `SortBy::<Product>::parse(input)` só aceita colunas da whitelist declarada |
| Escape hatch | `sql_unsafe!(reason = "...", ...)` existe, gera `RORS-SEC-010` em todo `rors check` e exige aprovação humana (ver [IA nativa](14-ia-nativa.md#zonas-protegidas-e-aprovação-humana)) |
| Lint | `format!`/`concat!` passados para qualquer API de SQL geram erro de compilação via tipo `SqlFragment` (sem `From<String>`) |

O mesmo vale para outros intérpretes: comandos de shell (`Command` com argumentos separados, nunca string), LDAP, caminhos de arquivo (`SafePath` impede `..`) e **SSRF**. O cliente HTTP do framework (`ctx.http()`) bloqueia por padrão IPs privados, link-local e de metadados de nuvem (`169.254.169.254`), com allowlist configurável.

## 9.6 Rate limiting

- **Algoritmo:** GCRA (*generic cell rate algorithm*, variante de token bucket com memória O(1) por chave), via `governor`.
- **Armazenamento:** memória local (um nó), Redis ou banco (cluster), trocável por configuração.
- **Chaves:** IP (com suporte correto a `X-Forwarded-For` atrás de proxies confiáveis), usuário, token de API, tenant, rota ou combinação.

```toml
# config/security.toml
[rate_limit]
store = "redis"

[[rate_limit.rules]]
name = "login"
match = { action = "accounts.sign_in" }
key = ["ip", "param:email"]           # por IP e por conta (contra credential stuffing distribuído)
limit = "5/min"
penalty = "exponential"               # bloqueio crescente após violações repetidas

[[rate_limit.rules]]
name = "api"
match = { scope = "/api" }
key = ["token"]
limit = "1000/min"
burst = 100
```

As respostas usam 429 com `Retry-After` e os headers `RateLimit-Policy` / `RateLimit`. Para uso pesado por tenant, as **quotas** (por dia ou mês) ficam em `rors-billing`.

> **Estado (M4.2, [ADR 0013](decisoes/0013-limite-de-requisicoes.md)):** o limite está ligado por padrão, com GCRA em memória local e a regra `global` de `300/min` por IP.
> - **Configuração:** fica em `[security.rate_limit]`, e não em `config/security.toml`. As regras `[[security.rate_limit.rules]]` têm `name`, `path` (prefixo), `methods`, `key` (`ip`, `path`, `token`, `user`, `tenant`, `header:<nome>`, `query:<nome>`), `limit` e `burst`.
> - **Recusa:** `429` com `RORS-SEC-005`, `Retry-After`, `RateLimit-Policy` e `RateLimit`.
> - **IP do cliente:** o `X-Forwarded-For` só conta quando a conexão vem de `trusted_proxies`. Com `forwarded_header = "forwarded"`, vale o `for=` do `Forwarded` (RFC 7239) no lugar dele, nunca os dois ([ADR 0176](decisoes/0176-cabecalho-forwarded.md)). O IPv6 conta por `/64` (`ipv6_prefix`), e o health check é isento.
> - **Penalidade exponencial ([ADR 0120](decisoes/0120-penalidade-exponencial.md)):** `penalty = "exponential"` numa regra bloqueia a chave que estoura o limite por uma janela inteira do `limit` (em `5/min`, 60 s), e cada novo estouro dobra o bloqueio, até 24 h. Requisições durante o bloqueio são recusadas sem contar outro estouro, e um período sem estouros do tamanho do último bloqueio zera a contagem. O `Retry-After` traz o tempo que falta. O padrão é `none`.
> - **Regra por action ([ADR 0121](decisoes/0121-limite-por-action.md)):** `action = "account.login"` no lugar de `path` e `methods` faz a regra valer só para o método e a rota daquela action. Ela vale para a mesma rota que o roteador escolhe: em `/categories/stats`, a regra de `categories.show` (`/categories/{id}`) não conta, porque a rota literal vence o parâmetro. Uma action que não existe, ou `action` junto com `path` ou `methods`, impede o boot (`RORS-SEC-004`). O `rors explain action` mostra a regra na action.
> - **Limite no `#[action]` ([ADR 0141](decisoes/0141-rate-limit-por-action.md)):** `#[action(POST "/conta/login", rate_limit = "5/min")]` cria no boot a regra `action.<nome>`, por IP, só na rota da action, como a regra `action = ".."` acima. A taxa é conferida na compilação. Ela soma às demais regras que cobrem a rota, e `security.rate_limit.enabled = false` também a desliga. Para chave por cabeçalho, rajada ou penalidade, use a regra na configuração.
> - **Chave `token` ([ADR 0151](decisoes/0151-rate-limit-por-token.md)):** `key = ["token"]` limita cada token de `Authorization: Bearer`, inclusive vindo de vários IPs; sem token, a parte vale `-`. O limitador não confere se o token é válido, então trocar de token a cada requisição gera chaves novas: use a regra `token` ao lado de uma regra por IP, nunca no lugar dela. O token e os cabeçalhos de credenciais (`authorization`, `proxy-authorization`, `cookie`, `x-api-key`) entram na chave só como hash SHA-256, e a tabela do limitador não guarda segredos.
> - **Chave `query:<nome>` ([ADR 0160](decisoes/0160-rate-limit-por-parametro.md)):** `key = ["query:email"]` limita cada valor de um parâmetro da query string (um reenvio de código por e-mail, uma busca por documento). Os valores entram decodificados, então `ana%40exemplo.com` e `ana@exemplo.com` gastam a mesma cota. Com o parâmetro repetido, todos os valores contam, e eles entram na chave só como hash, porque costumam ser dados pessoais. Sem o parâmetro, a parte vale `-`. O valor vem do cliente: use a regra ao lado de uma por IP. O nome aceita letras, dígitos e `_-.[]`, até 64 caracteres; outro nome impede o boot (`RORS-SEC-004`). Parâmetros do corpo não entram, porque o limitador roda antes da leitura do corpo.
> - **Chave `tenant` ([ADR 0419](decisoes/0419-rate-limit-por-tenant.md)):** `key = ["tenant"]` limita cada tenant resolvido pelo `ResolveTenant` do app, venham as requisições de quantos IPs ou tokens vierem. A regra é conferida na camada `Tenant`, depois da resolução e antes da action, com a mesma resposta `429 RORS-SEC-005`; as regras sem `tenant` continuam na camada do limitador, antes da sessão. Requisições sem tenant (a página pública, o login) ficam fora da regra e com as regras por IP. Uma regra com `tenant` num app sem `.tenant::<T>()` impede o boot (`RORS-SEC-004`).
> - **Chave `user` ([ADR 0422](decisoes/0422-rate-limit-por-usuario.md)):** `key = ["user"]` limita cada usuário logado (`Session::subject`), de quantos IPs ou abas vier. A regra é conferida na camada `Session`, com a sessão carregada; com `tenant` na mesma chave, na camada `Tenant`. O usuário entra só como hash. Requisições sem alguém logado ficam fora da regra. Tokens de API não têm usuário de sessão: para eles, use `token`.
> - **Planejados:** Redis ou banco como armazenamento.

## 9.7 Autenticação: sessões, JWT, OAuth2 e OpenID Connect

> **Estado (M4.3, [ADR 0014](decisoes/0014-senhas-argon2id.md), e M4.7, [ADR 0018](decisoes/0018-sessoes-e-token-csrf.md)):** existem as senhas, em `rors::auth` (crate `rors-auth`), e as sessões de navegador (`rors::Session`, descritas abaixo). `rors g auth` (M4.9, [ADR 0020](decisoes/0020-gerador-de-autenticacao.md)) gera cadastro, login, logout e troca de senha no projeto, e a redefinição de senha por e-mail (M5.3, [ADR 0024](decisoes/0024-redefinicao-de-senha.md)). Os extratores `Current<User>` (`401` sem login) e `MaybeCurrent<User>` existem ([ADR 0201](decisoes/0201-current-user.md)): a aplicação implementa o trait `Authenticated` no tipo do usuário, o `rors g auth` gera a implementação pela sessão, a identidade é resolvida uma vez por requisição, e uma isenção de CSRF sobre uma action de comando com eles é recusada no boot (`RORS-SEC-001`). JWT e OAuth2/OIDC são planejados.
>
> **Estado ([ADR 0073](decisoes/0073-tokens-de-api.md)):** tokens de API pessoais. O extrator `rors::BearerToken` lê `Authorization: Bearer` (RFC 6750): sem o cabeçalho, ou com outro esquema, `Option<BearerToken>` é `None`; um `Bearer` vazio, acima de 512 bytes ou com caracteres inválidos é `401` com `WWW-Authenticate: Bearer`; o token não aparece em `Debug` e é zerado da memória. `rors g api-tokens` gera os tokens `rors_pat_…` (256 bits, só o SHA-256 no banco, vencimento obrigatório de até 365 dias, invalidados na troca de senha), criados, listados e apagados só pela sessão, e `current_api_user`, que as APIs geradas passam a usar. Cada token tem um escopo ([ADR 0189](decisoes/0189-escopos-dos-tokens-de-api.md)): `read`, o padrão, ou `write`, escolhido na criação (`"scope": "write"`); um token `read` numa action que pede `ApiScope::Write` é `403`, e o `rors g api` pede `Read` nas actions `GET` e `Write` nas demais. Um token também pode ficar restrito a alguns recursos ([ADR 0208](decisoes/0208-escopos-por-recurso.md)), com `"resources": ["products"]` na criação: ele só passa nas actions que declaram um deles (`ApiScope::Read.on("products")`, que o `rors g api` já gera) e, falhando fechado, é `403` numa action que não declara o recurso. Ele também pode ficar restrito a algumas actions ([ADR 0386](decisoes/0386-escopos-por-action.md)), com `"actions": ["api.v1.products.index"]` na criação: só passa nas actions que declaram o nome da rota (`ApiScope::Read.on("products").action("api.v1.products.index")`, que o `rors g api` gera) e é `403` nas demais, inclusive nas que não declaram o nome.
> - **Hash:** Argon2id com os parâmetros de `[security.password]`, por padrão os da OWASP (`memory_kib = 19456`, `iterations = 2`, `parallelism = 1`). Fora de `development` e `test`, parâmetros abaixo do mínimo da OWASP impedem o boot (`RORS-SEC-006`).
> - **Serviço:** `App::builder().passwords()` monta o `Passwords` uma vez no boot, e a action usa `ctx.passwords()` (`RORS-AUTH-004` sem o registro). As versões `*_async` calculam no máximo `max_concurrent` hashes ao mesmo tempo (padrão: número de CPUs).
> - **Verificação:** em tempo constante, com `Verification::ValidNeedsRehash` quando o hash usa outros parâmetros ou formato, e `verify_unknown_user` para que o tempo de resposta não revele contas existentes. Um hash guardado com custo acima de 4 vezes o atual, ou `argon2d`, é recusado sem cálculo.
> - **Senha em memória:** `Password` não aparece em `Debug`, é apagada ao sair de escopo e aceita até 1024 bytes (`RORS-AUTH-002`). A memória de trabalho do Argon2 ainda não é zerada (ver ADR 0014).
> - **Tokens de uso único:** `OneTimeToken::generate()` cria 256 bits aleatórios (`RORS-AUTH-008` se o gerador do sistema falhar). O link leva `as_str()`, e o banco guarda só `hash()` (SHA-256); `OneTimeToken::hash_of(recebido)` calcula o hash para a busca e recusa formatos inválidos. Links enviados por e-mail usam `app.url` (`AppSection::public_url()`), nunca o cabeçalho `Host`.
>
> ```rust
> use rors::prelude::*; // traz `.passwords()` e `ctx.passwords()`
> use rors::auth::Verification;
>
> let passwords = ctx.passwords();
> let hash = passwords.hash_async(password).await?; // grave `hash.as_str()`
> let result = match stored {
>     Some(stored) => passwords.verify_async(tentativa, stored).await,
>     None => passwords.verify_unknown_user_async(tentativa).await, // sempre `Invalid`
> };
> match result {
>     Verification::Valid => { /* login */ }
>     Verification::ValidNeedsRehash => { /* login e grave um novo hash */ }
>     Verification::Invalid => { /* 401 */ }
> }
> ```

### Sessões (padrão para aplicações web)

O token da sessão é opaco, aleatório (256 bits) e guardado em cookie `__Host-` criptografado. A sessão fica em uma tabela, o que permite listar dispositivos, revogar sessões e invalidar todas após a troca de senha. A rotação acontece no login e na elevação de privilégio (MFA).

> **Estado (M4.7, [ADR 0018](decisoes/0018-sessoes-e-token-csrf.md)):**
> - **Cookie:** guarda o token em texto, sem criptografia, porque o token não carrega dados. O armazenamento guarda só o SHA-256 dele.
> - **Armazenamento:** o padrão é em memória (`MemoryStore`, até `security.session.max_memory_sessions`). Com `security.session.store = "database"` (M4.8, [ADR 0019](decisoes/0019-sessoes-no-banco.md)), `.database()` registra o `rors::auth::DbSessionStore`, na tabela `rors_sessions` criada por `rors::auth::create_sessions_table` numa migration da aplicação. Outro entra com `.provide::<dyn rors::session::SessionStore>(..)`.
> - **Ciclo de vida:** a sessão nasce quando a action grava algo. `login` troca o token (fixação de sessão), e `revoke_subject` encerra todas as sessões de alguém. Expira por `security.session.idle_timeout` (padrão `12h`) e `max_age` (padrão `7d`).
> - **Ator da auditoria:** o `subject` da sessão é o ator das mudanças em Records `audited` feitas na requisição, também logo depois do `login`; o `logout` o zera ([ADR 0352](decisoes/0352-ator-da-auditoria-pela-sessao.md)). Use um id (`user:42`), não um e-mail, para a trilha não guardar dado pessoal.
> - **Falhas:** um armazenamento com erro responde `503` (`RORS-AUTH-005`). Valores acima de 4 KiB são recusados (`RORS-AUTH-007`). Respostas que gravam a sessão ou o segredo do CSRF levam `Cache-Control: no-store`.
>
> ```rust
> #[action(POST "/login", name = "sessions.create")]
> pub async fn create(session: Session, ctx: Ctx, Json(form): Json<LoginForm>) -> Result<StatusCode> {
>     // confira a senha com ctx.passwords() (verify_unknown_user quando o e-mail não existe)
>     session.login(user_id.to_string())?;
>     Ok(StatusCode::NO_CONTENT)
> }
> ```

### JWT: uso consciente

| Uso | Recomendação RoRs |
|-----|-------------------|
| Sessão de navegador | **Não use JWT.** Prefira a sessão opaca, que é revogável e menor |
| API de terceiros | Token opaco (`rors_pat_…`) com escopos, hash no banco e prefixo detectável por secret scanners |
| Serviço ↔ serviço, federação, SSO | **JWT** |

Quando o JWT é usado, as regras são obrigatórias e não configuráveis para baixo:
- allowlist de algoritmos por chave (`kid` → `alg`), com `none` e confusão HS/RS impossíveis;
- validação de `iss`, `aud`, `exp`, `nbf` e `iat` com tolerância de relógio limitada;
- chaves publicadas em **JWKS** (`/.well-known/jwks.json`) com rotação automática e sobreposição;
- access tokens curtos (5–15 min) e refresh tokens **rotativos com detecção de reuso** (reuso revoga toda a família);
- tokens *sender-constrained* com **DPoP** (RFC 9449) opcionais para clientes públicos.

### OAuth2 e OpenID Connect

| Papel | Módulo | Recursos |
|-------|--------|----------|
| **Cliente** (login social, SSO corporativo) | `rors-auth` (`rors g auth --oauth google,microsoft --oidc keycloak`) | Authorization Code + **PKCE obrigatório**, `state` e `nonce`, discovery OIDC, validação do ID token, vinculação de identidades a `User`, mapeamento de grupos para papéis |
| **Servidor de autorização / provedor OIDC** | `rors-identity` (opcional) | Alinhado ao **OAuth 2.1**: Authorization Code + PKCE, Client Credentials, Device Code, Refresh com rotação, introspection, revocation, PAR, DPoP, consentimento, registro dinâmico de clientes (necessário para o MCP, ver [IA nativa](14-ia-nativa.md)), UserInfo, JWKS |
| **Resource server** (API protegida por IdP externo) | `rors-auth` | `api_auth(Jwt::from_issuer("https://login.microsoftonline.com/…"))` com cache de JWKS |

**Recomendação empresarial:** se já existe um IdP corporativo (Entra ID, Okta, Keycloak, Cognito), use o RoRs como **cliente OIDC** e resource server. O `rors-identity` atende quem precisa *ser* o provedor (SaaS B2B, ecossistema de parceiros, servidores MCP próprios).

### Outros fatores

> **Estado ([ADR 0209](decisoes/0209-confirmacao-de-email.md)):** a confirmação de e-mail existe pelo `rors g email-confirmation`: link de uso único (256 bits, só o SHA-256 no banco, 24 horas) no fragmento da URL, enviado por job, preso ao endereço do pedido, e `confirmed_user`, que é `403` enquanto o e-mail atual da conta não estiver confirmado. O login por link existe pelo `rors g magic-link` ([ADR 0367](decisoes/0367-login-por-link.md)): link de uso único de 15 minutos, só o SHA-256 no banco, a mesma resposta exista ou não a conta, o token no fragmento, a conta mascarada antes do clique e o login que troca o token da sessão; o primeiro login por link de um endereço troca a senha e encerra as outras sessões, contra a conta pré-criada por outra pessoa. O restante deste parágrafo é planejado.

Passkeys (WebAuthn) como método preferencial, MFA TOTP com códigos de recuperação, magic links de uso único e expiração curta, e autenticação mTLS para serviços internos.

## 9.8 Autorização: RBAC e ABAC

> **Estado (M5.4, [ADR 0025](decisoes/0025-policies-e-check-authz.md)):** existem as policies simples e a checagem:
> - uma policy é uma função que devolve `rors::policy::Decision` (`Decision::from(ok).with_reason("owner_only")`, com o motivo como código fixo) ou `bool`;
> - a instrução `authorize!(policy::update(&user, &post))?;` no corpo da action, antes de qualquer efeito: negado é `403` com `RORS-SEC-021` e mensagem genérica, e o motivo vai para o log (alvo `rors.policy`, campos `policy`, `actor`, `decision` e `reason`; `actor` é o `subject` da sessão, vazio sem login, [ADR 0385](decisoes/0385-ator-nos-eventos-de-autorizacao.md));
> - com corpo JSON, `body: Body<Form>` e `let form = body.parse()?;` depois do `authorize!`: o `403` vem antes do `422`, e quem não pode alterar não descobre o formato do corpo pelos erros ([ADR 0070](decisoes/0070-body-depois-da-autorizacao.md)); o `scaffold` e a `api` geram assim;
> - `#[action(POST "/session", skip_authz = "login")]` declara, com o motivo, uma action que não decide acesso a dados de terceiros;
> - `rors check authz [--json]` (e `check authz` no binário da aplicação) lista as actions de comando sem a instrução `authorize!(..)?;` nem `skip_authz`, e falha com `RORS-SEC-020`; também lista as `skip_authz` com o motivo, para revisão. Outro uso de `authorize!` no corpo da action (sem `?`, em closure, descartado) é erro de compilação. No `rors verify` isso é aviso, e falha no CI (`CI` definida). As leituras (`GET`) com `{id}` sem `Load`, `authorize!` nem `skip_authz` aparecem num aviso ([ADR 0376](decisoes/0376-check-authz-confere-leituras.md)), ou numa falha com `RORS-SEC-022` quando `security.authz.reads_by_id = "deny"` ([ADR 0416](decisoes/0416-leituras-por-id-negadas-no-check-authz.md)); as demais leituras e as rotas de `.routes(..)` não são conferidas.
>
> - a trait `Policy<R>` com `type Subject` e `scope` ([ADR 0373](decisoes/0373-escopo-de-policy.md)): `Post::query().scoped::<PostPolicy>(&user)` soma o filtro do que o usuário pode ver a todo `WHERE` da consulta (listas, contagens, o lado de `Post` nos joins, subconsultas e escritas em massa, inclusive `*_rows`), e `.find(id, &db)` devolve o registro de outro dono como o `404` (`RORS-DB-012`) de um id que não existe. Uma policy pode aplicar outra dentro do `scope` (tenant e papel). O escopo vale só para o Record da consulta: o lado ligado de um `join`, o `with` e a navegação (`post.comments()`) não passam pela policy do outro Record, e as escritas em massa não conferem os valores novos (um `set` na coluna do escopo tira a linha dele).
> - o extrator `Load<R, P>` ([ADR 0374](decisoes/0374-extrator-load.md)): `pub async fn show(post: Load<Post, PostPolicy>)` exige o login do `Subject` da policy (`401` antes de olhar o id), lê o `{id}` da rota (o `#[action]` recusa na compilação uma rota sem ele, [ADR 0375](decisoes/0375-load-exige-id-na-compilacao.md)) e busca pelo escopo, com o mesmo `404` (`RORS-DB-012`) para o registro fora do escopo e o inexistente. Ele decide só a leitura: escritas continuam com `authorize!`.
>
> O enum de permissões com `#[derive(Permission)]` e o conjunto `Permissions<P>` existem ([ADR 0379](decisoes/0379-permissoes-do-rbac.md)): `Permissions::from_keys(chaves)` concede só as chaves que o enum conhece (uma desconhecida vira aviso no log), e `authorize!(perms.require(Perm::OrdersRefund))?;` nega com a chave como motivo no log. O `rors g rbac` também existe ([ADR 0380](decisoes/0380-generate-rbac.md)): as tabelas `roles`, `role_permissions` (a chave de cada permissão; não há tabela `permissions`, a fonte é o enum) e `user_roles`, `permissions_of(conta, &db)`, `revoke_role` ([ADR 0381](decisoes/0381-revogacao-de-papel-sem-cache.md)) e `set_role_permissions` ([ADR 0382](decisoes/0382-permissoes-de-um-papel.md)). A marcação de ações sensíveis existe: `#[action(.., sensitive)]` registra também as decisões que permitem ([ADR 0383](decisoes/0383-acoes-sensiveis.md)). O escopo de tenant, o restante do RBAC, ABAC com `Subject`/`Env`, Cedar e a auditoria de decisões em banco, descritos abaixo, são planejados. O `#[sensitive]` de campos, que os tira do `Debug`, já existe com o `#[derive(RedactedDebug)]` ([ADR 0191](decisoes/0191-redacted-debug.md)).

Os dois modelos coexistem. A **policy** é o ponto único de decisão, e o RBAC é só uma das fontes de atributos dela.

```mermaid
flowchart LR
    A[Action] -->|authorize!| P[Policy&lt;Recurso&gt;]
    P --> RBAC[(Papéis e permissões<br/>RBAC)]
    P --> ATTR[Atributos<br/>sujeito · recurso · ambiente]
    P --> CEDAR[[Cedar opcional<br/>políticas externalizadas]]
    P --> DEC{Decisão}
    DEC --> LOG[(Log de auditoria<br/>de decisões)]
```

### RBAC

`rors g rbac` gera as tabelas `roles`, `permissions`, `role_permissions` e `user_roles` (com **escopo de tenant**), além de um enum de permissões:

```rust
#[derive(Permission)]
pub enum Perm {
    #[perm("products.create")] ProductsCreate,
    #[perm("products.update")] ProductsUpdate,
    #[perm("orders.refund")]   OrdersRefund,
}

if !user.can(Perm::OrdersRefund) { return Err(Forbidden.into()); }
```

As permissões são lidas do banco a cada requisição que precisa delas, sem cache ([ADR 0381](decisoes/0381-revogacao-de-papel-sem-cache.md)): um papel tirado deixa de valer na próxima requisição, em todas as instâncias. Um cache invalidado por evento falharia aberto se o evento se perdesse. Papéis são dados, então podem ser editados no `rors-admin` sem deploy.

### ABAC

Policies em Rust recebem **sujeito, recurso e ambiente**:

```rust
impl Policy<Order> for OrderPolicy {
    fn refund(s: &Subject, order: &Order, env: &Env) -> Decision {
        let ok = s.can(Perm::OrdersRefund)
            && order.tenant_id == s.tenant_id
            && order.total <= s.attr::<Money>("refund_limit")
            && env.time.is_business_hours(&s.time_zone)
            && order.paid_at.elapsed() < Days(30);
        Decision::from(ok).with_reason("refund_policy_v2")
    }

    // Autorização de listas: filtro aplicado no SQL, sem vazar registros e sem filtrar em memória
    fn scope(s: &Subject, q: QueryOf<Order>) -> QueryOf<Order> {
        q.filter(orders::tenant_id.eq(s.tenant_id))
    }
}
```

**Cedar (opcional, `rors-policy/cedar`).** Para empresas que precisam alterar regras sem deploy, o RoRs integra o **Cedar**, linguagem de políticas da AWS implementada em Rust e avaliada em processo:
- o schema Cedar (entidades e ações) é **gerado dos Records e das actions**;
- as políticas são validadas contra o schema no build, ou na publicação quando vêm do banco;
- as políticas ficam versionadas no banco, com trilha de auditoria e simulação ("quem poderia fazer X?") no `rors-admin`.

### Garantias

- `rors check authz` lista as actions de comando sem `authorize!(..)?;` ou `skip_authz = "motivo"` explícito e falha (`RORS-SEC-020`); no `rors verify`, é aviso localmente e falha no CI. O `scope` da `Policy<R>` existe ([ADR 0373](decisoes/0373-escopo-de-policy.md)), e o extrator `Load<R, P>` o aplica ao `{id}` da rota ([ADR 0374](decisoes/0374-extrator-load.md)), e o `check authz` avisa das leituras por `{id}` que não usam `Load`, `authorize!` nem `skip_authz` ([ADR 0376](decisoes/0376-check-authz-confere-leituras.md)). Com `security.authz.reads_by_id = "deny"`, esse aviso vira falha (`RORS-SEC-022`), também no `rors verify` do CI ([ADR 0416](decisoes/0416-leituras-por-id-negadas-no-check-authz.md)).
- Toda negação gera evento de auditoria. Permissões concedidas a ações sensíveis também: `#[action(.., sensitive)]` faz cada `authorize!(..)?;` da action registrar o "permitido" no alvo `rors.policy`, com os campos `policy`, `action`, `actor`, `decision` e `reason` ([ADR 0383](decisoes/0383-acoes-sensiveis.md) e [ADR 0385](decisoes/0385-ator-nos-eventos-de-autorizacao.md)); o `check authz` lista essas actions ([ADR 0384](decisoes/0384-acoes-sensiveis-no-check-authz.md)). Gravar essas decisões em banco é planejado.
- Os testes gerados de policy cobrem a matriz papel × ação.

## 9.9 Criptografia pós-quântica (NIST)

### Contexto

Computadores quânticos relevantes quebrariam **RSA, ECDH e ECDSA/EdDSA** (algoritmo de Shor). A criptografia **simétrica** (AES-256, ChaCha20) e os **hashes** (SHA-256/384, SHA-3, Argon2) continuam seguros com chaves de 256 bits. A ameaça imediata é **"harvest now, decrypt later"**: tráfego gravado hoje pode ser decifrado no futuro. Por isso, a **troca de chaves** é a prioridade.

O NIST publicou os padrões em agosto de 2024, e o roadmap do NIST (IR 8547) prevê depreciar algoritmos vulneráveis em 2030 e proibi-los em 2035:

| Padrão | Algoritmo | Tipo | Uso no RoRs |
|--------|-----------|------|-------------|
| **FIPS 203** | **ML-KEM** (Kyber) | Encapsulamento de chaves | TLS híbrido, envelope de chaves, segredos |
| **FIPS 204** | **ML-DSA** (Dilithium) | Assinatura | Tokens entre serviços, assinatura de releases, webhooks assimétricos |
| **FIPS 205** | **SLH-DSA** (SPHINCS+) | Assinatura baseada em hash | Chaves raiz de longa duração (assinatura de releases, CA interna) |
| FIPS 206 (em padronização) | FN-DSA (Falcon) | Assinatura compacta | Suporte previsto após publicação final |
| (seleção 2025) | HQC | KEM de backup | Suporte previsto após padronização |

### Implementação: `rors-crypto`

```mermaid
flowchart TB
    API["API estável: rors::crypto<br/>seal() · open() · sign() · verify() · kem()"] --> ENV["Envelope versionado<br/>alg_id · key_id · versão · payload"]
    ENV --> PROF{Perfil criptográfico}
    PROF --> H[hybrid: X25519+ML-KEM-768<br/>Ed25519+ML-DSA-65]
    PROF --> PQ[pq: ML-KEM-768 / ML-DSA-65]
    PROF --> CNSA[cnsa2: ML-KEM-1024 / ML-DSA-87 / AES-256 / SHA-384]
    PROF --> FIPS[fips: módulo aws-lc-rs FIPS 140-3]
    H & PQ & CNSA & FIPS --> BACK[Backends: aws-lc-rs · RustCrypto ml-kem / ml-dsa / slh-dsa]
```

- **Backend principal:** `aws-lc-rs`, que tem ML-KEM, módulo com validação FIPS 140-3 e é o provider do `rustls`. **Backend alternativo:** as crates RustCrypto (`ml-kem`, `ml-dsa`, `slh-dsa`), em Rust puro e úteis para WASM e targets sem C. Elas ainda não têm auditoria formal ampla, então o RoRs as marca como tal no `rors crypto inventory`.
- **Perfis** (`config/security.toml` → `crypto.profile`): `hybrid` (**padrão**), `pq`, `cnsa2`, `fips`. O perfil `classical` existe só para compatibilidade legada e gera aviso em todo build.
- **Híbrido por padrão:** cada operação combina um algoritmo clássico com um pós-quântico. Se o pós-quântico tiver uma falha descoberta (são algoritmos novos), o clássico ainda protege, e vice-versa.

### Onde a PQC é aplicada

> **Estado (M4.12, [ADR 0027](decisoes/0027-https-hibrido.md)):** o HTTPS embutido existe, atrás da feature `tls` do `rors`.
> - Com `server.tls.cert` e `server.tls.key`, o servidor só aceita HTTPS, com X25519MLKEM768 preferido e X25519, P-256 e P-384 para clientes antigos.
> - `server.tls.key_exchange = "hybrid_only"` recusa quem não oferece X25519MLKEM768 e exige `server.tls.min_version = "1.3"`.
> - O handshake tem prazo (`server.tls.handshake_timeout`, padrão `10s`) e corre fora do `accept`. Os limites `server.tls.max_handshakes` (1024) e `server.tls.max_handshakes_per_ip` (16) fecham as conexões excedentes na hora, e um host sozinho não ocupa todas as vagas.
> - Clientes que negociam o TLS 1.2 ficam sem proteção pós-quântica; sem clientes antigos, use `server.tls.min_version = "1.3"`.
> - Certificado ou chave inválidos impedem o boot (`RORS-TLS-001`), e um binário sem a feature recusa subir com `[server.tls]` (`RORS-TLS-002`).
> - Em Unix, `SIGHUP` (`systemctl kill --signal=HUP <unidade>` ou `kill -HUP <pid>`) relê o certificado e a chave dos mesmos caminhos sem reiniciar ([ADR 0244](decisoes/0244-recarga-do-certificado-no-https-embutido.md)). As conexões novas recebem o par novo, e as abertas continuam. Uma recarga recusada (`RORS-TLS-004` no log `rors.tls`) mantém o certificado em uso. Sem `[server.tls]`, o `SIGHUP` continua encerrando o processo.
> - Planejados: HTTP/2, ACME, mTLS e os perfis de `crypto.profile`. As demais linhas da tabela seguem planejadas.

| Superfície | Padrão RoRs | Observação |
|------------|-------------|------------|
| **TLS do servidor** (HTTPS embutido e proxy do `rors deploy`) | Troca de chaves híbrida **X25519MLKEM768** preferida, com fallback clássico | Suportada pelo `rustls` com `aws-lc-rs` e pelos navegadores atuais |
| **TLS de saída** (`ctx.http()`, SMTP, brokers) | Oferece X25519MLKEM768 | O `rors crypto audit` relata quais conexões negociaram PQ |
| **TLS com o banco** | Oferece grupos híbridos (planejado; o M2.1 usa `rustls` com `ring`, só grupos clássicos, ver ADR 0003) | Depende do servidor (ex.: PostgreSQL compilado com OpenSSL 3.5+). Relatado no audit |
| **Criptografia de colunas** (`#[encrypted]`) | AES-256-GCM-SIV (simétrico, já resistente) com DEK por registro | As DEKs são embrulhadas por KEK. A distribuição de KEKs entre serviços usa **ML-KEM híbrido** |
| **Busca em colunas criptografadas** | Índice cego com HMAC-SHA-256 | `#[encrypted(searchable)]` |
| **Credenciais** (`config/credentials/*.age`) | Envelope híbrido ML-KEM-768 + X25519 | A chave mestra pode vir de KMS/HSM |
| **Sessões, CSRF, cookies** | HMAC-SHA-256 / AEAD com chaves de 256 bits | Já resistentes. Sem mudança necessária |
| **Senhas** | Argon2id | Já resistente |
| **JWT entre serviços** | Perfil `hybrid`: assinatura dupla (EdDSA + ML-DSA-65). Perfil `pq`: só ML-DSA-65 | ML-DSA para JOSE/COSE ainda está em padronização na IETF. Use entre serviços RoRs ou parceiros compatíveis |
| **Webhooks recebidos** | HMAC-SHA-256 com o horário assinado, comparado em tempo constante | Existe: `Webhook<S>` ([ADR 0361](decisoes/0361-webhooks-recebidos-assinados.md)); o segredo de 32 bytes ou mais já resiste ao Grover |
| **Webhooks de saída** | HMAC-SHA-256 (simétrico) | ML-DSA opcional quando o receptor precisa de verificação pública |
| **Assinatura de releases e SBOM** | ML-DSA-65 + Ed25519. Chave raiz em SLH-DSA | Verificada pelo `rors deploy` antes de trocar o tráfego |
| **Passkeys** | Algoritmos atuais do autenticador | Pronto para algoritmos ML-DSA no COSE quando os autenticadores suportarem |

### Custos honestos

| Item | Clássico | Pós-quântico | Impacto |
|------|----------|--------------|---------|
| Chave pública do KEM | X25519: 32 B | ML-KEM-768: 1.184 B | Handshake TLS ~2,3 KB maior. Irrelevante para HTTP comum |
| Assinatura | Ed25519: 64 B | ML-DSA-65: 3.309 B | **Um JWT com ML-DSA não cabe em um cookie (~4 KB)**. Mais um motivo para sessões opacas |
| Assinatura hash-based | — | SLH-DSA-128s: 7.856 B, assinatura lenta | Só para chaves raiz e releases |
| CPU | — | ML-KEM é muito rápido, comparável ou superior ao ECDH | Sem impacto relevante |

### Ferramentas

```bash
rors crypto inventory          # CBOM (Cryptographic Bill of Materials, CycloneDX): todo uso de cripto no app e nas dependências
rors crypto audit              # quantum-vulnerável? quais conexões negociaram PQ? chaves fracas ou hardcoded?
rors crypto rotate --key kek   # rotação com re-embrulho em background (job), sem downtime
rors crypto migrate --to pq    # plano de migração: lista artefatos a re-cifrar ou re-assinar e gera os jobs
```

> **Estado ([ADR 0221](decisoes/0221-crypto-inventory.md)):** o `rors crypto inventory [--json]` existe e lê as crates de criptografia do `Cargo.lock`. O `rors build` grava no pacote o `cbom.cdx.json`, o mesmo CBOM restrito às crates que o build compila, ao lado do SBOM ([ADR 0235](decisoes/0235-cbom-no-rors-build.md)). Ele mostra cada algoritmo e protocolo que elas proveem, com o estado (pós-quântico, vulnerável a quântico, simétrico, depreciado ou protocolo), e o `--json` dá o CBOM em CycloneDX 1.6. As crates PQ da RustCrypto vêm marcadas como ainda sem auditoria formal ampla. O inventário diz o que as dependências podem fazer, não o que o app usa: o uso no código depende do `rors-crypto`. O `audit`, o `rotate` e o `migrate` são planejados.

O `rors check crypto` falha o build se encontrar geração de **novas** chaves RSA/ECDSA fora do perfil `classical`, algoritmos depreciados (SHA-1, MD5, AES-CBC sem MAC) ou chaves no código.

> **Estado ([ADR 0222](decisoes/0222-check-crypto.md)):** o `rors check crypto [--json]` existe e lê sem compilar `src/`, o `build.rs`, `tests/`, `benches/` e `examples/` (fora de `src/` desde o [ADR 0243](decisoes/0243-check-crypto-fora-de-src.md)). Ele acusa algoritmos depreciados (`RORS-SEC-030`), a geração de chaves RSA ou ECDSA novas (`RORS-SEC-031`) e chaves privadas no código, como um PEM literal ou o `include_bytes!` de um `.key` (`RORS-SEC-032`). Sem os perfis, a geração de chaves RSA e ECDSA é sempre acusada. Uma exceção revisada leva `// rors:allow-crypto: <motivo>` na linha. O `rors verify` falha na etapa `crypto` com um achado sem motivo, e o MCP o expõe na ferramenta `check` (`kind: "crypto"`). As crates de `[workspace] members` também são lidas, com `*` em qualquer nível do padrão ([ADR 0319](decisoes/0319-globs-de-varios-niveis-no-workspace.md)), sem sair da raiz do projeto ([ADR 0257](decisoes/0257-check-crypto-no-workspace.md)). Os perfis são planejados.

## 9.10 Segredos, auditoria e resposta a incidentes

- **Segredos:** `config/credentials/<env>.age` criptografados no repositório, ou referências a gerenciadores externos (`secret://aws-sm/prod/stripe`, `secret://azure-kv/...`, `secret://gcp-sm/...`, `secret://vault/...`), resolvidas no boot e nunca registradas em log.
- **Auditoria:** `#[record(audited)]` (existe: [ADR 0348](decisoes/0348-auditoria-de-records.md), com as colunas alteradas e o ator, sem os valores) + log de decisões de autorização + log de ações administrativas, em tabela append-only (com hash encadeado opcional para evidência de adulteração), exportável para SIEM via OpenTelemetry Logs.
- **Headers e TLS:** HSTS com preload opcional, TLS 1.3 preferido (no HTTPS embutido, desde o M4.12), certificados ACME automáticos no `rors-proxy` do `rors deploy` (desde o M6.19, [ADR 0064](decisoes/0064-acme-no-proxy.md)).
- **Varredura contínua:** `rors security scan` reúne `cargo-audit`, `cargo-deny`, `npm audit`/`pnpm audit`, `rors check security/authz/crypto` e, opcionalmente, um baseline DAST (OWASP ZAP) contra o ambiente de staging. Hoje o comando existe sem o DAST ([ADR 0223](decisoes/0223-security-scan.md); o `pnpm audit` chegou no [ADR 0241](decisoes/0241-pnpm-audit-no-security-scan.md)), e uma ferramenta obrigatória ausente é aviso localmente e falha no CI.
- **Documento OpenAPI** ([ADR 0075](decisoes/0075-documento-openapi.md)): o `GET /api/openapi.json` lista as rotas de `/api` (inclusive as que exigem login) e publica a primeira linha do `///` de cada action e o `///` dos contratos e campos que elas usam. Por isso é servido só em `development` e `test`; nos demais ambientes, só com `web.openapi_public = true`, depois de conferir que esses comentários podem ser lidos por qualquer pessoa. Nota interna vai em `//`.
- **Mapeamento:** cada regra `RORS-SEC-*` referencia o item correspondente do **OWASP ASVS** e do **OWASP Top 10**, facilitando auditorias e certificações.
